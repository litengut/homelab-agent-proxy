use crate::config::Config;
use crate::model::{ClusterGuest, value_as_u64};
use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Certificate, Client, Method, multipart};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use url::Url;

#[derive(Clone)]
pub struct ProxmoxClient {
    http: Client,
    base_url: String,
    auth_header: String,
    node_path: String,
}

impl ProxmoxClient {
    pub fn from_config(cfg: &Config) -> Result<Self> {
        let token_path = cfg.token_env_path();
        let env_map = load_token_env(&token_path)?;
        let base_url = env_map
            .get("PVE_URL")
            .cloned()
            .ok_or_else(|| anyhow!("PVE_URL missing in {}", token_path.display()))?
            .trim_end_matches('/')
            .to_string();
        let token = env_map
            .get("PVE_TOKEN")
            .cloned()
            .ok_or_else(|| anyhow!("PVE_TOKEN missing in {}", token_path.display()))?;

        let mut builder = Client::builder().timeout(Duration::from_secs(60));
        let ca_path = cfg.ca_cert_path();
        if ca_path.exists() {
            let pem = fs::read(&ca_path)
                .with_context(|| format!("failed to read CA cert {}", ca_path.display()))?;
            let cert = Certificate::from_pem(&pem)
                .with_context(|| format!("invalid PEM CA cert {}", ca_path.display()))?;
            builder = builder.add_root_certificate(cert);
        }

        let http = builder.build().context("failed to build HTTP client")?;
        Ok(Self {
            http,
            base_url,
            auth_header: format!("PVEAPIToken={token}"),
            node_path: cfg.node_path(),
        })
    }

    pub fn node_path(&self) -> &str {
        &self.node_path
    }

    pub fn derived_ui_url(&self) -> String {
        if let Ok(mut u) = Url::parse(&self.base_url) {
            u.set_path("");
            u.set_query(None);
            u.set_fragment(None);
            return u.to_string().trim_end_matches('/').to_string();
        }
        self.base_url.clone()
    }

    pub fn derived_host(&self) -> String {
        Url::parse(&self.base_url)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| self.base_url.clone())
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        let mut req = self
            .http
            .request(method.clone(), &url)
            .header("Authorization", &self.auth_header);

        if !params.is_empty() {
            if method == Method::GET || method == Method::DELETE {
                req = req.query(params);
            } else {
                req = req.form(params);
            }
        }

        let resp = req
            .send()
            .await
            .with_context(|| format!("{method} {path} request failed"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!(
                "{method} {path} failed ({}): {}",
                status.as_u16(),
                body.trim()
            );
        }
        let parsed: Value = serde_json::from_str(&body)
            .with_context(|| format!("{method} {path} returned invalid JSON"))?;
        Ok(parsed.get("data").cloned().unwrap_or(Value::Null))
    }

    pub async fn get(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        self.request(Method::GET, path, params).await
    }

    pub async fn post(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        self.request(Method::POST, path, params).await
    }

    pub async fn put(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        self.request(Method::PUT, path, params).await
    }

    pub async fn delete(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        self.request(Method::DELETE, path, params).await
    }

    pub async fn upload_file(
        &self,
        path: &str,
        content_type: &str,
        file_path: &Path,
        filename: &str,
    ) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        let file = tokio::fs::File::open(file_path)
            .await
            .with_context(|| format!("failed to open {} for upload", file_path.display()))?;
        let part = multipart::Part::stream(reqwest::Body::from(file))
            .file_name(filename.to_string());
        let form = multipart::Form::new()
            .text("content", content_type.to_string())
            .part("filename", part);

        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(900))
            .header("Authorization", &self.auth_header)
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("POST {path} upload failed"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!(
                "POST {path} upload failed ({}): {}",
                status.as_u16(),
                body.trim()
            );
        }
        let parsed: Value = serde_json::from_str(&body)
            .with_context(|| format!("POST {path} upload returned invalid JSON"))?;
        Ok(parsed.get("data").cloned().unwrap_or(Value::Null))
    }

    pub async fn wait_task(&self, upid_val: &Value, limit_secs: u64) -> Result<()> {
        let Some(upid) = upid_val.as_str() else {
            return Ok(());
        };
        if !upid.starts_with("UPID") {
            return Ok(());
        }
        let encoded = urlencoding::encode(upid);
        let path = format!("{}/tasks/{encoded}/status", self.node_path);
        let deadline = Instant::now() + Duration::from_secs(limit_secs);
        while Instant::now() < deadline {
            let s = self.get(&path, &[]).await?;
            if s.get("status").and_then(Value::as_str) == Some("stopped") {
                let exit = s.get("exitstatus").and_then(Value::as_str).unwrap_or("");
                if exit != "OK" && !exit.starts_with("WARNINGS") {
                    bail!("Proxmox task failed: {exit}");
                }
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        bail!("Proxmox task did not finish in time");
    }

    pub async fn guests(&self) -> Result<Vec<ClusterGuest>> {
        let data = self
            .get("/cluster/resources", &[("type", "vm".to_string())])
            .await?;
        let guests: Vec<ClusterGuest> =
            serde_json::from_value(data).context("failed to decode /cluster/resources")?;
        Ok(guests)
    }

    pub async fn is_running(&self, vmid: u32) -> Result<bool> {
        let s = self
            .get(&format!("{}/qemu/{vmid}/status/current", self.node_path), &[])
            .await?;
        Ok(s.get("status").and_then(Value::as_str) == Some("running"))
    }

    pub async fn guest_ip(&self, guest_type: &str, vmid: u32, status: &str) -> Option<String> {
        if status != "running" {
            return None;
        }
        if guest_type == "lxc" {
            let ifaces = self
                .get(&format!("{}/lxc/{vmid}/interfaces", self.node_path), &[])
                .await
                .ok()?;
            for iface in ifaces.as_array()? {
                if iface.get("name").and_then(Value::as_str) != Some("lo")
                    && let Some(inet) = iface.get("inet").and_then(Value::as_str)
                        && let Some(ip) = inet.split('/').next()
                            && !ip.is_empty() {
                                return Some(ip.to_string());
                            }
            }
        } else {
            let res = self
                .get(
                    &format!(
                        "{}/qemu/{vmid}/agent/network-get-interfaces",
                        self.node_path
                    ),
                    &[],
                )
                .await
                .ok()?;
            for iface in res.get("result").and_then(Value::as_array)? {
                if iface.get("name").and_then(Value::as_str) == Some("lo") {
                    continue;
                }
                if let Some(addrs) = iface.get("ip-addresses").and_then(Value::as_array) {
                    for addr in addrs {
                        if addr.get("ip-address-type").and_then(Value::as_str) == Some("ipv4")
                            && let Some(ip) = addr.get("ip-address").and_then(Value::as_str)
                                && !ip.is_empty()
                                    && !ip.starts_with("127.")
                                    && !ip.starts_with("172.17.")
                                {
                                    return Some(ip.to_string());
                                }
                    }
                }
            }
        }
        None
    }

    pub async fn check_ram(&self, need_mb: u64, min_free_ram_mb: u64) -> Result<()> {
        let node = self.get(&format!("{}/status", self.node_path), &[]).await?;
        let total = value_as_u64(node.pointer("/memory/total")).unwrap_or(0);
        let used = value_as_u64(node.pointer("/memory/used")).unwrap_or(0);

        let mut promised: u64 = 0;
        for g in self.guests().await? {
            if !g.is_template() {
                let s = self
                    .get(
                        &format!("{}/{}/{}/status/current", self.node_path, g.guest_type, g.vmid),
                        &[],
                    )
                    .await?;
                if s.get("status").and_then(Value::as_str) == Some("running") {
                    promised += value_as_u64(s.get("maxmem")).unwrap_or(0);
                }
            }
        }

        let effective = used.max(promised);
        let avail_mb = total.saturating_sub(effective) / (1024 * 1024);
        let left = avail_mb as i64 - need_mb as i64;
        if left < min_free_ram_mb as i64 {
            bail!(
                "not enough free RAM: this would leave {left} MB for the host (minimum {min_free_ram_mb}). \
                 Release a spare you no longer need or ask the user what can be stopped"
            );
        }
        Ok(())
    }
}

pub fn load_token_env(path: &Path) -> Result<BTreeMap<String, String>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read Proxmox token env {}", path.display()))?;
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().strip_prefix("export ").unwrap_or(k.trim()).trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    Ok(map)
}
