use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;

const PROBE_SCRIPT: &str = "echo '===WHO==='; who 2>/dev/null || true; \
echo '===TMUX==='; tmux ls -F '#{session_name} (#{session_windows}w)' 2>/dev/null || true; \
echo '===WORK==='; ls -1t ~/work 2>/dev/null | head -n 8 || true; \
echo '===PS==='; ps -eo comm,pcpu,pmem --sort=-pcpu 2>/dev/null | tail -n +2 | head -n 12 || true";

const NOISE_PROCS: &[&str] = &[
    "ps", "bash", "sh", "sshd", "sshd-session", "systemd", "kworker", "ksoftirqd",
    "rcu_preempt", "migration", "watchdog", "irqbalance", "dbus-daemon",
    "systemd-journal", "systemd-udevd", "systemd-logind", "systemd-network",
    "systemd-resolve", "systemd-timesyn", "qemu-ga", "cron", "rsyslogd",
    "agetty", "containerd", "dockerd",
];

#[derive(Debug, Clone, Serialize, Default)]
pub struct SessionInfo {
    pub user: String,
    pub remote_ip: String,
    pub host: String,
    pub from: String,
    pub since: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcessInfo {
    pub name: String,
    pub cpu: f64,
    pub mem: f64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct VmActivity {
    pub reachable: bool,
    pub sessions: Vec<SessionInfo>,
    pub tmux: Vec<String>,
    pub work_items: Vec<String>,
    pub processes: Vec<ProcessInfo>,
}

struct CacheEntry {
    ts: Instant,
    data: VmActivity,
}

pub struct SshProber {
    ssh_user: String,
    known_hosts: BTreeMap<String, String>,
    cache_ttl: Duration,
    cache: Mutex<HashMap<String, CacheEntry>>,
}

impl SshProber {
    pub fn new(
        ssh_user: String,
        known_hosts: BTreeMap<String, String>,
        cache_seconds: u64,
    ) -> Self {
        Self {
            ssh_user,
            known_hosts,
            cache_ttl: Duration::from_secs(cache_seconds),
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub async fn probe(&self, ip: &str) -> VmActivity {
        {
            let guard = self.cache.lock().await;
            if let Some(entry) = guard.get(ip)
                && entry.ts.elapsed() < self.cache_ttl {
                    return entry.data.clone();
                }
        }

        let mut activity = VmActivity::default();
        let target = format!("{}@{ip}", self.ssh_user);
        let fut = Command::new("ssh")
            .args([
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=2",
                "-o",
                "StrictHostKeyChecking=accept-new",
                &target,
                PROBE_SCRIPT,
            ])
            .output();

        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(4), fut).await
            && out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                activity = parse_probe_output(&stdout, &self.known_hosts);
            }

        let mut guard = self.cache.lock().await;
        guard.insert(
            ip.to_string(),
            CacheEntry {
                ts: Instant::now(),
                data: activity.clone(),
            },
        );
        activity
    }
}

fn parse_probe_output(stdout: &str, known_hosts: &BTreeMap<String, String>) -> VmActivity {
    static RE_HEADER: OnceLock<Regex> = OnceLock::new();
    static RE_REMOTE: OnceLock<Regex> = OnceLock::new();
    let re_header = RE_HEADER.get_or_init(|| Regex::new(r"^===(WHO|TMUX|WORK|PS)===$").unwrap());
    let re_remote = RE_REMOTE.get_or_init(|| Regex::new(r"\(([^)]+)\)").unwrap());

    let mut sections: HashMap<&'static str, Vec<&str>> = HashMap::from([
        ("WHO", Vec::new()),
        ("TMUX", Vec::new()),
        ("WORK", Vec::new()),
        ("PS", Vec::new()),
    ]);

    let mut cur: Option<&'static str> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(caps) = re_header.captures(trimmed) {
            cur = match &caps[1] {
                "WHO" => Some("WHO"),
                "TMUX" => Some("TMUX"),
                "WORK" => Some("WORK"),
                "PS" => Some("PS"),
                _ => None,
            };
        } else if let Some(sec) = cur
            && !trimmed.is_empty() {
                sections.get_mut(sec).unwrap().push(trimmed);
            }
    }

    let mut data = VmActivity {
        reachable: true,
        ..Default::default()
    };

    let mut seen = HashSet::new();
    for line in &sections["WHO"] {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4 {
            let user = parts[0].to_string();
            let remote = re_remote
                .captures(line)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let host_name = known_hosts
                .get(&remote)
                .cloned()
                .unwrap_or_else(|| if remote.is_empty() { "local".into() } else { remote.clone() });
            let label = match known_hosts.get(&remote) {
                Some(h) => format!("{h} ({remote})"),
                None if !remote.is_empty() => remote.clone(),
                None => "local".into(),
            };
            if seen.insert((user.clone(), label.clone())) {
                data.sessions.push(SessionInfo {
                    user,
                    remote_ip: remote,
                    host: host_name,
                    from: label,
                    since: format!("{} {}", parts[2], parts[3]),
                });
            }
        }
    }

    data.tmux = sections["TMUX"].iter().take(6).map(|s| (*s).to_string()).collect();
    data.work_items = sections["WORK"].iter().take(8).map(|s| (*s).to_string()).collect();

    for line in &sections["PS"] {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 {
            let comm = parts[0];
            let Ok(pcpu) = parts[1].parse::<f64>() else { continue };
            let Ok(pmem) = parts[2].parse::<f64>() else { continue };
            if NOISE_PROCS.contains(&comm)
                || comm.starts_with("kworker")
                || comm.starts_with("irq/")
            {
                continue;
            }
            if pcpu >= 0.5 || pmem >= 1.0 {
                data.processes.push(ProcessInfo {
                    name: comm.to_string(),
                    cpu: pcpu,
                    mem: pmem,
                });
            }
            if data.processes.len() >= 5 {
                break;
            }
        }
    }

    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_probe_sections_cleanly() {
        let out = "===WHO===\n\
                   agent    pts/0        2026-12-23 18:00 (192.168.1.10)\n\
                   ===TMUX===\n\
                   build (2w)\n\
                   ===WORK===\n\
                   my-app\n\
                   ===PS===\n\
                   cargo 85.2 4.1\n\
                   sshd 0.1 0.1\n";
        let hosts = BTreeMap::from([("192.168.1.10".into(), "mgmt".into())]);
        let act = parse_probe_output(out, &hosts);
        assert!(act.reachable);
        assert_eq!(act.sessions.len(), 1);
        assert_eq!(act.sessions[0].host, "mgmt");
        assert_eq!(act.tmux, vec!["build (2w)"]);
        assert_eq!(act.work_items, vec!["my-app"]);
        assert_eq!(act.processes.len(), 1);
        assert_eq!(act.processes[0].name, "cargo");
    }
}
