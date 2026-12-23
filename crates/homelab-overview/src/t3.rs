use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct T3ThreadInfo {
    pub id: String,
    pub title: String,
    pub provider: Option<String>,
    pub environment_id: Option<String>,
    pub is_running: bool,
    pub updated_at: Option<String>,
}

pub struct T3Resolver {
    state_db: PathBuf,
    env_id_file: PathBuf,
    /// Sticky in-memory cache of worker IP -> thread_id observed via `/proc` SSH execs.
    ip_to_thread: Mutex<HashMap<String, String>>,
}

impl T3Resolver {
    pub fn new(state_db: PathBuf, env_id_file: PathBuf) -> Self {
        Self {
            state_db,
            env_id_file,
            ip_to_thread: Mutex::new(HashMap::new()),
        }
    }

    pub fn environment_id(&self) -> Option<String> {
        fs::read_to_string(&self.env_id_file)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Scan `/proc` for active SSH/homelab-vm processes carrying `T3CODE_THREAD_ID`,
    /// associating them with the target worker IP. Clears stale entries for inactive IPs.
    pub fn refresh_proc_matches(&self, active_ips: &[String]) {
        let mut observed: HashMap<String, String> = HashMap::new();
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(s) = name.to_str() else { continue };
                if !s.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let p = entry.path();
                let Ok(cmdline) = fs::read(p.join("cmdline")) else { continue };
                if cmdline.is_empty() {
                    continue;
                }
                let cmd_str = String::from_utf8_lossy(&cmdline).replace('\0', " ");
                let matched_ip = active_ips
                    .iter()
                    .find(|ip| cmd_str.contains(ip.as_str()));
                let Some(ip) = matched_ip else { continue };

                if let Ok(environ) = fs::read(p.join("environ")) {
                    for kv in environ.split(|&b| b == 0) {
                        if let Some(rest) = kv.strip_prefix(b"T3CODE_THREAD_ID=") {
                            let tid = String::from_utf8_lossy(rest).trim().to_string();
                            if !tid.is_empty() {
                                observed.insert(ip.clone(), tid);
                            }
                            break;
                        }
                    }
                }
            }
        }

        if let Ok(mut guard) = self.ip_to_thread.lock() {
            // Keep only still-active IPs, then overlay newly observed ones.
            guard.retain(|ip, _| active_ips.contains(ip));
            for (ip, tid) in observed {
                guard.insert(ip, tid);
            }
        }
    }

    /// Resolve the T3 Code thread currently using an active/claimed VM:
    /// 1. Explicit `[thread <id>]` from the Proxmox VM description.
    /// 2. Live/recent `/proc` match on `mgmt` for the VM's IP.
    /// 3. Fallback: most recent non-deleted T3 thread whose tool items referenced `homelab-vm` + VM name or IP.
    pub fn resolve_for_vm(
        &self,
        explicit_thread_id: Option<&str>,
        vm_name: &str,
        vm_ip: Option<&str>,
    ) -> Option<T3ThreadInfo> {
        let env_id = self.environment_id();

        let thread_id = explicit_thread_id
            .map(String::from)
            .or_else(|| {
                vm_ip.and_then(|ip| {
                    self.ip_to_thread
                        .lock()
                        .ok()
                        .and_then(|g| g.get(ip).cloned())
                })
            });

        if let Some(tid) = thread_id {
            if let Some(info) = self.lookup_thread(&tid, env_id.clone()) {
                return Some(info);
            }
            return Some(T3ThreadInfo {
                id: tid.clone(),
                title: tid,
                provider: None,
                environment_id: env_id,
                is_running: false,
                updated_at: None,
            });
        }

        self.find_recent_thread_for_vm(vm_name, vm_ip, env_id)
    }

    fn open_db(&self) -> Option<Connection> {
        if !self.state_db.exists() {
            return None;
        }
        Connection::open_with_flags(
            &self.state_db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()
    }

    fn lookup_thread(&self, thread_id: &str, env_id: Option<String>) -> Option<T3ThreadInfo> {
        let conn = self.open_db()?;
        let mut stmt = conn
            .prepare(
                "SELECT t.thread_id, t.title, t.provider_instance_id, t.updated_at, \
                        EXISTS(SELECT 1 FROM orchestration_v2_projection_runs r \
                               WHERE r.thread_id = t.thread_id \
                                 AND r.status IN ('running', 'starting', 'queued', 'preparing')) \
                 FROM orchestration_v2_projection_threads t \
                 WHERE t.thread_id = ?1 LIMIT 1",
            )
            .ok()?;
        stmt.query_row([thread_id], |row| {
            let running: i64 = row.get(4).unwrap_or(0);
            Ok(T3ThreadInfo {
                id: row.get(0)?,
                title: row.get(1)?,
                provider: row.get(2)?,
                environment_id: env_id.clone(),
                is_running: running != 0,
                updated_at: row.get(3).ok(),
            })
        })
        .ok()
    }

    fn find_recent_thread_for_vm(
        &self,
        vm_name: &str,
        _vm_ip: Option<&str>,
        env_id: Option<String>,
    ) -> Option<T3ThreadInfo> {
        let conn = self.open_db()?;
        let exec_pat = format!("%homelab-vm exec%{vm_name}%");
        let claim_pat = format!("%Claimed {vm_name} (VM%");

        let mut stmt = conn
            .prepare(
                "SELECT t.thread_id, t.title, t.provider_instance_id, t.updated_at, \
                        EXISTS(SELECT 1 FROM orchestration_v2_projection_runs r \
                               WHERE r.thread_id = t.thread_id \
                                 AND r.status IN ('running', 'starting', 'queued', 'preparing')) \
                 FROM orchestration_v2_projection_turn_items i \
                 JOIN orchestration_v2_projection_threads t ON t.thread_id = i.thread_id \
                 WHERE t.deleted_at IS NULL \
                   AND (i.payload_json LIKE ?1 OR i.payload_json LIKE ?2) \
                 ORDER BY i.updated_at DESC \
                 LIMIT 1",
            )
            .ok()?;

        stmt.query_row([&exec_pat, &claim_pat], |row| {
            let running: i64 = row.get(4).unwrap_or(0);
            Ok(T3ThreadInfo {
                id: row.get(0)?,
                title: row.get(1)?,
                provider: row.get(2)?,
                environment_id: env_id.clone(),
                is_running: running != 0,
                updated_at: row.get(3).ok(),
            })
        })
        .ok()
    }
}
