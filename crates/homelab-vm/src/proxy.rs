use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, Utc};
use clap::Subcommand;
use homelab_core::cliproxy::{
    CliProxyClient, CredentialView, QuotaWindow, install_tunnel_unit, sync_client_configs,
    tunnel_control, tunnel_status,
};
use homelab_core::config::Config;
use homelab_core::proxmox::ProxmoxClient;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Subcommand)]
pub enum ProxyCommands {
    /// Show CLIProxyAPI container, SSH tunnel, server version, and live usage limits
    Status {
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Show live usage limits and reset times for all configured providers
    #[command(visible_aliases = ["usage", "quota"])]
    Limits {
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// List credentials, health, request counts, and active cooldowns
    #[command(visible_alias = "creds")]
    Credentials,
    /// Enable a disabled credential in CLIProxyAPI
    Enable { name: String },
    /// Disable a credential in CLIProxyAPI
    Disable { name: String },
    /// Refresh OAuth token for one credential (or all credentials if omitted)
    Refresh { name: Option<String> },
    /// Reset active routing cooldowns for a credential
    ResetCooldown { name: String },
    /// Manage the local SSH tunnel systemd user service
    Tunnel {
        #[command(subcommand)]
        action: TunnelAction,
    },
    /// Manage the CLIProxyAPI Proxmox LXC container
    Ct {
        #[command(subcommand)]
        action: CtAction,
    },
    /// Sync local Claude Code and Codex client configs to the configured CLIProxyAPI URL/key
    SyncClients,
}

#[derive(Subcommand)]
pub enum TunnelAction {
    Status,
    Start,
    Stop,
    Restart,
    /// Generate/update ~/.config/systemd/user/<tunnel_service> and enable it
    Install {
        /// Override tunnel destination host/IP (defaults to config or Proxmox CT IP)
        #[arg(long)]
        host: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum CtAction {
    Status,
    Start,
    Stop,
    Restart,
}

pub async fn run_proxy(cfg: &Config, cmd: ProxyCommands) -> Result<()> {
    let client = CliProxyClient::from_config(cfg)?;

    match cmd {
        ProxyCommands::Status { json } => {
            let (snap, _) = client.collect_snapshot(cfg, true, &HashMap::new()).await;
            if json {
                println!("{}", serde_json::to_string_pretty(&snap)?);
                return Ok(());
            }

            if let Some(vmid) = cfg.cliproxy.ct_vmid
                && let Ok(pve) = ProxmoxClient::from_config(cfg)
            {
                let cur_path = format!("{}/lxc/{vmid}/status/current", pve.node_path());
                if let Ok(cur) = pve.get(&cur_path, &[]).await {
                    let st = cur
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    let name = cur
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("cliproxyapi");
                    let ip = pve
                        .guest_ip("lxc", vmid, st)
                        .await
                        .unwrap_or_else(|| "-".into());
                    println!("Container : CT {vmid} ({name}) · {st} · {ip}");
                }
            }

            let t = &snap.tunnel;
            println!(
                "Tunnel    : {} · {} ({}){}",
                t.service,
                t.active_state,
                t.sub_state,
                t.pid.map(|p| format!(" · pid {p}")).unwrap_or_default()
            );

            if snap.reachable {
                let ver = snap.version.as_deref().unwrap_or("unknown");
                let latest = snap
                    .latest_version
                    .as_deref()
                    .map(|l| format!(" (latest v{l})"))
                    .unwrap_or_default();
                let models = snap
                    .models_count
                    .map(|n| format!(" · {n} models"))
                    .unwrap_or_default();
                println!("Proxy API : {} · reachable · v{ver}{latest}{models}", snap.url);
            } else {
                println!(
                    "Proxy API : {} · UNREACHABLE ({})",
                    snap.url,
                    snap.error.as_deref().unwrap_or("connection failed")
                );
                return Ok(());
            }

            println!();
            print_limits(&snap.credentials);
            Ok(())
        }
        ProxyCommands::Limits { json } => {
            let (snap, _) = client.collect_snapshot(cfg, true, &HashMap::new()).await;
            if !snap.reachable {
                bail!(
                    "CLIProxyAPI at {} is unreachable: {}",
                    snap.url,
                    snap.error.as_deref().unwrap_or("unknown error")
                );
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&snap.credentials)?);
            } else {
                print_limits(&snap.credentials);
            }
            Ok(())
        }
        ProxyCommands::Credentials => {
            let (snap, _) = client.collect_snapshot(cfg, false, &HashMap::new()).await;
            if !snap.reachable {
                bail!(
                    "CLIProxyAPI at {} is unreachable: {}",
                    snap.url,
                    snap.error.as_deref().unwrap_or("unknown error")
                );
            }
            for c in &snap.credentials {
                let state = if c.disabled {
                    "disabled"
                } else if c.unavailable {
                    "unavailable"
                } else {
                    c.status.as_str()
                };
                println!(
                    "{:<24} {:<12} {:<12} {:<24} ok:{:<4} err:{:<3} cooldowns:{}",
                    c.name,
                    c.provider,
                    state,
                    c.account,
                    c.success,
                    c.failed,
                    c.cooldowns.len()
                );
                if let Some(msg) = &c.status_message {
                    println!("  note: {msg}");
                }
                for cd in &c.cooldowns {
                    println!(
                        "  cooldown: {} {} ({}, {}s left)",
                        cd.scope,
                        cd.model_key.as_deref().unwrap_or("account"),
                        cd.reason,
                        cd.remaining_seconds.unwrap_or(0)
                    );
                }
            }
            Ok(())
        }
        ProxyCommands::Enable { name } => {
            client.set_credential_disabled(&name, false).await?;
            println!("Enabled credential {name}");
            Ok(())
        }
        ProxyCommands::Disable { name } => {
            client.set_credential_disabled(&name, true).await?;
            println!("Disabled credential {name}");
            Ok(())
        }
        ProxyCommands::Refresh { name } => {
            client.refresh_credential(name.as_deref()).await?;
            match name {
                Some(n) => println!("Refreshed credential {n}"),
                None => println!("Refreshed all credentials"),
            }
            Ok(())
        }
        ProxyCommands::ResetCooldown { name } => {
            client.reset_cooldown(&name).await?;
            println!("Reset cooldowns for {name}");
            Ok(())
        }
        ProxyCommands::Tunnel { action } => match action {
            TunnelAction::Status => {
                let st = tunnel_status(&cfg.cliproxy.tunnel_service).await;
                println!(
                    "{}: {} ({}){}",
                    st.service,
                    st.active_state,
                    st.sub_state,
                    st.pid.map(|p| format!(" pid={p}")).unwrap_or_default()
                );
                if let Some(since) = st.since {
                    println!("Active since: {since}");
                }
                Ok(())
            }
            TunnelAction::Start => {
                let st = tunnel_control(&cfg.cliproxy.tunnel_service, "start").await?;
                println!("{}: {} ({})", st.service, st.active_state, st.sub_state);
                Ok(())
            }
            TunnelAction::Stop => {
                let st = tunnel_control(&cfg.cliproxy.tunnel_service, "stop").await?;
                println!("{}: {} ({})", st.service, st.active_state, st.sub_state);
                Ok(())
            }
            TunnelAction::Restart => {
                let st = tunnel_control(&cfg.cliproxy.tunnel_service, "restart").await?;
                println!("{}: {} ({})", st.service, st.active_state, st.sub_state);
                Ok(())
            }
            TunnelAction::Install { host } => {
                let resolved_host = if let Some(h) = host {
                    h
                } else if let Some(h) = cfg.cliproxy.tunnel_host.clone() {
                    h
                } else if let Some(vmid) = cfg.cliproxy.ct_vmid {
                    let pve = ProxmoxClient::from_config(cfg)?;
                    pve.guest_ip("lxc", vmid, "running")
                        .await
                        .ok_or_else(|| anyhow!("could not determine IP of CT {vmid}; pass --host"))?
                } else {
                    bail!("set cliproxy.tunnel_host or cliproxy.ct_vmid in config.toml, or pass --host");
                };
                let path = install_tunnel_unit(cfg, &resolved_host).await?;
                println!(
                    "Installed and started {} -> {} ({})",
                    cfg.cliproxy.tunnel_service,
                    resolved_host,
                    path.display()
                );
                Ok(())
            }
        },
        ProxyCommands::Ct { action } => {
            let vmid = cfg.cliproxy.ct_vmid.ok_or_else(|| {
                anyhow!("cliproxy.ct_vmid is not configured in ~/.config/homelab/config.toml")
            })?;
            let pve = ProxmoxClient::from_config(cfg)?;
            let base = format!("{}/lxc/{vmid}", pve.node_path());
            match action {
                CtAction::Status => {
                    let cur = pve.get(&format!("{base}/status/current"), &[]).await?;
                    let st = cur
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    let name = cur
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("cliproxyapi");
                    let ip = pve
                        .guest_ip("lxc", vmid, st)
                        .await
                        .unwrap_or_else(|| "-".into());
                    println!("CT {vmid} ({name}): {st} · IP {ip}");
                    Ok(())
                }
                CtAction::Start => {
                    let upid = pve.post(&format!("{base}/status/start"), &[]).await?;
                    pve.wait_task(&upid, 180)
                        .await
                        .context("starting CLIProxyAPI CT")?;
                    println!("Started CT {vmid}");
                    Ok(())
                }
                CtAction::Stop => {
                    let upid = pve.post(&format!("{base}/status/stop"), &[]).await?;
                    pve.wait_task(&upid, 180)
                        .await
                        .context("stopping CLIProxyAPI CT")?;
                    println!("Stopped CT {vmid}");
                    Ok(())
                }
                CtAction::Restart => {
                    let upid = pve.post(&format!("{base}/status/reboot"), &[]).await?;
                    pve.wait_task(&upid, 180)
                        .await
                        .context("restarting CLIProxyAPI CT")?;
                    println!("Restarted CT {vmid}");
                    Ok(())
                }
            }
        }
        ProxyCommands::SyncClients => {
            let paths = sync_client_configs(cfg)?;
            println!("Synced CLIProxyAPI client configs ({}):", cfg.cliproxy.url);
            for p in paths {
                println!("  - {}", p.display());
            }
            Ok(())
        }
    }
}

fn print_limits(creds: &[CredentialView]) {
    if creds.is_empty() {
        println!("No credentials configured in CLIProxyAPI.");
        return;
    }
    for c in creds {
        let state = if c.disabled {
            "DISABLED"
        } else if c.unavailable {
            "LIMIT/UNAVAILABLE"
        } else {
            c.status.as_str()
        };
        let plan = c
            .plan_type
            .as_deref()
            .map(|p| format!(" [{p}]"))
            .unwrap_or_default();
        println!(
            "{} ({}){plan} — {} · {} [{}]",
            c.provider.to_uppercase(),
            c.name,
            c.account,
            state,
            c.quota_source
        );
        if c.windows.is_empty() {
            if let Some(err) = &c.quota_error {
                println!("  (no quota data: {err})");
            } else {
                println!("  (no usage windows reported)");
            }
        } else {
            for w in &c.windows {
                print_window(w);
            }
        }
        if !c.cooldowns.is_empty() {
            println!("  Cooldowns: {}", c.cooldowns.len());
        }
        println!();
    }
}

fn print_window(w: &QuotaWindow) {
    let prefix = w
        .group
        .as_deref()
        .map(|g| format!("{g} · "))
        .unwrap_or_default();
    let label = format!("{prefix}{}", w.label);
    let filled = ((w.used_pct / 100.0) * 16.0).round().clamp(0.0, 16.0) as usize;
    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(16 - filled));
    let reset = format_reset(w.reset_at.as_deref(), w.reset_at_unix);
    println!(
        "  {:<36} [{}] {:>5.1}% used  ({:>5.1}% left)  {}",
        label, bar, w.used_pct, w.remaining_pct, reset
    );
}

fn format_reset(iso: Option<&str>, unix: Option<i64>) -> String {
    let dt = unix
        .and_then(|ts| DateTime::<Utc>::from_timestamp(ts, 0))
        .or_else(|| {
            iso.and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc))
        });
    let Some(dt) = dt else {
        return String::new();
    };
    let now = Utc::now();
    let secs = (dt - now).num_seconds();
    if secs <= 0 {
        return "resets now".into();
    }
    let d = secs / 86400;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    let rel = if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    };
    let local_str = dt.with_timezone(&Local).format("%H:%M");
    format!("resets in {rel} ({local_str})")
}
