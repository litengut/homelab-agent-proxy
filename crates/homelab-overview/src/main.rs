mod probe;
mod t3;

use anyhow::Result;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Json};
use axum::routing::{get, post};
use axum::Router;
use futures::future::join_all;
use homelab_core::config::Config;
use homelab_core::model::{
    ClusterGuest, extract_disk_gb, parse_description, parse_tags, value_as_f64, value_as_u64,
    value_is_truthy,
};
use homelab_core::proxmox::ProxmoxClient;
use probe::{SshProber, VmActivity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use t3::{T3Resolver, T3ThreadInfo};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock};
use tracing::{error, info, warn};

const INDEX_HTML: &str = include_str!("static/index.html");

struct AppState {
    cfg: Config,
    pve: ProxmoxClient,
    prober: SshProber,
    t3: T3Resolver,
    snapshot: RwLock<Value>,
    last_manual_refresh: Mutex<Option<Instant>>,
    /// Tracks when each busy spare was last seen active (SSH session, active process, or running T3 thread).
    last_active: Mutex<HashMap<u32, Instant>>,
    /// Prevents overlapping auto/manual release tasks for the same VM name.
    releasing: Mutex<HashSet<String>>,
}

#[derive(Debug, Clone, Serialize)]
struct GuestView {
    vmid: u32,
    #[serde(rename = "type")]
    kind: String,
    raw_type: String,
    name: String,
    latin: Option<String>,
    status: String,
    ip: Option<String>,
    cores: u64,
    memory_mb: u64,
    mem_used_mb: u64,
    maxmem_bytes: u64,
    cpu_pct: f64,
    disk_gb: Option<f64>,
    uptime: u64,
    tags: Vec<String>,
    is_template: bool,
    is_spare: bool,
    is_busy: bool,
    is_agent: bool,
    is_temp: bool,
    autostart: bool,
    protected: bool,
    has_gpu: bool,
    gpu_count: usize,
    purpose: String,
    since: Option<String>,
    claimed_by: Option<String>,
    thread_id: Option<String>,
    t3_thread: Option<T3ThreadInfo>,
    idle_seconds: Option<u64>,
    is_idle_stale: bool,
    description: String,
    activity: Option<VmActivity>,
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

async fn inspect_guest(state: &AppState, g: ClusterGuest) -> Result<GuestView> {
    let gtype = g.guest_type.clone();
    let vmid = g.vmid;
    let node = state.pve.node_path();

    let cfg_path = format!("{node}/{gtype}/{vmid}/config");
    let cur_path = format!("{node}/{gtype}/{vmid}/status/current");
    let (cfg, cur) = tokio::try_join!(
        state.pve.get(&cfg_path, &[]),
        state.pve.get(&cur_path, &[]),
    )?;

    let status = cur
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or(&g.status)
        .to_string();
    let name = cfg
        .get("name")
        .or_else(|| cfg.get("hostname"))
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| {
            if g.name.is_empty() {
                format!("vm-{vmid}")
            } else {
                g.name.clone()
            }
        });
    let tag_list = parse_tags(
        cfg.get("tags")
            .and_then(Value::as_str)
            .or(g.tags.as_deref()),
    );
    let desc = parse_description(cfg.get("description").and_then(Value::as_str));
    let is_template = g.is_template() || value_is_truthy(cfg.get("template"));
    let gpu_count = cfg
        .as_object()
        .map(|m| m.keys().filter(|k| k.starts_with("hostpci")).count())
        .unwrap_or(0);

    let ip = if !is_template {
        state.pve.guest_ip(&gtype, vmid, &status).await
    } else {
        None
    };

    let activity = if !is_template
        && status == "running"
        && tag_list.iter().any(|t| t == "agent")
    {
        match &ip {
            Some(addr) => Some(state.prober.probe(addr).await),
            None => None,
        }
    } else {
        None
    };

    let cfg_mem_mb = value_as_u64(cfg.get("memory"));
    let maxmem_bytes = value_as_u64(cur.get("maxmem"))
        .filter(|&v| v > 0)
        .unwrap_or_else(|| cfg_mem_mb.unwrap_or(512) * 1024 * 1024);
    let mem_bytes = if status == "running" {
        value_as_u64(cur.get("mem")).unwrap_or(0)
    } else {
        0
    };
    let cpu_pct = if status == "running" {
        (value_as_f64(cur.get("cpu")).unwrap_or(0.0) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    let is_spare = tag_list.iter().any(|t| t == "spare") && !is_template;
    let is_busy = tag_list.iter().any(|t| t == "busy");
    let is_agent = tag_list.iter().any(|t| t == "agent") && !is_template;
    let is_temp = tag_list.iter().any(|t| t == "temp");

    Ok(GuestView {
        vmid,
        kind: if is_template {
            "template".into()
        } else if gtype == "qemu" {
            "VM".into()
        } else {
            "CT".into()
        },
        raw_type: gtype,
        latin: state.cfg.workers.labels.get(&name).cloned(),
        name,
        status: status.clone(),
        ip,
        cores: value_as_u64(cfg.get("cores"))
            .or_else(|| value_as_u64(cur.get("cpus")))
            .unwrap_or(1),
        memory_mb: cfg_mem_mb.unwrap_or(maxmem_bytes / (1024 * 1024)),
        mem_used_mb: (mem_bytes as f64 / (1024.0 * 1024.0)).round() as u64,
        maxmem_bytes,
        cpu_pct,
        disk_gb: extract_disk_gb(&cfg),
        uptime: if status == "running" {
            value_as_u64(cur.get("uptime")).unwrap_or(0)
        } else {
            0
        },
        tags: tag_list,
        is_template,
        is_spare,
        is_busy,
        is_agent,
        is_temp,
        autostart: value_is_truthy(cfg.get("onboot")),
        protected: value_is_truthy(cfg.get("protection")),
        has_gpu: gpu_count > 0,
        gpu_count,
        purpose: desc.purpose,
        since: desc.since,
        claimed_by: desc.claimed_by,
        thread_id: desc.thread_id,
        t3_thread: None,
        idle_seconds: None,
        is_idle_stale: false,
        description: desc.raw_clean,
        activity,
    })
}

async fn collect_snapshot(state: &AppState) -> Result<Value> {
    let node = state.pve.node_path();
    let status_path = format!("{node}/status");
    let vm_storage_path = format!("{node}/storage/{}/status", state.cfg.proxmox.vm_storage);
    let iso_storage_path = format!("{node}/storage/{}/status", state.cfg.proxmox.iso_storage);
    let (node_status, storage_lvm, storage_local, mut raw_guests) = tokio::try_join!(
        state.pve.get(&status_path, &[]),
        state.pve.get(&vm_storage_path, &[]),
        state.pve.get(&iso_storage_path, &[]),
        state.pve.guests(),
    )?;

    raw_guests.sort_by_key(|g| g.vmid);
    let results = join_all(raw_guests.into_iter().map(|g| inspect_guest(state, g))).await;
    let mut guests = Vec::with_capacity(results.len());
    for r in results {
        guests.push(r?);
    }

    // Correlate active agent VMs with T3 Code threads (via [thread ...], /proc, and statev2.sqlite)
    let active_agent_ips: Vec<String> = guests
        .iter()
        .filter(|g| g.is_agent && (g.is_busy || g.status == "running"))
        .filter_map(|g| g.ip.clone())
        .collect();
    state.t3.refresh_proc_matches(&active_agent_ips);

    let now = Instant::now();
    let warn_secs = state.cfg.overview.idle_warn_minutes.saturating_mul(60);
    let auto_release_secs = state.cfg.overview.auto_release_idle_minutes.saturating_mul(60);
    let mut to_auto_release: Vec<String> = Vec::new();
    let active_vmids: HashSet<u32> = guests
        .iter()
        .filter(|g| g.is_spare && g.is_busy)
        .map(|g| g.vmid)
        .collect();

    {
        let mut last_active = state.last_active.lock().await;
        last_active.retain(|vmid, _| active_vmids.contains(vmid));

        for g in &mut guests {
            if g.is_agent && (g.is_busy || g.status == "running") {
                g.t3_thread = state
                    .t3
                    .resolve_for_vm(g.thread_id.as_deref(), &g.name, g.ip.as_deref());
            }

            if g.is_spare && g.is_busy {
                let has_ssh = g
                    .activity
                    .as_ref()
                    .map(|a| !a.sessions.is_empty())
                    .unwrap_or(false);
                let has_proc = g
                    .activity
                    .as_ref()
                    .map(|a| !a.processes.is_empty())
                    .unwrap_or(false);
                let thread_running = g
                    .t3_thread
                    .as_ref()
                    .map(|t| t.is_running)
                    .unwrap_or(false);

                if has_ssh || has_proc || thread_running {
                    last_active.insert(g.vmid, now);
                    g.idle_seconds = Some(0);
                    g.is_idle_stale = false;
                } else {
                    let ts = *last_active.entry(g.vmid).or_insert(now);
                    let idle = now.saturating_duration_since(ts).as_secs();
                    g.idle_seconds = Some(idle);
                    g.is_idle_stale = warn_secs > 0 && idle >= warn_secs;
                    if auto_release_secs > 0 && idle >= auto_release_secs {
                        to_auto_release.push(g.name.clone());
                    }
                }
            }
        }
    }

    for vm_name in to_auto_release {
        let should_run = {
            let mut rel = state.releasing.lock().await;
            rel.insert(vm_name.clone())
        };
        if should_run {
            warn!(
                "auto-releasing idle spare {vm_name} after {} minutes of inactivity",
                state.cfg.overview.auto_release_idle_minutes
            );
            let name_clone = vm_name.clone();
            if let Err(err) = run_homelab_vm_release(&name_clone).await {
                error!("auto-release of {name_clone} failed: {err:#}");
            }
            state.releasing.lock().await.remove(&name_clone);
        }
    }

    let mem_total = value_as_u64(node_status.pointer("/memory/total")).unwrap_or(0);
    let mem_used = value_as_u64(node_status.pointer("/memory/used")).unwrap_or(0);
    let promised_bytes: u64 = guests
        .iter()
        .filter(|g| !g.is_template && g.status == "running")
        .map(|g| g.maxmem_bytes)
        .sum();
    let effective_used = mem_used.max(promised_bytes);
    let reserve_mb = state.cfg.workers.min_free_ram_mb;
    let avail_for_vms_mb = (mem_total.saturating_sub(effective_used) / (1024 * 1024))
        .saturating_sub(reserve_mb);
    let spare_slots_left = avail_for_vms_mb / state.cfg.workers.spare_ram_mb.max(1);

    let spares: Vec<_> = guests.iter().filter(|g| g.is_spare).cloned().collect();
    let spawned: Vec<_> = guests
        .iter()
        .filter(|g| g.is_agent && !g.is_spare)
        .cloned()
        .collect();
    let templates: Vec<_> = guests.iter().filter(|g| g.is_template).cloned().collect();
    let mut other: Vec<_> = guests
        .iter()
        .filter(|g| !g.is_spare && !g.is_agent && !g.is_template)
        .cloned()
        .collect();
    other.sort_by_key(|g| (if g.status == "running" { 0u8 } else { 1u8 }, g.vmid));

    let fmt_storage = |s: &Value| {
        let used = value_as_u64(s.get("used")).unwrap_or(0) as f64;
        let total = value_as_u64(s.get("total")).unwrap_or(0) as f64;
        let gb = 1024_f64.powi(3);
        json!({
            "used_gb": (used / gb * 10.0).round() / 10.0,
            "total_gb": (total / gb * 10.0).round() / 10.0,
            "pct": if total > 0.0 { (used / total * 1000.0).round() / 10.0 } else { 0.0 },
        })
    };

    let ui_url = state
        .cfg
        .proxmox
        .ui_url
        .clone()
        .unwrap_or_else(|| state.pve.derived_ui_url());
    let host_ip = state
        .cfg
        .proxmox
        .host_ip
        .clone()
        .unwrap_or_else(|| state.pve.derived_host());

    Ok(json!({
        "ready": true,
        "updated_at": unix_now(),
        "error": Value::Null,
        "host": {
            "name": state.cfg.proxmox.node,
            "ip": host_ip,
            "proxmox_ui_url": ui_url,
            "t3_environment_id": state.t3.environment_id(),
            "t3_lan_port": state.cfg.t3.lan_port,
            "t3_https_url": state.cfg.t3.https_url,
            "allow_release": state.cfg.overview.allow_release,
            "idle_warn_minutes": state.cfg.overview.idle_warn_minutes,
            "auto_release_idle_minutes": state.cfg.overview.auto_release_idle_minutes,
            "mgmt_name": state.cfg.network.mgmt_name,
            "mgmt_ip": state.cfg.network.mgmt_ip,
            "ssh_user": state.cfg.workers.ssh_user,
            "cpu_pct": (value_as_f64(node_status.get("cpu")).unwrap_or(0.0) * 1000.0).round() / 10.0,
            "cores": value_as_u64(node_status.pointer("/cpuinfo/cpus")).unwrap_or(0),
            "cpu_model": node_status.pointer("/cpuinfo/model").and_then(Value::as_str).unwrap_or(""),
            "loadavg": node_status.get("loadavg").cloned().unwrap_or_else(|| json!([])),
            "uptime": value_as_u64(node_status.get("uptime")).unwrap_or(0),
            "mem_total_mb": (mem_total as f64 / (1024.0 * 1024.0)).round() as u64,
            "mem_used_mb": (mem_used as f64 / (1024.0 * 1024.0)).round() as u64,
            "mem_promised_mb": (promised_bytes as f64 / (1024.0 * 1024.0)).round() as u64,
            "mem_avail_for_vms_mb": avail_for_vms_mb,
            "mem_reserve_mb": reserve_mb,
            "spare_slots_left": spare_slots_left,
            "storage_lvm": fmt_storage(&storage_lvm),
            "storage_local": fmt_storage(&storage_local),
        },
        "summary": {
            "spares_total": spares.len(),
            "spares_in_use": spares.iter().filter(|g| g.is_busy || g.status == "running").count(),
            "spares_free": spares.iter().filter(|g| !g.is_busy && g.status != "running").count(),
            "spawned_total": spawned.len(),
            "spawned_running": spawned.iter().filter(|g| g.status == "running").count(),
            "spawned_temp": spawned.iter().filter(|g| g.is_temp).count(),
            "other_running": other.iter().filter(|g| g.status == "running").count(),
            "other_stopped": other.iter().filter(|g| g.status != "running").count(),
        },
        "spares": spares,
        "spawned": spawned,
        "templates": templates,
        "other": other,
    }))
}

async fn refresh_once(state: &AppState) {
    match collect_snapshot(state).await {
        Ok(snap) => {
            *state.snapshot.write().await = snap;
        }
        Err(err) => {
            error!("poll failed: {err:#}");
            let mut guard = state.snapshot.write().await;
            if let Some(obj) = guard.as_object_mut() {
                obj.insert("error".into(), json!(err.to_string()));
                obj.insert("last_error_at".into(), json!(unix_now()));
            }
        }
    }
}

async fn index_handler() -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Html(INDEX_HTML),
    )
}

async fn status_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let body = state.snapshot.read().await.clone();
    ([(header::CACHE_CONTROL, "no-store")], Json(body))
}

async fn refresh_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let should_refresh = {
        let mut last = state.last_manual_refresh.lock().await;
        match *last {
            Some(t) if t.elapsed() < Duration::from_secs(2) => false,
            _ => {
                *last = Some(Instant::now());
                true
            }
        }
    };
    if should_refresh {
        refresh_once(&state).await;
    }
    let body = state.snapshot.read().await.clone();
    ([(header::CACHE_CONTROL, "no-store")], Json(body))
}

async fn run_homelab_vm_release(name: &str) -> Result<String> {
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || name.is_empty()
    {
        anyhow::bail!("invalid VM name");
    }
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("homelab-vm")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from("homelab-vm"));

    let out = Command::new(exe)
        .args(["release", name, "--user-confirmed"])
        .output()
        .await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        anyhow::bail!(
            "{}",
            if !stderr.trim().is_empty() {
                stderr.trim().to_string()
            } else {
                stdout.trim().to_string()
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[derive(Deserialize)]
struct ReleaseRequest {
    name: String,
}

async fn release_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ReleaseRequest>,
) -> impl IntoResponse {
    if !state.cfg.overview.allow_release {
        return (
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"ok": false, "error": "Releasing VMs from the dashboard is disabled"})),
        );
    }
    let name = req.name.trim().to_string();
    let acquired = state.releasing.lock().await.insert(name.clone());
    if !acquired {
        return (
            StatusCode::CONFLICT,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"ok": false, "error": format!("{name} is already being released")})),
        );
    }
    let res = run_homelab_vm_release(&name).await;
    state.releasing.lock().await.remove(&name);

    match res {
        Ok(msg) => {
            info!("released spare {name} via dashboard: {msg}");
            refresh_once(&state).await;
            (
                StatusCode::OK,
                [(header::CACHE_CONTROL, "no-store")],
                Json(json!({"ok": true, "message": msg})),
            )
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"ok": false, "error": err.to_string()})),
        ),
    }
}

async fn healthz_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"ok": true})),
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "homelab_overview=info".into()),
        )
        .init();

    let cfg = Config::load(None)?;
    let pve = ProxmoxClient::from_config(&cfg)?;
    let prober = SshProber::new(
        cfg.workers.ssh_user.clone(),
        cfg.network.known_hosts.clone(),
        cfg.overview.ssh_cache_seconds,
    );
    let t3 = T3Resolver::new(cfg.t3_state_db_path(), cfg.t3_environment_id_path());

    let state = Arc::new(AppState {
        cfg: cfg.clone(),
        pve,
        prober,
        t3,
        snapshot: RwLock::new(json!({
            "ready": false,
            "updated_at": 0,
            "error": "Starting initial poll..."
        })),
        last_manual_refresh: Mutex::new(None),
        last_active: Mutex::new(HashMap::new()),
        releasing: Mutex::new(HashSet::new()),
    });

    let bg = state.clone();
    let poll_secs = cfg.overview.poll_seconds.max(1);
    tokio::spawn(async move {
        loop {
            refresh_once(&bg).await;
            tokio::time::sleep(Duration::from_secs(poll_secs)).await;
        }
    });

    let app = Router::new()
        .route("/", get(index_handler))
        .route("/index.html", get(index_handler))
        .route("/api/status", get(status_handler))
        .route("/api/refresh", post(refresh_handler))
        .route("/api/release", post(release_handler))
        .route("/healthz", get(healthz_handler))
        .with_state(state);

    let addr: SocketAddr = format!("{}:{}", cfg.overview.bind, cfg.overview.port).parse()?;
    info!("homelab-overview listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
