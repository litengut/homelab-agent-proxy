use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub proxmox: ProxmoxConfig,
    pub network: NetworkConfig,
    pub workers: WorkersConfig,
    pub overview: OverviewConfig,
    pub t3: T3Config,
    pub cliproxy: CliProxyConfig,
}


#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxmoxConfig {
    /// Proxmox node name (e.g. "pve").
    pub node: String,
    /// Path to env file containing PVE_URL and PVE_TOKEN.
    pub token_env: String,
    /// Path to Proxmox CA certificate PEM file (optional; if absent, system roots are used).
    pub ca_cert: String,
    /// Storage pool for VM disks.
    pub vm_storage: String,
    /// Storage for cloud-init / import images.
    pub iso_storage: String,
    /// Network bridge for newly created VMs.
    pub bridge: String,
    /// Optional Proxmox web UI URL (derived from PVE_URL if omitted).
    pub ui_url: Option<String>,
    /// Optional Proxmox host IP/hostname label (derived from PVE_URL if omitted).
    pub host_ip: Option<String>,
}

impl Default for ProxmoxConfig {
    fn default() -> Self {
        Self {
            node: "pve".into(),
            token_env: "~/.config/proxmox/token.env".into(),
            ca_cert: "~/.config/proxmox/ca.pem".into(),
            vm_storage: "local-lvm".into(),
            iso_storage: "local".into(),
            bridge: "vmbr0".into(),
            ui_url: None,
            host_ip: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    /// CIDR subnet allowed for worker VMs (e.g. "192.168.1.0/24").
    pub worker_subnet: String,
    /// IP address of the management proxy VM (never allowed as an exec target).
    pub mgmt_ip: String,
    /// Display name for the management proxy VM.
    pub mgmt_name: String,
    /// Optional IP -> human-readable host name map for SSH session display.
    pub known_hosts: BTreeMap<String, String>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            worker_subnet: "192.168.1.0/24".into(),
            mgmt_ip: "192.168.1.10".into(),
            mgmt_name: "mgmt".into(),
            known_hosts: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkersConfig {
    /// SSH username on worker VMs.
    pub ssh_user: String,
    /// Proxmox VM template name used to clone spare VMs.
    pub template_name: String,
    /// Path to SSH authorized_keys file injected into newly created VMs.
    pub authorized_keys: String,
    /// Path to the flock file used to serialize claim/exec/release operations.
    pub lock_file: String,
    /// Essential VM/CT IDs (as strings in TOML) that cannot be removed or targeted by `exec`.
    pub essential_vmids: BTreeMap<String, String>,
    /// Minimum free host RAM (MB) to keep available when starting/creating VMs.
    pub min_free_ram_mb: u64,
    /// Default RAM (MB) per spare VM (used to estimate remaining spare slots).
    pub spare_ram_mb: u64,
    /// Refuse creating new VMs if VM storage pool usage exceeds this percentage.
    pub max_pool_usage_pct: f64,
    /// Debian cloud image base URL.
    pub image_base_url: String,
    /// Debian cloud image filename.
    pub image_name: String,
    /// Uploaded image filename prefix in Proxmox storage.
    pub image_prefix: String,
    /// Optional VM name -> subtitle/meaning map for the overview UI.
    pub labels: BTreeMap<String, String>,
}

impl Default for WorkersConfig {
    fn default() -> Self {
        Self {
            ssh_user: "agent".into(),
            template_name: "forma".into(),
            authorized_keys: "~/.config/homelab/authorized_keys".into(),
            lock_file: "~/.config/homelab/lock".into(),
            essential_vmids: BTreeMap::new(),
            min_free_ram_mb: 2048,
            spare_ram_mb: 6144,
            max_pool_usage_pct: 80.0,
            image_base_url: "https://cloud.debian.org/images/cloud/trixie/latest/".into(),
            image_name: "debian-13-genericcloud-amd64.qcow2".into(),
            image_prefix: "homelab-debian13-".into(),
            labels: BTreeMap::new(),
        }
    }
}

impl WorkersConfig {
    pub fn essential_vm_name(&self, vmid: u32) -> Option<&str> {
        self.essential_vmids.get(&vmid.to_string()).map(String::as_str)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverviewConfig {
    pub bind: String,
    pub port: u16,
    pub poll_seconds: u64,
    pub ssh_cache_seconds: u64,
    /// Allow releasing/declaiming busy spares from the web dashboard.
    pub allow_release: bool,
    /// Mark a busy spare as stale/idle in the UI after this many idle minutes.
    pub idle_warn_minutes: u64,
    /// Automatically release a busy spare after this many idle minutes (0 = disabled).
    pub auto_release_idle_minutes: u64,
}

impl Default for OverviewConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0".into(),
            port: 3774,
            poll_seconds: 5,
            ssh_cache_seconds: 12,
            allow_release: true,
            idle_warn_minutes: 20,
            auto_release_idle_minutes: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct T3Config {
    /// Path to T3 Code's SQLite state database (read-only).
    pub state_db: String,
    /// Path to T3 Code's environment-id file.
    pub environment_id_file: String,
    /// T3 Code web port on LAN (used when dashboard is opened over http://).
    pub lan_port: u16,
    /// Optional explicit HTTPS base URL for T3 Code (defaults to https://<dashboard-host> when opened over https://).
    pub https_url: Option<String>,
}

impl Default for T3Config {
    fn default() -> Self {
        Self {
            state_db: "~/.t3/userdata/statev2.sqlite".into(),
            environment_id_file: "~/.t3/userdata/environment-id".into(),
            lan_port: 3773,
            https_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CliProxyConfig {
    /// Enable CLIProxyAPI management and usage limits display on the dashboard.
    pub enabled: bool,
    /// Local CLIProxyAPI base URL (typically tunneled to 127.0.0.1:8317).
    pub url: String,
    /// Path to file containing the CLIProxyAPI management bearer key.
    pub management_key_file: String,
    /// Path to file containing the CLIProxyAPI client API key (for /v1/models and client sync).
    pub client_key_file: String,
    /// Optional Proxmox CT/VM ID hosting CLIProxyAPI (e.g. 112).
    pub ct_vmid: Option<u32>,
    /// User systemd service name for the local SSH tunnel.
    pub tunnel_service: String,
    /// SSH user on the CLIProxyAPI container for the tunnel.
    pub tunnel_user: String,
    /// Host/IP of the CLIProxyAPI container for the SSH tunnel (optional; falls back to CT IP).
    pub tunnel_host: Option<String>,
    /// Path to the SSH private key used for the tunnel.
    pub tunnel_key: String,
    /// Local port forwarded by the tunnel.
    pub local_port: u16,
    /// Remote port inside the CLIProxyAPI container.
    pub remote_port: u16,
    /// Interval in seconds between upstream live quota refreshes (cached between polls).
    pub quota_poll_seconds: u64,
    /// Allow credential toggles, token refresh, cooldown reset, and tunnel/CT actions from the dashboard.
    pub allow_manage: bool,
    /// Path to Claude Code settings.json synced by `homelab-vm proxy sync-clients`.
    pub claude_settings: String,
    /// Path to Codex config.toml synced by `homelab-vm proxy sync-clients`.
    pub codex_config: String,
}

impl Default for CliProxyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            url: "http://127.0.0.1:8317".into(),
            management_key_file: "~/.config/cliproxyapi/management-key".into(),
            client_key_file: "~/.config/cliproxyapi/key".into(),
            ct_vmid: None,
            tunnel_service: "cliproxyapi-tunnel.service".into(),
            tunnel_user: "tunnel".into(),
            tunnel_host: None,
            tunnel_key: "~/.config/cliproxyapi/tunnel".into(),
            local_port: 8317,
            remote_port: 8317,
            quota_poll_seconds: 60,
            allow_manage: true,
            claude_settings: "~/.claude/settings.json".into(),
            codex_config: "~/.codex/config.toml".into(),
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        if let Ok(p) = env::var("HOMELAB_CONFIG")
            && !p.trim().is_empty() {
                return expand_tilde(&p);
            }
        expand_tilde("~/.config/homelab/config.toml")
    }

    pub fn load(path: Option<&Path>) -> Result<Self> {
        let cfg_path = path
            .map(PathBuf::from)
            .unwrap_or_else(Self::default_path);
        let mut cfg = if cfg_path.exists() {
            let raw = fs::read_to_string(&cfg_path)
                .with_context(|| format!("failed to read config {}", cfg_path.display()))?;
            toml::from_str::<Config>(&raw)
                .with_context(|| format!("failed to parse TOML config {}", cfg_path.display()))?
        } else {
            Config::default()
        };

        // Environment overrides for overview server
        if let Ok(v) = env::var("OVERVIEW_BIND")
            && !v.trim().is_empty() {
                cfg.overview.bind = v;
            }
        if let Ok(v) = env::var("OVERVIEW_PORT")
            && let Ok(p) = v.parse() {
                cfg.overview.port = p;
            }
        if let Ok(v) = env::var("OVERVIEW_POLL_SECONDS")
            && let Ok(s) = v.parse() {
                cfg.overview.poll_seconds = s;
            }
        Ok(cfg)
    }

    pub fn node_path(&self) -> String {
        format!("/nodes/{}", self.proxmox.node)
    }

    pub fn token_env_path(&self) -> PathBuf {
        expand_tilde(&self.proxmox.token_env)
    }

    pub fn ca_cert_path(&self) -> PathBuf {
        expand_tilde(&self.proxmox.ca_cert)
    }

    pub fn authorized_keys_path(&self) -> PathBuf {
        expand_tilde(&self.workers.authorized_keys)
    }

    pub fn lock_file_path(&self) -> PathBuf {
        expand_tilde(&self.workers.lock_file)
    }

    pub fn t3_state_db_path(&self) -> PathBuf {
        expand_tilde(&self.t3.state_db)
    }

    pub fn t3_environment_id_path(&self) -> PathBuf {
        expand_tilde(&self.t3.environment_id_file)
    }

    pub fn cliproxy_management_key_path(&self) -> PathBuf {
        expand_tilde(&self.cliproxy.management_key_file)
    }

    pub fn cliproxy_client_key_path(&self) -> PathBuf {
        expand_tilde(&self.cliproxy.client_key_file)
    }

    pub fn cliproxy_tunnel_key_path(&self) -> PathBuf {
        expand_tilde(&self.cliproxy.tunnel_key)
    }

    pub fn cliproxy_claude_settings_path(&self) -> PathBuf {
        expand_tilde(&self.cliproxy.claude_settings)
    }

    pub fn cliproxy_codex_config_path(&self) -> PathBuf {
        expand_tilde(&self.cliproxy.codex_config)
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    } else if path == "~"
        && let Ok(home) = env::var("HOME") {
            return PathBuf::from(home);
        }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_partial_toml_with_defaults() {
        let raw = r#"
[proxmox]
node = "pve2"

[workers]
ssh_user = "dev"
essential_vmids = { 106 = "mgmt", 110 = "tailscale" }
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.proxmox.node, "pve2");
        assert_eq!(cfg.proxmox.vm_storage, "local-lvm");
        assert_eq!(cfg.workers.ssh_user, "dev");
        assert_eq!(cfg.workers.essential_vm_name(106), Some("mgmt"));
        assert_eq!(cfg.overview.port, 3774);
    }

    #[test]
    fn parses_example_config_file() {
        let raw = include_str!("../../../config.example.toml");
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.proxmox.node, "pve");
        assert_eq!(cfg.workers.essential_vm_name(106), Some("mgmt"));
        assert_eq!(cfg.workers.labels.get("faber").map(String::as_str), Some("craftsman"));
    }
}
