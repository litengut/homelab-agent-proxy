mod proxy;

use anyhow::{Context, Result, anyhow, bail};
use chrono::Local;
use clap::{Parser, Subcommand};
use futures::future::join_all;
use homelab_core::config::Config;
use homelab_core::lock::FileLock;
use homelab_core::model::{ClusterGuest, has_tag, strip_claim, value_as_u64, value_is_truthy};
use homelab_core::proxmox::ProxmoxClient;
use ipnet::Ipv4Net;
use proxy::{ProxyCommands, run_proxy};
use rand::RngCore;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha512};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write;
use std::net::Ipv4Addr;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SETUP_SCRIPT: &str = r#"set -e
sudo cloud-init status --wait >/dev/null || true
export DEBIAN_FRONTEND=noninteractive
A="sudo DEBIAN_FRONTEND=noninteractive apt-get -qq -o DPkg::Lock::Timeout=120"
$A update; $A -y upgrade >/dev/null
$A -y install qemu-guest-agent curl git ca-certificates docker.io docker-compose >/dev/null
sudo systemctl start qemu-guest-agent
sudo usermod -aG docker "$USER"
curl -fsSL https://claude.ai/install.sh | bash >/dev/null
sudo docker --version; ~/.local/bin/claude --version
"#;

#[derive(Parser)]
#[command(
    name = "homelab-vm",
    version,
    about = "Create, list, claim, exec on, and remove agent VMs on a Proxmox host"
)]
struct Cli {
    /// Path to config.toml (defaults to $HOMELAB_CONFIG or ~/.config/homelab/config.toml)
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show all VMs and containers with live status and IP
    List,
    /// Fetch and upload the newest Debian cloud image
    UpdateImage,
    /// Create a new Debian VM
    Create {
        name: String,
        #[arg(long)]
        purpose: String,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        temp: bool,
        #[arg(long)]
        autostart: bool,
        #[arg(long, default_value_t = 2)]
        cores: u32,
        #[arg(long, default_value_t = 4096)]
        memory: u64,
        #[arg(long, default_value_t = 32)]
        disk: u64,
    },
    /// Delete a VM and its disks
    Remove {
        id: u32,
        name: String,
        /// The user approved removing this exact non-temporary VM
        #[arg(long)]
        user_confirmed: bool,
    },
    /// Claim a free spare worker VM and boot it
    Claim {
        name: Option<String>,
        #[arg(long)]
        purpose: String,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        thread: Option<String>,
        #[arg(long)]
        memory: Option<u64>,
        #[arg(long)]
        cores: Option<u32>,
    },
    /// Forward a command to your reserved worker VM in ~/work
    Exec {
        #[arg(long)]
        claim: String,
        name: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Wipe a claimed spare VM and clone a fresh copy from template
    Release {
        name: String,
        #[arg(long, default_value = "none")]
        claim: String,
        /// The user approved resetting another task's spare
        #[arg(long)]
        user_confirmed: bool,
    },
    /// Create a new spare VM from the configured template
    AddSpare { id: u32, name: String },
    /// Manage the CLIProxyAPI container, SSH tunnel, credentials, and usage limits
    Proxy {
        #[command(subcommand)]
        command: ProxyCommands,
    },
    /// Print a starter TOML config file
    InitConfig,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli).await {
        eprintln!("homelab-vm: {err:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    if matches!(cli.command, Commands::InitConfig) {
        let cfg = Config::default();
        println!("{}", toml::to_string_pretty(&cfg)?);
        return Ok(());
    }

    let cfg = Config::load(cli.config.as_deref())?;
    if let Commands::Proxy { command } = cli.command {
        return run_proxy(&cfg, command).await;
    }

    let pve = ProxmoxClient::from_config(&cfg)?;

    match cli.command {
        Commands::List => cmd_list(&pve).await,
        Commands::UpdateImage => cmd_update_image(&cfg, &pve).await,
        Commands::Create {
            name,
            purpose,
            by,
            temp,
            autostart,
            cores,
            memory,
            disk,
        } => {
            cmd_create(&cfg, &pve, &name, &purpose, by.as_deref(), temp, autostart, cores, memory, disk).await
        }
        Commands::Remove {
            id,
            name,
            user_confirmed,
        } => cmd_remove(&cfg, &pve, id, &name, user_confirmed).await,
        Commands::Claim {
            name,
            purpose,
            by,
            thread,
            memory,
            cores,
        } => {
            cmd_claim(
                &cfg,
                &pve,
                name.as_deref(),
                &purpose,
                by.as_deref(),
                thread.as_deref(),
                memory,
                cores,
            )
            .await
        }
        Commands::Exec {
            claim,
            name,
            command,
        } => cmd_exec(&cfg, &pve, &claim, &name, &command).await,
        Commands::Release {
            name,
            claim,
            user_confirmed,
        } => cmd_release(&cfg, &pve, &name, &claim, user_confirmed).await,
        Commands::AddSpare { id, name } => cmd_add_spare(&cfg, &pve, id, &name).await,
        Commands::Proxy { .. } | Commands::InitConfig => unreachable!(),
    }
}

fn caller(explicit: Option<&str>, mgmt_name: &str) -> String {
    if let Some(who) = explicit {
        let trimmed = who.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(ssh_client) = env::var("SSH_CLIENT")
        && let Some(ip) = ssh_client.split_whitespace().next() {
            return format!("SSH {ip}");
        }
    mgmt_name.to_string()
}

async fn spares(pve: &ProxmoxClient) -> Result<BTreeMap<String, (ClusterGuest, Value)>> {
    let mut guests = pve.guests().await?;
    guests.sort_by_key(|g| g.vmid);
    let mut out = BTreeMap::new();
    for g in guests {
        if g.guest_type == "qemu" {
            let c = pve
                .get(&format!("{}/qemu/{}/config", pve.node_path(), g.vmid), &[])
                .await?;
            if has_tag(&c, "spare") {
                let name = c
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&g.name)
                    .to_string();
                out.insert(name, (g, c));
            }
        }
    }
    Ok(out)
}

async fn build_spare(
    cfg: &Config,
    pve: &ProxmoxClient,
    vmid: u32,
    name: &str,
    net0: Option<&str>,
) -> Result<()> {
    let guests = pve.guests().await?;
    let tmpl = guests
        .iter()
        .find(|g| g.name == cfg.workers.template_name && g.is_template())
        .ok_or_else(|| anyhow!("the template {} is missing", cfg.workers.template_name))?;

    let upid = pve
        .post(
            &format!("{}/qemu/{}/clone", pve.node_path(), tmpl.vmid),
            &[
                ("newid", vmid.to_string()),
                ("name", name.to_string()),
                ("full", "0".to_string()),
            ],
        )
        .await?;
    pve.wait_task(&upid, 600).await?;

    let mut params = vec![
        ("tags", "agent;spare".to_string()),
        ("protection", "0".to_string()),
        ("onboot", "0".to_string()),
        ("description", "Spare agent VM, free".to_string()),
    ];
    if let Some(n) = net0 {
        params.push(("net0", n.to_string()));
    }
    pve.put(&format!("{}/qemu/{vmid}/config", pve.node_path()), &params)
        .await?;
    Ok(())
}

async fn cmd_list(pve: &ProxmoxClient) -> Result<()> {
    let mut guests = pve.guests().await?;
    guests.sort_by_key(|g| g.vmid);

    let futs = guests.into_iter().map(|g| async move {
        let cfg = pve
            .get(
                &format!("{}/{}/{}/config", pve.node_path(), g.guest_type, g.vmid),
                &[],
            )
            .await?;
        let ip = if g.status == "running" {
            pve.guest_ip(&g.guest_type, g.vmid, &g.status)
                .await
                .unwrap_or_else(|| "unknown".into())
        } else {
            "-".into()
        };
        Ok::<_, anyhow::Error>((g, cfg, ip))
    });

    for res in join_all(futs).await {
        let (g, c, ip) = res?;
        let kind = if g.is_template() {
            "template"
        } else if g.guest_type == "qemu" {
            "VM"
        } else {
            "CT"
        };
        let name = c
            .get("name")
            .or_else(|| c.get("hostname"))
            .and_then(Value::as_str)
            .unwrap_or(&g.name);
        let mem = value_as_u64(c.get("memory")).unwrap_or(512);
        let tags = g.tags.as_deref().filter(|s| !s.is_empty()).unwrap_or("-");
        let raw_desc = c.get("description").and_then(Value::as_str).unwrap_or("");
        let note = strip_claim(raw_desc.lines().next().unwrap_or(""));
        println!(
            "{:>4}  {:<8} {:<14} {:<8} {:<16} {:>6} MB  tags:{:<12} {}",
            g.vmid, kind, name, g.status, ip, mem, tags, note
        );
    }
    Ok(())
}

async fn cmd_add_spare(cfg: &Config, pve: &ProxmoxClient, id: u32, name: &str) -> Result<()> {
    let _lock = FileLock::acquire(&cfg.lock_file_path())?;
    let guests = pve.guests().await?;
    if guests.iter().any(|g| g.vmid == id || g.name == name) {
        bail!("that ID or name is already used");
    }
    build_spare(cfg, pve, id, name, None).await?;
    println!("Spare {id} {name} is ready");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn cmd_claim(
    cfg: &Config,
    pve: &ProxmoxClient,
    req_name: Option<&str>,
    purpose: &str,
    by: Option<&str>,
    thread: Option<&str>,
    memory: Option<u64>,
    cores: Option<u32>,
) -> Result<()> {
    let mut bytes = [0u8; 3];
    rand::rng().fill_bytes(&mut bytes);
    let code = hex::encode(bytes);
    let who = caller(by, &cfg.network.mgmt_name);
    let thread_id = thread
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| env::var("T3CODE_THREAD_ID").ok().filter(|s| !s.trim().is_empty()));

    let (name, vmid) = {
        let _lock = FileLock::acquire(&cfg.lock_file_path())?;
        let all_spares = spares(pve).await?;
        let free: BTreeMap<_, _> = all_spares
            .into_iter()
            .filter(|(_, (_, c))| !has_tag(c, "busy"))
            .collect();

        if let Some(n) = req_name
            && !free.contains_key(n) {
                bail!("{n} is not a free spare");
            }
        if free.is_empty() {
            bail!("all spares are in use. See homelab-vm list, or make a temporary VM with create --temp");
        }

        let name = req_name
            .map(String::from)
            .unwrap_or_else(|| free.keys().next().unwrap().clone());
        let (g, c) = &free[&name];
        let need_mem = memory.unwrap_or_else(|| value_as_u64(c.get("memory")).unwrap_or(cfg.workers.spare_ram_mb));
        pve.check_ram(need_mem, cfg.workers.min_free_ram_mb).await?;

        let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
        let thread_suffix = thread_id
            .as_deref()
            .map(|t| format!(" [thread {t}]"))
            .unwrap_or_default();
        let mut params = vec![
            ("tags", "agent;busy;spare".to_string()),
            (
                "description",
                format!("In use since {now} by {who}: {purpose} [claim {code}]{thread_suffix}"),
            ),
        ];
        if let Some(m) = memory {
            params.push(("memory", m.to_string()));
        }
        if let Some(co) = cores {
            params.push(("cores", co.to_string()));
        }

        let q = format!("{}/qemu/{}", pve.node_path(), g.vmid);
        pve.put(&format!("{q}/config"), &params).await?;
        let upid = pve.post(&format!("{q}/status/start"), &[]).await?;
        pve.wait_task(&upid, 600).await?;
        (name, g.vmid)
    };

    println!("Claimed {name} (VM {vmid}), claim code {code}");
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if let Some(ip) = pve.guest_ip("qemu", vmid, "running").await {
            let _ = Command::new("ssh-keygen")
                .args(["-R", &ip])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if run_ssh_script(
                &cfg.workers.ssh_user,
                &ip,
                "cloud-init status --wait >/dev/null; true",
                60,
            )
            .map(|r| r.0)
            .unwrap_or(false)
            {
                println!("Ready: ssh {}@{ip}", cfg.workers.ssh_user);
                println!("When done: homelab-vm release {name} --claim {code}");
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    bail!("{name} did not come up. Release it with: homelab-vm release {name} --claim {code}");
}

async fn cmd_exec(
    cfg: &Config,
    pve: &ProxmoxClient,
    claim: &str,
    name: &str,
    command: &[String],
) -> Result<()> {
    if command.is_empty() {
        bail!("provide a worker command");
    }

    let subnet: Ipv4Net = cfg
        .network
        .worker_subnet
        .parse()
        .with_context(|| format!("invalid worker_subnet {}", cfg.network.worker_subnet))?;
    let mgmt_ip: Option<Ipv4Addr> = cfg.network.mgmt_ip.parse().ok();

    let (vmid, ip) = {
        let _lock = FileLock::acquire(&cfg.lock_file_path())?;
        let all = spares(pve).await?;
        let (g, c) = all.get(name).ok_or_else(|| anyhow!("unknown spare"))?;
        let desc = c.get("description").and_then(Value::as_str).unwrap_or("");
        if cfg.workers.essential_vm_name(g.vmid).is_some()
            || !has_tag(c, "busy")
            || !desc.contains(&format!("[claim {claim}]"))
        {
            bail!("no matching active reservation");
        }
        if !pve.is_running(g.vmid).await? {
            bail!("worker stopped");
        }
        let ip = pve
            .guest_ip("qemu", g.vmid, "running")
            .await
            .ok_or_else(|| anyhow!("no valid worker address"))?;
        let parsed: Ipv4Addr = ip
            .parse()
            .map_err(|_| anyhow!("no valid worker address"))?;
        if Some(parsed) == mgmt_ip || !subnet.contains(&parsed) {
            bail!("no valid worker address");
        }
        (g.vmid, ip)
    };

    eprintln!("Routing to {name} (VM {vmid}, {ip})");
    let joined_cmd = shell_words::join(command);
    let script = format!("mkdir -p \"$HOME/work\" && cd \"$HOME/work\" && exec {joined_cmd}");
    let remote = shell_words::join(["bash", "-lc", &script]);

    let err = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ForwardAgent=no",
            &format!("{}@{ip}", cfg.workers.ssh_user),
            &remote,
        ])
        .exec();
    Err(anyhow!("failed to exec ssh: {err}"))
}

async fn cmd_release(
    cfg: &Config,
    pve: &ProxmoxClient,
    name: &str,
    claim: &str,
    user_confirmed: bool,
) -> Result<()> {
    let _lock = FileLock::acquire(&cfg.lock_file_path())?;
    let all = spares(pve).await?;
    let (g, c) = all
        .get(name)
        .ok_or_else(|| anyhow!("{name} is not a spare"))?;
    if !has_tag(c, "busy") {
        bail!("{name} is already free");
    }
    let desc = c.get("description").and_then(Value::as_str).unwrap_or("");
    if !desc.contains(&format!("[claim {claim}]")) && !user_confirmed {
        bail!("wrong claim code: another task is using {name}. Ask the user before resetting it");
    }

    let q = format!("{}/qemu/{}", pve.node_path(), g.vmid);
    if pve.is_running(g.vmid).await? {
        let upid = pve.post(&format!("{q}/status/stop"), &[]).await?;
        pve.wait_task(&upid, 600).await?;
    }
    let upid = pve.delete(&q, &[("purge", "1".to_string())]).await?;
    pve.wait_task(&upid, 600).await?;

    let net0 = c.get("net0").and_then(Value::as_str);
    build_spare(cfg, pve, g.vmid, name, net0).await?;
    println!("{name} is reset to clean and free again");
    Ok(())
}

async fn list_images(cfg: &Config, pve: &ProxmoxClient) -> Result<Vec<String>> {
    let items = pve
        .get(
            &format!(
                "{}/storage/{}/content",
                pve.node_path(),
                cfg.proxmox.iso_storage
            ),
            &[("content", "import".to_string())],
        )
        .await?;
    let needle = format!("/{}", cfg.workers.image_prefix);
    let mut out: Vec<String> = items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| i.get("volid").and_then(Value::as_str))
        .filter(|v| v.contains(&needle))
        .map(String::from)
        .collect();
    out.sort();
    Ok(out)
}

async fn cmd_update_image(cfg: &Config, pve: &ProxmoxClient) -> Result<()> {
    let old = list_images(cfg, pve).await?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(900))
        .build()?;

    let sums_url = format!("{}SHA512SUMS", cfg.workers.image_base_url);
    let sums = http.get(&sums_url).send().await?.error_for_status()?.text().await?;
    let suffix = format!(" {}", cfg.workers.image_name);
    let want = sums
        .lines()
        .find(|l| l.ends_with(&suffix))
        .and_then(|l| l.split_whitespace().next())
        .ok_or_else(|| anyhow!("{} not found in SHA512SUMS", cfg.workers.image_name))?
        .to_string();

    let short = &want[..want.len().min(12)];
    let name = format!("{}{short}.qcow2", cfg.workers.image_prefix);
    if old.iter().any(|v| v.ends_with(&format!("/{name}"))) {
        println!("Debian image is already current");
        return Ok(());
    }

    let tmp = tempfile::Builder::new().prefix("homelab-img-").tempdir_in("/var/tmp")?;
    let path = tmp.path().join(&name);
    println!("Downloading {}", cfg.workers.image_name);

    let img_url = format!("{}{}", cfg.workers.image_base_url, cfg.workers.image_name);
    let mut resp = http.get(&img_url).send().await?.error_for_status()?;
    let mut file = fs::File::create(&path)?;
    let mut hasher = Sha512::new();
    while let Some(chunk) = resp.chunk().await? {
        file.write_all(&chunk)?;
        hasher.update(&chunk);
    }
    drop(file);

    let got = hex::encode(hasher.finalize());
    if got != want {
        bail!("the downloaded image does not match Debian's checksum");
    }

    let upid = pve
        .upload_file(
            &format!(
                "{}/storage/{}/upload",
                pve.node_path(),
                cfg.proxmox.iso_storage
            ),
            "import",
            &path,
            &name,
        )
        .await?;
    pve.wait_task(&upid, 600).await?;

    for v in old {
        let enc = urlencoding::encode(&v);
        let upid = pve
            .delete(
                &format!(
                    "{}/storage/{}/content/{enc}",
                    pve.node_path(),
                    cfg.proxmox.iso_storage
                ),
                &[],
            )
            .await?;
        pve.wait_task(&upid, 600).await?;
    }
    println!("Image ready: {name}");
    Ok(())
}

fn find_ip_by_mac(subnet: Ipv4Net, mac: &str, limit_secs: u64) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(limit_secs);
    let mac_lower = mac.to_lowercase();
    let hosts: Vec<Ipv4Addr> = subnet.hosts().collect();

    while Instant::now() < deadline {
        let mut children = Vec::with_capacity(hosts.len());
        for ip in &hosts {
            if let Ok(child) = Command::new("ping")
                .args(["-c1", "-W1", &ip.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                children.push(child);
            }
        }
        for mut c in children {
            let _ = c.wait();
        }
        if let Ok(out) = Command::new("ip").args(["-4", "neigh"]).output() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.to_lowercase().contains(&mac_lower) && !line.contains("FAILED")
                    && let Some(ip) = line.split_whitespace().next() {
                        return Ok(ip.to_string());
                    }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    bail!("the VM got no network address");
}

fn run_ssh_script(user: &str, ip: &str, script: &str, timeout_secs: u64) -> Result<(bool, String, String)> {
    let mut child = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=5",
            "-o",
            "StrictHostKeyChecking=accept-new",
            &format!("{user}@{ip}"),
            "bash -s",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(script.as_bytes());
    }

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        if child.try_wait()?.is_some() {
            let out = child.wait_with_output()?;
            return Ok((
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).to_string(),
                String::from_utf8_lossy(&out.stderr).to_string(),
            ));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("ssh command timed out after {timeout_secs}s");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[allow(clippy::too_many_arguments)]
async fn cmd_create(
    cfg: &Config,
    pve: &ProxmoxClient,
    name: &str,
    purpose: &str,
    by: Option<&str>,
    temp: bool,
    autostart: bool,
    cores: u32,
    memory: u64,
    disk: u64,
) -> Result<()> {
    let name_re = Regex::new(r"^[a-z0-9]([a-z0-9-]{0,40}[a-z0-9])?$").unwrap();
    if !name_re.is_match(name) {
        bail!("use a name with lowercase letters, numbers and dashes");
    }
    if pve.guests().await?.iter().any(|g| g.name.eq_ignore_ascii_case(name)) {
        bail!("a machine called {name} already exists");
    }

    pve.check_ram(memory, cfg.workers.min_free_ram_mb).await?;

    let pool = pve
        .get(
            &format!(
                "{}/storage/{}/status",
                pve.node_path(),
                cfg.proxmox.vm_storage
            ),
            &[],
        )
        .await?;
    let pool_used = value_as_u64(pool.get("used")).unwrap_or(0) as f64;
    let pool_total = value_as_u64(pool.get("total")).unwrap_or(1) as f64;
    let pool_avail = value_as_u64(pool.get("avail")).unwrap_or(0);
    if (pool_used / pool_total) * 100.0 > cfg.workers.max_pool_usage_pct {
        bail!(
            "the VM disk pool is over {:.0}% full",
            cfg.workers.max_pool_usage_pct
        );
    }
    if disk * (1 << 30) > pool_avail {
        bail!("the disk is larger than the free space in the pool");
    }

    let mut imgs = list_images(cfg, pve).await?;
    if imgs.is_empty() {
        cmd_update_image(cfg, pve).await?;
        imgs = list_images(cfg, pve).await?;
    }
    let latest_img = imgs
        .last()
        .ok_or_else(|| anyhow!("no cloud image available"))?;

    let keys = fs::read_to_string(cfg.authorized_keys_path())
        .with_context(|| {
            format!(
                "failed to read authorized_keys at {}",
                cfg.authorized_keys_path().display()
            )
        })?
        .trim()
        .to_string();

    let nextid = pve.get("/cluster/nextid", &[]).await?;
    let vmid = value_as_u64(Some(&nextid))
        .ok_or_else(|| anyhow!("unexpected /cluster/nextid response"))? as u32;
    let q = format!("{}/qemu/{vmid}", pve.node_path());

    println!("Creating VM {vmid} {name}: {cores} cores, {memory} MB RAM, {disk} GB disk");
    let upid = pve
        .post(
            &format!("{}/qemu", pve.node_path()),
            &[
                ("vmid", vmid.to_string()),
                ("name", name.to_string()),
                ("cores", cores.to_string()),
                ("memory", memory.to_string()),
                ("cpu", "host".to_string()),
                ("ostype", "l26".to_string()),
                ("scsihw", "virtio-scsi-single".to_string()),
                (
                    "net0",
                    format!("virtio,bridge={},firewall=1", cfg.proxmox.bridge),
                ),
                ("agent", "enabled=1".to_string()),
                ("serial0", "socket".to_string()),
                ("vga", "serial0".to_string()),
                ("boot", "order=scsi0".to_string()),
                (
                    "scsi0",
                    format!(
                        "{}:0,import-from={latest_img},discard=on,iothread=1",
                        cfg.proxmox.vm_storage
                    ),
                ),
                ("ide2", format!("{}:cloudinit", cfg.proxmox.vm_storage)),
                ("ciuser", cfg.workers.ssh_user.clone()),
                ("sshkeys", urlencoding::encode(&keys).into_owned()),
                ("ipconfig0", "ip=dhcp".to_string()),
                ("ciupgrade", "0".to_string()),
                ("onboot", if autostart && !temp { "1" } else { "0" }.to_string()),
                ("tags", if temp { "agent;temp" } else { "agent" }.to_string()),
                (
                    "description",
                    format!("{purpose} [by {}]", caller(by, &cfg.network.mgmt_name)),
                ),
            ],
        )
        .await?;
    pve.wait_task(&upid, 600).await?;

    let setup_res: Result<String> = async {
        let upid = pve
            .put(
                &format!("{q}/resize"),
                &[("disk", "scsi0".to_string()), ("size", format!("{disk}G"))],
            )
            .await?;
        pve.wait_task(&upid, 600).await?;

        {
            let _lock = FileLock::acquire(&cfg.lock_file_path())?;
            pve.check_ram(memory, cfg.workers.min_free_ram_mb).await?;
            let upid = pve.post(&format!("{q}/status/start"), &[]).await?;
            pve.wait_task(&upid, 600).await?;
        }

        let vm_cfg = pve.get(&format!("{q}/config"), &[]).await?;
        let net0 = vm_cfg.get("net0").and_then(Value::as_str).unwrap_or("");
        let mac_re = Regex::new(r"virtio=([0-9A-Fa-f:]{17})").unwrap();
        let mac = mac_re
            .captures(net0)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .ok_or_else(|| anyhow!("could not extract MAC from net0"))?;

        let subnet: Ipv4Net = cfg.network.worker_subnet.parse()?;
        let ip = tokio::task::spawn_blocking(move || find_ip_by_mac(subnet, &mac, 150)).await??;
        let _ = Command::new("ssh-keygen")
            .args(["-R", &ip])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        println!("Started at {ip}, installing Docker and Claude Code");
        for _ in 0..40 {
            if run_ssh_script(&cfg.workers.ssh_user, &ip, "true", 15)
                .map(|r| r.0)
                .unwrap_or(false)
            {
                break;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }

        let user = cfg.workers.ssh_user.clone();
        let ip_clone = ip.clone();
        let (ok, stdout, stderr) =
            tokio::task::spawn_blocking(move || run_ssh_script(&user, &ip_clone, SETUP_SCRIPT, 600))
                .await??;
        if !ok {
            let msg = if !stderr.trim().is_empty() {
                stderr.trim().to_string()
            } else {
                stdout.trim().to_string()
            };
            let tail = &msg[msg.len().saturating_sub(800)..];
            bail!("setup failed: {tail}");
        }
        if !stdout.trim().is_empty() {
            println!("{}", stdout.trim());
        }
        Ok(ip)
    }
    .await;

    match setup_res {
        Ok(ip) => {
            println!(
                "Ready: VM {vmid} {name}{}\nLogin: ssh {}@{ip}",
                if temp { " (temporary)" } else { "" },
                cfg.workers.ssh_user
            );
            Ok(())
        }
        Err(e) => {
            let hint = if temp {
                ""
            } else {
                " --user-confirmed (ask the user first)"
            };
            bail!(
                "{e}\nVM {vmid} {name} exists but is not fully set up. Fix it, or remove it with: \
                 homelab-vm remove {vmid} {name}{hint}"
            );
        }
    }
}

async fn cmd_remove(
    cfg: &Config,
    pve: &ProxmoxClient,
    id: u32,
    name: &str,
    user_confirmed: bool,
) -> Result<()> {
    if let Some(essential) = cfg.workers.essential_vm_name(id) {
        bail!("{id} is {essential}; removing it cuts off management or remote access");
    }
    let guests = pve.guests().await?;
    let g = guests
        .iter()
        .find(|g| g.vmid == id)
        .ok_or_else(|| anyhow!("there is no machine {id}"))?;
    if g.guest_type != "qemu" {
        bail!("{id} is a container; this only removes VMs");
    }
    if g.name != name {
        bail!("{id} is called {}, not {name}", g.name);
    }
    if g.is_template() {
        bail!("{name} is the template the spares depend on");
    }

    let q = format!("{}/qemu/{id}", pve.node_path());
    let c = pve.get(&format!("{q}/config"), &[]).await?;
    if has_tag(&c, "spare") {
        bail!("{name} is a spare; use homelab-vm release");
    }
    if value_is_truthy(c.get("protection")) {
        bail!("{name} is protected against deletion");
    }
    if !has_tag(&c, "temp") && !user_confirmed {
        bail!("{name} is not temporary. Ask the user, then add --user-confirmed");
    }

    let ip = pve.guest_ip("qemu", id, &g.status).await;
    if pve.is_running(id).await? {
        let upid = pve.post(&format!("{q}/status/stop"), &[]).await?;
        pve.wait_task(&upid, 600).await?;
    }
    let upid = pve.delete(&q, &[("purge", "1".to_string())]).await?;
    pve.wait_task(&upid, 600).await?;

    if let Some(ip) = ip {
        let _ = Command::new("ssh-keygen")
            .args(["-R", &ip])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    println!("Removed VM {id} {name} and its disks");
    Ok(())
}
