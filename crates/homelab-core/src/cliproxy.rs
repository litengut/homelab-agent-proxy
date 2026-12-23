use crate::config::{Config, expand_tilde};
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use futures::future::join_all;
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

const ANTIGRAVITY_QUOTA_URLS: &[&str] = &[
    "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:retrieveUserQuotaSummary",
    "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary",
];
const ANTIGRAVITY_UA: &str = "antigravity/hub/2.23.0 darwin/arm64";
const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const CLAUDE_UA: &str = "claude-cli/2.1.280 (external, cli)";
const CODEX_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const CODEX_UA: &str =
    "codex-tui/0.149.1 (Mac OS 26.5.2; arm64) iTerm.app/3.6.11 (codex-tui; 0.149.1)";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TunnelStatus {
    pub service: String,
    pub loaded: bool,
    pub active_state: String,
    pub sub_state: String,
    pub active: bool,
    pub pid: Option<u32>,
    pub since: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub group: Option<String>,
    pub used_pct: f64,
    pub remaining_pct: f64,
    pub reset_at: Option<String>,
    pub reset_at_unix: Option<i64>,
    pub window_minutes: Option<u64>,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CooldownInfo {
    pub scope: String,
    pub model_key: Option<String>,
    pub reason: String,
    pub retry_at: Option<String>,
    pub remaining_seconds: Option<u64>,
    pub http_status: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentBucket {
    pub time: String,
    pub success: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreditsInfo {
    pub has_credits: bool,
    pub unlimited: bool,
    pub balance: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtraUsageInfo {
    pub is_enabled: bool,
    pub monthly_limit: Option<f64>,
    pub used_credits: Option<f64>,
    pub utilization: Option<f64>,
    pub currency: Option<String>,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialView {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub account: String,
    pub email: Option<String>,
    pub label: Option<String>,
    pub account_type: String,
    pub status: String,
    pub status_message: Option<String>,
    pub disabled: bool,
    pub unavailable: bool,
    pub success: u64,
    pub failed: u64,
    pub last_refresh: Option<String>,
    pub next_retry_after: Option<String>,
    pub plan_type: Option<String>,
    pub quota_source: String,
    pub quota_observed_at: Option<String>,
    pub quota_error: Option<String>,
    pub windows: Vec<QuotaWindow>,
    pub cooldowns: Vec<CooldownInfo>,
    pub recent_requests: Vec<RecentBucket>,
    pub credits: Option<CreditsInfo>,
    pub extra_usage: Option<ExtraUsageInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CliProxySnapshot {
    pub enabled: bool,
    pub reachable: bool,
    pub url: String,
    pub ct_vmid: Option<u32>,
    pub allow_manage: bool,
    pub version: Option<String>,
    pub latest_version: Option<String>,
    pub build_date: Option<String>,
    pub models_count: Option<usize>,
    pub tunnel: TunnelStatus,
    pub credentials: Vec<CredentialView>,
    pub updated_at: f64,
    pub quota_updated_at: Option<f64>,
    pub error: Option<String>,
}

/// Internal representation that keeps `auth_index` server-side only (never serialized out).
#[derive(Debug, Clone)]
pub struct RawCredential {
    pub view: CredentialView,
    pub auth_index: Option<String>,
    pub project_id: Option<String>,
    pub chatgpt_account_id: Option<String>,
    pub passive_signals: HashMap<String, String>,
    pub passive_observed_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LiveQuotaResult {
    pub windows: Vec<QuotaWindow>,
    pub plan_type: Option<String>,
    pub credits: Option<CreditsInfo>,
    pub extra_usage: Option<ExtraUsageInfo>,
    pub observed_at: String,
    pub source: String,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct CliProxyClient {
    http: Client,
    base_url: String,
    management_key_path: std::path::PathBuf,
    client_key_path: std::path::PathBuf,
}

impl CliProxyClient {
    pub fn from_config(cfg: &Config) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .context("failed to build CLIProxyAPI HTTP client")?;
        Ok(Self {
            http,
            base_url: cfg.cliproxy.url.trim_end_matches('/').to_string(),
            management_key_path: cfg.cliproxy_management_key_path(),
            client_key_path: cfg.cliproxy_client_key_path(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn read_key(path: &Path, label: &str) -> Result<String> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read CLIProxyAPI {label} at {}", path.display()))?;
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            bail!("CLIProxyAPI {label} at {} is empty", path.display());
        }
        Ok(trimmed)
    }

    fn management_key(&self) -> Result<String> {
        Self::read_key(&self.management_key_path, "management key")
    }

    fn client_key(&self) -> Result<String> {
        Self::read_key(&self.client_key_path, "client key")
    }

    async fn mgmt_request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(Value, HashMap<String, String>)> {
        let key = self.management_key()?;
        let url = format!("{}{}", self.base_url, path);
        let mut req = self
            .http
            .request(method.clone(), &url)
            .header("Authorization", format!("Bearer {key}"));
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("{method} {path} to CLIProxyAPI failed"))?;
        let status = resp.status();
        let mut headers = HashMap::new();
        for (k, v) in resp.headers() {
            if let Ok(s) = v.to_str() {
                headers.insert(k.as_str().to_ascii_lowercase(), s.to_string());
            }
        }
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!(
                "CLIProxyAPI {method} {path} failed ({}): {}",
                status.as_u16(),
                truncate_str(text.trim(), 240)
            );
        }
        let parsed = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)
                .with_context(|| format!("CLIProxyAPI {method} {path} returned invalid JSON"))?
        };
        Ok((parsed, headers))
    }

    pub async fn server_info(&self) -> Result<(Option<String>, Option<String>, Option<String>)> {
        let (_cfg, headers) = self
            .mgmt_request(Method::GET, "/v8/management/config", None)
            .await?;
        let version = headers
            .get("x-cpa-version")
            .or_else(|| headers.get("x-server-version"))
            .cloned();
        let build_date = headers
            .get("x-cpa-build-date")
            .or_else(|| headers.get("x-server-build-date"))
            .cloned();
        let latest = self
            .mgmt_request(Method::GET, "/v8/management/server/latest-version", None)
            .await
            .ok()
            .and_then(|(v, _)| {
                v.get("latest-version")
                    .or_else(|| v.get("latest_version"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim_start_matches('v').to_string())
            });
        Ok((version, latest, build_date))
    }

    pub async fn models_count(&self) -> Option<usize> {
        let key = self.client_key().ok()?;
        let url = format!("{}/v1/models", self.base_url);
        let resp = self
            .http
            .get(&url)
            .header("Authorization", format!("Bearer {key}"))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let v: Value = resp.json().await.ok()?;
        v.get("data").and_then(Value::as_array).map(Vec::len)
    }

    pub async fn list_raw_credentials(&self) -> Result<Vec<RawCredential>> {
        let res = self
            .mgmt_request(Method::GET, "/v8/management/credentials", None)
            .await;
        let (data, _) = match res {
            Ok(ok) => ok,
            Err(_) => {
                self.mgmt_request(Method::GET, "/v0/management/auth-files", None)
                    .await?
            }
        };
        let files = data
            .get("files")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(files.into_iter().map(parse_raw_credential).collect())
    }

    async fn find_credential(&self, name: &str) -> Result<RawCredential> {
        let creds = self.list_raw_credentials().await?;
        creds
            .into_iter()
            .find(|c| c.view.name == name || c.view.id == name)
            .ok_or_else(|| anyhow!("credential '{name}' not found"))
    }

    pub async fn set_credential_disabled(&self, name: &str, disabled: bool) -> Result<()> {
        let cred = self.find_credential(name).await?;
        let mut body = json!({
            "name": cred.view.name,
            "disabled": disabled,
        });
        if let Some(idx) = cred.auth_index {
            body["auth_index"] = json!(idx);
        }
        self.mgmt_request(Method::PATCH, "/v8/management/credentials/status", Some(&body))
            .await?;
        Ok(())
    }

    pub async fn refresh_credential(&self, name: Option<&str>) -> Result<Value> {
        let body = if let Some(n) = name {
            let cred = self.find_credential(n).await?;
            let mut b = json!({ "name": cred.view.name });
            if let Some(idx) = cred.auth_index {
                b["auth_index"] = json!(idx);
            }
            b
        } else {
            json!({ "all": true })
        };
        let (v, _) = self
            .mgmt_request(Method::POST, "/v8/management/credentials/refresh", Some(&body))
            .await?;
        Ok(v)
    }

    pub async fn reset_cooldown(&self, name: &str) -> Result<()> {
        let cred = self.find_credential(name).await?;
        let idx = cred
            .auth_index
            .ok_or_else(|| anyhow!("credential '{name}' has no auth_index"))?;
        let body = json!({ "auth_index": idx });
        self.mgmt_request(Method::POST, "/v8/management/routing/cooldown/reset", Some(&body))
            .await?;
        Ok(())
    }

    async fn proxy_api_call(&self, payload: &Value) -> Result<(u16, Value)> {
        let (v, _) = self
            .mgmt_request(Method::POST, "/v8/management/requests/api-call", Some(payload))
            .await?;
        let status_code = v
            .get("status_code")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u16;
        let body_val = match v.get("body") {
            Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone())),
            Some(other) => other.clone(),
            None => Value::Null,
        };
        Ok((status_code, body_val))
    }

    pub async fn fetch_live_quota(&self, cred: &RawCredential) -> LiveQuotaResult {
        let now_iso = Utc::now().to_rfc3339();
        let Some(auth_index) = cred.auth_index.as_deref() else {
            return fallback_from_passive(cred, Some("missing auth_index".into()));
        };

        let provider = cred.view.provider.to_ascii_lowercase();
        let res = match provider.as_str() {
            "antigravity" => self.fetch_antigravity_quota(auth_index, cred.project_id.as_deref()).await,
            "claude" | "anthropic" => self.fetch_claude_quota(auth_index).await,
            "codex" | "openai" => {
                self.fetch_codex_quota(auth_index, cred.chatgpt_account_id.as_deref())
                    .await
            }
            _ => Err(anyhow!("live quota fetch not supported for provider '{provider}'")),
        };

        match res {
            Ok(mut q) => {
                q.observed_at = now_iso;
                q
            }
            Err(err) => {
                let mut fb = fallback_from_passive(cred, Some(err.to_string()));
                if fb.windows.is_empty() {
                    fb.error = Some(err.to_string());
                }
                fb
            }
        }
    }

    async fn fetch_antigravity_quota(
        &self,
        auth_index: &str,
        project_id: Option<&str>,
    ) -> Result<LiveQuotaResult> {
        let data_str = match project_id.filter(|s| !s.is_empty()) {
            Some(p) => json!({ "project": p }).to_string(),
            None => "{}".to_string(),
        };
        let mut last_err = anyhow!("no Antigravity quota endpoint succeeded");
        for url in ANTIGRAVITY_QUOTA_URLS {
            let payload = json!({
                "authIndex": auth_index,
                "method": "POST",
                "url": url,
                "header": {
                    "Authorization": "Bearer $TOKEN$",
                    "Content-Type": "application/json",
                    "User-Agent": ANTIGRAVITY_UA,
                },
                "data": data_str,
            });
            match self.proxy_api_call(&payload).await {
                Ok((code, body)) if (200..300).contains(&code) => {
                    let windows = parse_antigravity_quota(&body);
                    if !windows.is_empty() {
                        return Ok(LiveQuotaResult {
                            windows,
                            plan_type: None,
                            credits: None,
                            extra_usage: None,
                            observed_at: String::new(),
                            source: "live".into(),
                            error: None,
                        });
                    }
                    last_err = anyhow!("empty Antigravity quota groups");
                }
                Ok((code, _)) => {
                    last_err = anyhow!("Antigravity quota HTTP {code}");
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    async fn fetch_claude_quota(&self, auth_index: &str) -> Result<LiveQuotaResult> {
        let payload = json!({
            "authIndex": auth_index,
            "method": "GET",
            "url": CLAUDE_USAGE_URL,
            "header": {
                "Authorization": "Bearer $TOKEN$",
                "Content-Type": "application/json",
                "Accept": "application/json",
                "anthropic-beta": "oauth-2025-04-20",
                "User-Agent": CLAUDE_UA,
            },
        });
        let (code, body) = self.proxy_api_call(&payload).await?;
        if !(200..300).contains(&code) {
            bail!("Claude quota HTTP {code}");
        }
        let (windows, extra_usage) = parse_claude_live_quota(&body);
        if windows.is_empty() {
            bail!("empty Claude quota response");
        }
        Ok(LiveQuotaResult {
            windows,
            plan_type: None,
            credits: None,
            extra_usage,
            observed_at: String::new(),
            source: "live".into(),
            error: None,
        })
    }

    async fn fetch_codex_quota(
        &self,
        auth_index: &str,
        account_id: Option<&str>,
    ) -> Result<LiveQuotaResult> {
        let mut header = json!({
            "Authorization": "Bearer $TOKEN$",
            "Content-Type": "application/json",
            "User-Agent": CODEX_UA,
        });
        if let Some(aid) = account_id.filter(|s| !s.is_empty()) {
            header["Chatgpt-Account-Id"] = json!(aid);
        }
        let payload = json!({
            "authIndex": auth_index,
            "method": "GET",
            "url": CODEX_USAGE_URL,
            "header": header,
        });
        let (code, body) = self.proxy_api_call(&payload).await?;
        if !(200..300).contains(&code) {
            bail!("Codex quota HTTP {code}");
        }
        let (windows, plan_type, credits) = parse_codex_live_quota(&body);
        if windows.is_empty() {
            bail!("empty Codex quota response");
        }
        Ok(LiveQuotaResult {
            windows,
            plan_type,
            credits,
            extra_usage: None,
            observed_at: String::new(),
            source: "live".into(),
            error: None,
        })
    }

    /// Collect a complete snapshot, optionally fetching live upstream quotas for every credential.
    pub async fn collect_snapshot(
        &self,
        cfg: &Config,
        fetch_live: bool,
        cached_quotas: &HashMap<String, LiveQuotaResult>,
    ) -> (CliProxySnapshot, HashMap<String, LiveQuotaResult>) {
        let now = unix_now();
        let tunnel = tunnel_status(&cfg.cliproxy.tunnel_service).await;
        let mut snap = CliProxySnapshot {
            enabled: cfg.cliproxy.enabled,
            reachable: false,
            url: self.base_url.clone(),
            ct_vmid: cfg.cliproxy.ct_vmid,
            allow_manage: cfg.cliproxy.allow_manage,
            tunnel,
            updated_at: now,
            ..Default::default()
        };

        if !cfg.cliproxy.enabled {
            return (snap, cached_quotas.clone());
        }

        let (info_res, creds_res, models_cnt) = tokio::join!(
            self.server_info(),
            self.list_raw_credentials(),
            self.models_count(),
        );

        match info_res {
            Ok((ver, latest, build_date)) => {
                snap.reachable = true;
                snap.version = ver;
                snap.latest_version = latest;
                snap.build_date = build_date;
            }
            Err(err) => {
                snap.error = Some(err.to_string());
                return (snap, cached_quotas.clone());
            }
        }
        snap.models_count = models_cnt;

        let raw_creds = match creds_res {
            Ok(c) => c,
            Err(err) => {
                snap.error = Some(err.to_string());
                return (snap, cached_quotas.clone());
            }
        };

        let mut next_cache = cached_quotas.clone();
        if fetch_live {
            let live_results = join_all(raw_creds.iter().map(|c| async move {
                let key = c.view.name.clone();
                let res = self.fetch_live_quota(c).await;
                (key, res)
            }))
            .await;
            for (k, v) in live_results {
                next_cache.insert(k, v);
            }
            snap.quota_updated_at = Some(now);
        }

        let mut views = Vec::with_capacity(raw_creds.len());
        for raw in raw_creds {
            let mut view = raw.view.clone();
            if let Some(q) = next_cache.get(&raw.view.name) {
                apply_quota_to_view(&mut view, q);
            } else {
                let fb = fallback_from_passive(&raw, None);
                apply_quota_to_view(&mut view, &fb);
            }
            views.push(view);
        }
        views.sort_by(|a, b| a.provider.cmp(&b.provider).then(a.name.cmp(&b.name)));
        snap.credentials = views;
        (snap, next_cache)
    }
}

fn apply_quota_to_view(view: &mut CredentialView, q: &LiveQuotaResult) {
    view.windows = q.windows.clone();
    if q.plan_type.is_some() {
        view.plan_type = q.plan_type.clone();
    }
    if q.credits.is_some() {
        view.credits = q.credits.clone();
    }
    if q.extra_usage.is_some() {
        view.extra_usage = q.extra_usage.clone();
    }
    view.quota_source = q.source.clone();
    view.quota_observed_at = if q.observed_at.is_empty() {
        None
    } else {
        Some(q.observed_at.clone())
    };
    view.quota_error = q.error.clone();
}

fn parse_raw_credential(v: Value) -> RawCredential {
    let id = v
        .get("id")
        .or_else(|| v.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let provider = v
        .get("provider")
        .or_else(|| v.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let account = v
        .get("account")
        .or_else(|| v.get("email"))
        .or_else(|| v.get("label"))
        .and_then(Value::as_str)
        .unwrap_or(&name)
        .to_string();
    let email = v
        .get("email")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let label = v
        .get("label")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let account_type = v
        .get("account_type")
        .and_then(Value::as_str)
        .unwrap_or("oauth")
        .to_string();
    let status = v
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let status_message = v
        .get("status_message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(extract_clean_status_message);
    let disabled = v.get("disabled").and_then(Value::as_bool).unwrap_or(false);
    let unavailable = v
        .get("unavailable")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let success = v.get("success").and_then(Value::as_u64).unwrap_or(0);
    let failed = v.get("failed").and_then(Value::as_u64).unwrap_or(0);
    let last_refresh = v
        .get("last_refresh")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let next_retry_after = v
        .get("next_retry_after")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let cooldowns = v
        .get("cooldowns")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|c| CooldownInfo {
                    scope: c
                        .get("scope")
                        .and_then(Value::as_str)
                        .unwrap_or("account")
                        .to_string(),
                    model_key: c
                        .get("model_key")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(String::from),
                    reason: c
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("cooldown")
                        .to_string(),
                    retry_at: c
                        .get("retry_at")
                        .and_then(Value::as_str)
                        .map(String::from),
                    remaining_seconds: c.get("remaining_seconds").and_then(Value::as_u64),
                    http_status: c
                        .get("http_status")
                        .and_then(Value::as_u64)
                        .map(|n| n as u16),
                })
                .collect()
        })
        .unwrap_or_default();

    let recent_requests = v
        .get("recent_requests")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|b| RecentBucket {
                    time: b
                        .get("time")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    success: b.get("success").and_then(Value::as_u64).unwrap_or(0),
                    failed: b.get("failed").and_then(Value::as_u64).unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default();

    let mut passive_signals = HashMap::new();
    if let Some(sigs) = v.pointer("/quota/signals").and_then(Value::as_object) {
        for (k, val) in sigs {
            if let Some(s) = val.as_str() {
                passive_signals.insert(k.clone(), s.to_string());
            }
        }
    }
    let passive_observed_at = v
        .pointer("/quota/observed_at")
        .and_then(Value::as_str)
        .map(String::from);

    let auth_index = v
        .get("auth_index")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let project_id = v
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let chatgpt_account_id = v
        .pointer("/id_token/chatgpt_account_id")
        .or_else(|| v.get("account_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let plan_type = passive_signals
        .get("X-Codex-Plan-Type")
        .cloned()
        .or_else(|| {
            v.pointer("/id_token/plan_type")
                .and_then(Value::as_str)
                .map(String::from)
        });

    RawCredential {
        view: CredentialView {
            id,
            name,
            provider,
            account,
            email,
            label,
            account_type,
            status,
            status_message,
            disabled,
            unavailable,
            success,
            failed,
            last_refresh,
            next_retry_after,
            plan_type,
            quota_source: "none".into(),
            quota_observed_at: passive_observed_at.clone(),
            quota_error: None,
            windows: Vec::new(),
            cooldowns,
            recent_requests,
            credits: None,
            extra_usage: None,
        },
        auth_index,
        project_id,
        chatgpt_account_id,
        passive_signals,
        passive_observed_at,
    }
}

fn extract_clean_status_message(raw: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(raw)
        && let Some(msg) = v
            .pointer("/error/message")
            .or_else(|| v.get("message"))
            .and_then(Value::as_str)
    {
        return msg.to_string();
    }
    truncate_str(raw.trim(), 200)
}

fn classify_usage(used_pct: f64, rejected: bool) -> String {
    if rejected || used_pct >= 99.9 {
        "limit_reached".into()
    } else if used_pct >= 90.0 {
        "critical".into()
    } else if used_pct >= 75.0 {
        "warning".into()
    } else {
        "ok".into()
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn parse_rfc3339_unix(ts: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(ts).ok().map(|dt| dt.timestamp())
}

fn unix_to_rfc3339(ts: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(ts, 0).map(|dt| dt.to_rfc3339())
}

pub fn parse_antigravity_quota(body: &Value) -> Vec<QuotaWindow> {
    let Some(groups) = body.get("groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for group in groups {
        let group_name = group
            .get("displayName")
            .and_then(Value::as_str)
            .map(String::from);
        let group_desc = group
            .get("description")
            .and_then(Value::as_str)
            .map(String::from);
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
            continue;
        };
        for bucket in buckets {
            let bucket_id = bucket
                .get("bucketId")
                .and_then(Value::as_str)
                .unwrap_or("bucket")
                .to_string();
            let window_kind = bucket.get("window").and_then(Value::as_str).unwrap_or("");
            let label = match window_kind {
                "5h" => "5-Hour Limit".to_string(),
                "weekly" => "Weekly Limit".to_string(),
                _ => bucket
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or(&bucket_id)
                    .to_string(),
            };
            let window_minutes = match window_kind {
                "5h" => Some(300),
                "weekly" => Some(10080),
                _ => None,
            };
            let rem_frac = bucket
                .get("remainingFraction")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            let remaining_pct = round1(rem_frac * 100.0);
            let used_pct = round1((1.0 - rem_frac) * 100.0);
            let reset_at = bucket
                .get("resetTime")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let reset_at_unix = reset_at.as_deref().and_then(parse_rfc3339_unix);
            windows.push(QuotaWindow {
                id: bucket_id,
                label,
                group: group_name.clone(),
                used_pct,
                remaining_pct,
                reset_at,
                reset_at_unix,
                window_minutes,
                status: classify_usage(used_pct, false),
                detail: group_desc.clone(),
            });
        }
    }
    // Put 5h before weekly within each group for immediate scannability
    windows.sort_by_key(|w| {
        (
            w.group.clone().unwrap_or_default(),
            w.window_minutes.unwrap_or(u64::MAX),
        )
    });
    windows
}

pub fn parse_claude_live_quota(body: &Value) -> (Vec<QuotaWindow>, Option<ExtraUsageInfo>) {
    let specs: &[(&str, &str, Option<u64>)] = &[
        ("five_hour", "5-Hour Session", Some(300)),
        ("seven_day", "7-Day Weekly", Some(10080)),
        ("seven_day_opus", "7-Day Opus", Some(10080)),
        ("seven_day_sonnet", "7-Day Sonnet", Some(10080)),
        ("seven_day_oauth_apps", "7-Day OAuth Apps", Some(10080)),
        ("seven_day_cowork", "7-Day Cowork", Some(10080)),
    ];
    let mut windows = Vec::new();
    for (key, label, mins) in specs {
        let Some(obj) = body.get(*key).and_then(Value::as_object) else {
            continue;
        };
        let util = obj
            .get("utilization_precise")
            .or_else(|| obj.get("utilization"))
            .and_then(Value::as_f64);
        let Some(raw_used) = util else { continue };
        let used_pct = round1(raw_used.clamp(0.0, 100.0));
        let remaining_pct = round1((100.0 - used_pct).max(0.0));
        let reset_at = obj
            .get("resets_at")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let reset_at_unix = reset_at.as_deref().and_then(parse_rfc3339_unix);
        let locked = obj
            .get("locked_reason")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from);
        windows.push(QuotaWindow {
            id: (*key).to_string(),
            label: (*label).to_string(),
            group: None,
            used_pct,
            remaining_pct,
            reset_at,
            reset_at_unix,
            window_minutes: *mins,
            status: classify_usage(used_pct, locked.is_some()),
            detail: locked,
        });
    }

    let extra_usage = body.get("extra_usage").and_then(Value::as_object).map(|e| {
        ExtraUsageInfo {
            is_enabled: e.get("is_enabled").and_then(Value::as_bool).unwrap_or(false),
            monthly_limit: e.get("monthly_limit").and_then(Value::as_f64),
            used_credits: e.get("used_credits").and_then(Value::as_f64),
            utilization: e.get("utilization").and_then(Value::as_f64),
            currency: e.get("currency").and_then(Value::as_str).map(String::from),
            disabled_reason: e
                .get("disabled_reason")
                .and_then(Value::as_str)
                .map(String::from),
        }
    });

    (windows, extra_usage)
}

fn parse_codex_window(
    obj: &Value,
    id: &str,
    default_label: &str,
    group: Option<String>,
    limit_reached: bool,
) -> Option<QuotaWindow> {
    let used_pct = round1(
        obj.get("used_percent")
            .and_then(Value::as_f64)?
            .clamp(0.0, 100.0),
    );
    let remaining_pct = round1((100.0 - used_pct).max(0.0));
    let window_secs = obj.get("limit_window_seconds").and_then(Value::as_u64);
    let window_minutes = window_secs.map(|s| s / 60);
    let label = match window_minutes {
        Some(300) => "5-Hour Window".to_string(),
        Some(10080) => "7-Day Window".to_string(),
        Some(m) if m >= 1440 && m % 1440 == 0 => format!("{}-Day Window", m / 1440),
        Some(m) if m >= 60 && m % 60 == 0 => format!("{}-Hour Window", m / 60),
        _ => default_label.to_string(),
    };
    let reset_at_unix = obj.get("reset_at").and_then(Value::as_i64);
    let reset_at = reset_at_unix.and_then(unix_to_rfc3339);
    Some(QuotaWindow {
        id: id.to_string(),
        label,
        group,
        used_pct,
        remaining_pct,
        reset_at,
        reset_at_unix,
        window_minutes,
        status: classify_usage(used_pct, limit_reached && used_pct >= 99.9),
        detail: None,
    })
}

pub fn parse_codex_live_quota(body: &Value) -> (Vec<QuotaWindow>, Option<String>, Option<CreditsInfo>) {
    let plan_type = body
        .get("plan_type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let mut windows = Vec::new();
    if let Some(rl) = body.get("rate_limit") {
        let limit_reached = rl
            .get("limit_reached")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(pw) = rl.get("primary_window")
            && let Some(w) = parse_codex_window(pw, "primary", "Primary Window", None, limit_reached)
        {
            windows.push(w);
        }
        if let Some(sw) = rl.get("secondary_window")
            && let Some(w) =
                parse_codex_window(sw, "secondary", "Secondary Window", None, limit_reached)
        {
            windows.push(w);
        }
    }
    if let Some(cr) = body.get("code_review_rate_limit")
        && let Some(pw) = cr.get("primary_window")
        && let Some(w) =
            parse_codex_window(pw, "code_review", "Code Review", Some("Code Review".into()), false)
    {
        windows.push(w);
    }
    if let Some(extra) = body.get("additional_rate_limits").and_then(Value::as_array) {
        for (i, item) in extra.iter().enumerate() {
            let gname = item
                .get("limit_name")
                .and_then(Value::as_str)
                .map(String::from);
            if let Some(rl) = item.get("rate_limit") {
                let reached = rl
                    .get("limit_reached")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(pw) = rl.get("primary_window")
                    && let Some(w) = parse_codex_window(
                        pw,
                        &format!("extra_{i}_primary"),
                        "Primary",
                        gname.clone(),
                        reached,
                    )
                {
                    windows.push(w);
                }
                if let Some(sw) = rl.get("secondary_window")
                    && let Some(w) = parse_codex_window(
                        sw,
                        &format!("extra_{i}_secondary"),
                        "Secondary",
                        gname.clone(),
                        reached,
                    )
                {
                    windows.push(w);
                }
            }
        }
    }
    let credits = body.get("credits").and_then(Value::as_object).map(|c| {
        CreditsInfo {
            has_credits: c.get("has_credits").and_then(Value::as_bool).unwrap_or(false),
            unlimited: c.get("unlimited").and_then(Value::as_bool).unwrap_or(false),
            balance: c.get("balance").and_then(Value::as_str).map(String::from),
        }
    });
    (windows, plan_type, credits)
}

pub fn parse_passive_signals(signals: &HashMap<String, String>) -> (Vec<QuotaWindow>, Option<String>, Option<CreditsInfo>) {
    let mut windows = Vec::new();
    let mut plan_type = None;
    let mut credits = None;

    // Anthropic unified headers
    for (prefix, id, label, mins) in [
        ("Anthropic-Ratelimit-Unified-5h", "five_hour", "5-Hour Session", 300u64),
        ("Anthropic-Ratelimit-Unified-7d", "seven_day", "7-Day Weekly", 10080u64),
    ] {
        if let Some(util_s) = signals.get(&format!("{prefix}-Utilization"))
            && let Ok(util) = util_s.parse::<f64>()
        {
            let used_pct = round1((util * 100.0).clamp(0.0, 100.0));
            let remaining_pct = round1((100.0 - used_pct).max(0.0));
            let reset_at_unix = signals
                .get(&format!("{prefix}-Reset"))
                .and_then(|s| s.parse::<i64>().ok());
            let reset_at = reset_at_unix.and_then(unix_to_rfc3339);
            let rejected = signals
                .get(&format!("{prefix}-Status"))
                .map(|s| s.eq_ignore_ascii_case("rejected"))
                .unwrap_or(false);
            windows.push(QuotaWindow {
                id: id.into(),
                label: label.into(),
                group: None,
                used_pct,
                remaining_pct,
                reset_at,
                reset_at_unix,
                window_minutes: Some(mins),
                status: classify_usage(used_pct, rejected),
                detail: None,
            });
        }
    }

    // Codex headers
    if let Some(pt) = signals.get("X-Codex-Plan-Type") {
        plan_type = Some(pt.clone());
    }
    if signals.contains_key("X-Codex-Credits-Has-Credits")
        || signals.contains_key("X-Codex-Credits-Balance")
    {
        credits = Some(CreditsInfo {
            has_credits: signals
                .get("X-Codex-Credits-Has-Credits")
                .map(|s| s.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            unlimited: signals
                .get("X-Codex-Credits-Unlimited")
                .map(|s| s.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            balance: signals.get("X-Codex-Credits-Balance").cloned(),
        });
    }

    for (prefix, id, default_label) in [
        ("X-Codex-Primary", "primary", "5-Hour Window"),
        ("X-Codex-Secondary", "secondary", "7-Day Window"),
    ] {
        if let Some(used_s) = signals.get(&format!("{prefix}-Used-Percent"))
            && let Ok(used) = used_s.parse::<f64>()
        {
            let used_pct = round1(used.clamp(0.0, 100.0));
            let remaining_pct = round1((100.0 - used_pct).max(0.0));
            let window_minutes = signals
                .get(&format!("{prefix}-Window-Minutes"))
                .and_then(|s| s.parse::<u64>().ok());
            let label = match window_minutes {
                Some(300) => "5-Hour Window".to_string(),
                Some(10080) => "7-Day Window".to_string(),
                _ => default_label.to_string(),
            };
            let reset_at_unix = signals
                .get(&format!("{prefix}-Reset-At"))
                .and_then(|s| s.parse::<i64>().ok());
            let reset_at = reset_at_unix.and_then(unix_to_rfc3339);
            windows.push(QuotaWindow {
                id: id.into(),
                label,
                group: None,
                used_pct,
                remaining_pct,
                reset_at,
                reset_at_unix,
                window_minutes,
                status: classify_usage(used_pct, used_pct >= 99.9),
                detail: None,
            });
        }
    }

    (windows, plan_type, credits)
}

fn fallback_from_passive(cred: &RawCredential, error: Option<String>) -> LiveQuotaResult {
    let (windows, plan_type, credits) = parse_passive_signals(&cred.passive_signals);
    let source = if windows.is_empty() {
        "none".into()
    } else {
        "headers".into()
    };
    LiveQuotaResult {
        windows,
        plan_type,
        credits,
        extra_usage: None,
        observed_at: cred.passive_observed_at.clone().unwrap_or_default(),
        source,
        error,
    }
}

pub async fn tunnel_status(service: &str) -> TunnelStatus {
    let mut st = TunnelStatus {
        service: service.to_string(),
        active_state: "unknown".into(),
        sub_state: "unknown".into(),
        ..Default::default()
    };
    let out = Command::new("systemctl")
        .args([
            "--user",
            "show",
            service,
            "--property=LoadState,ActiveState,SubState,MainPID,ActiveEnterTimestamp",
        ])
        .output()
        .await;
    let Ok(out) = out else {
        return st;
    };
    if !out.status.success() {
        return st;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k {
                "LoadState" => st.loaded = v == "loaded",
                "ActiveState" => {
                    st.active_state = v.to_string();
                    st.active = v == "active";
                }
                "SubState" => st.sub_state = v.to_string(),
                "MainPID" => {
                    if let Ok(p) = v.parse::<u32>()
                        && p > 0
                    {
                        st.pid = Some(p);
                    }
                }
                "ActiveEnterTimestamp" => {
                    if !v.trim().is_empty() && v.trim() != "n/a" {
                        st.since = Some(v.trim().to_string());
                    }
                }
                _ => {}
            }
        }
    }
    st
}

pub async fn tunnel_control(service: &str, action: &str) -> Result<TunnelStatus> {
    if !matches!(action, "start" | "stop" | "restart") {
        bail!("unsupported tunnel action '{action}' (expected start, stop, or restart)");
    }
    let out = Command::new("systemctl")
        .args(["--user", action, service])
        .output()
        .await
        .with_context(|| format!("failed to run systemctl --user {action} {service}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("systemctl --user {action} {service} failed: {}", err.trim());
    }
    Ok(tunnel_status(service).await)
}

pub async fn install_tunnel_unit(cfg: &Config, host: &str) -> Result<std::path::PathBuf> {
    let unit_dir = expand_tilde("~/.config/systemd/user");
    fs::create_dir_all(&unit_dir)?;
    let unit_path = unit_dir.join(&cfg.cliproxy.tunnel_service);
    let key_path = cfg.cliproxy_tunnel_key_path();
    let content = format!(
        "[Unit]\n\
         Description=Local CLIProxyAPI tunnel to {host}\n\
         StartLimitIntervalSec=0\n\n\
         [Service]\n\
         ExecStart=/usr/bin/ssh -NT -i {} -o IdentitiesOnly=yes -o BatchMode=yes \
         -o StrictHostKeyChecking=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 \
         -o ExitOnForwardFailure=yes -L 127.0.0.1:{}:127.0.0.1:{} {}@{host}\n\
         Restart=always\n\
         RestartSec=5\n\n\
         [Install]\n\
         WantedBy=default.target\n",
        key_path.display(),
        cfg.cliproxy.local_port,
        cfg.cliproxy.remote_port,
        cfg.cliproxy.tunnel_user,
    );
    fs::write(&unit_path, content)
        .with_context(|| format!("failed to write {}", unit_path.display()))?;
    fs::set_permissions(&unit_path, fs::Permissions::from_mode(0o600))?;

    let reload = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .output()
        .await?;
    if !reload.status.success() {
        bail!(
            "systemctl --user daemon-reload failed: {}",
            String::from_utf8_lossy(&reload.stderr).trim()
        );
    }
    let enable = Command::new("systemctl")
        .args(["--user", "enable", "--now", &cfg.cliproxy.tunnel_service])
        .output()
        .await?;
    if !enable.status.success() {
        bail!(
            "systemctl --user enable --now {} failed: {}",
            cfg.cliproxy.tunnel_service,
            String::from_utf8_lossy(&enable.stderr).trim()
        );
    }
    Ok(unit_path)
}

pub fn sync_client_configs(cfg: &Config) -> Result<Vec<std::path::PathBuf>> {
    let key = CliProxyClient::read_key(&cfg.cliproxy_client_key_path(), "client key")?;
    let base = cfg.cliproxy.url.trim_end_matches('/');
    let mut written = Vec::new();

    // 1. Claude Code settings.json (preserve unrelated keys if file exists)
    let claude_path = cfg.cliproxy_claude_settings_path();
    let mut claude_val: Value = if claude_path.exists() {
        fs::read_to_string(&claude_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| json!({}))
    } else {
        json!({})
    };
    if !claude_val.is_object() {
        claude_val = json!({});
    }
    let env_obj = claude_val
        .as_object_mut()
        .unwrap()
        .entry("env")
        .or_insert_with(|| json!({}));
    if let Some(m) = env_obj.as_object_mut() {
        m.insert("ANTHROPIC_BASE_URL".into(), json!(base));
        m.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(key));
    }
    let claude_json = serde_json::to_string_pretty(&claude_val)? + "\n";
    write_secret_file(&claude_path, &claude_json)?;
    written.push(claude_path);

    let canonical_dir = cfg
        .cliproxy_client_key_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| expand_tilde("~/.config/cliproxyapi"));
    let canonical_claude = canonical_dir.join("settings.json");
    write_secret_file(&canonical_claude, &claude_json)?;
    written.push(canonical_claude);

    // 2. Codex config.toml (preserve existing model if present)
    let codex_path = cfg.cliproxy_codex_config_path();
    let existing_model = fs::read_to_string(&codex_path)
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .and_then(|t| t.get("model").and_then(|v| v.as_str()).map(String::from))
        .unwrap_or_else(|| "gpt-6.3-astra".to_string());
    let codex_toml = format!(
        "model_provider = \"cliproxyapi\"\n\
         model = {model:?}\n\n\
         [model_providers.cliproxyapi]\n\
         name = \"CLIProxyAPI\"\n\
         base_url = \"{base}/v1\"\n\
         wire_api = \"responses\"\n\
         experimental_bearer_token = {key:?}\n",
        model = existing_model,
    );
    write_secret_file(&codex_path, &codex_toml)?;
    written.push(codex_path);

    let canonical_codex = canonical_dir.join("config.toml");
    write_secret_file(&canonical_codex, &codex_toml)?;
    written.push(canonical_codex);

    Ok(written)
}

fn write_secret_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content).with_context(|| format!("failed to write {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_antigravity_quota_groups() {
        let body = json!({
            "groups": [
                {
                    "displayName": "Gemini Models",
                    "description": "Gemini Neon, Carbon",
                    "buckets": [
                        {
                            "bucketId": "gemini-weekly",
                            "window": "weekly",
                            "resetTime": "2026-12-30T12:05:50Z",
                            "remainingFraction": 0.794
                        },
                        {
                            "bucketId": "gemini-5h",
                            "window": "5h",
                            "resetTime": "2026-12-23T22:05:50Z",
                            "remainingFraction": 0.25
                        }
                    ]
                }
            ]
        });
        let windows = parse_antigravity_quota(&body);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].id, "gemini-5h");
        assert_eq!(windows[0].used_pct, 75.0);
        assert_eq!(windows[0].remaining_pct, 25.0);
        assert_eq!(windows[0].status, "warning");
        assert_eq!(windows[1].id, "gemini-weekly");
        assert_eq!(windows[1].used_pct, 20.6);
        assert_eq!(windows[1].status, "ok");
    }

    #[test]
    fn parses_claude_live_usage() {
        let body = json!({
            "five_hour": {
                "utilization": 62.0,
                "utilization_precise": 61.4,
                "resets_at": "2026-12-24T00:30:00+00:00"
            },
            "seven_day": {
                "utilization": 22.0,
                "utilization_precise": 21.2,
                "resets_at": "2026-12-25T17:00:00+00:00"
            },
            "extra_usage": {
                "is_enabled": false,
                "disabled_reason": "org_level_disabled"
            }
        });
        let (windows, extra) = parse_claude_live_quota(&body);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].id, "five_hour");
        assert_eq!(windows[0].used_pct, 61.4);
        assert_eq!(windows[0].remaining_pct, 38.6);
        assert_eq!(windows[1].id, "seven_day");
        assert_eq!(windows[1].used_pct, 21.2);
        assert_eq!(extra.unwrap().is_enabled, false);
    }

    #[test]
    fn parses_codex_live_usage() {
        let body = json!({
            "plan_type": "plus",
            "rate_limit": {
                "allowed": false,
                "limit_reached": true,
                "primary_window": {
                    "used_percent": 100,
                    "limit_window_seconds": 18000,
                    "reset_at": 1798063607
                },
                "secondary_window": {
                    "used_percent": 50,
                    "limit_window_seconds": 604800,
                    "reset_at": 1798373750
                }
            },
            "credits": {
                "has_credits": false,
                "unlimited": false,
                "balance": "0"
            }
        });
        let (windows, plan, credits) = parse_codex_live_quota(&body);
        assert_eq!(plan.as_deref(), Some("plus"));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].label, "5-Hour Window");
        assert_eq!(windows[0].used_pct, 100.0);
        assert_eq!(windows[0].status, "limit_reached");
        assert_eq!(windows[1].label, "7-Day Window");
        assert_eq!(windows[1].used_pct, 50.0);
        assert_eq!(credits.unwrap().balance.as_deref(), Some("0"));
    }

    #[test]
    fn parses_passive_header_fallbacks() {
        let sigs = HashMap::from([
            ("Anthropic-Ratelimit-Unified-5h-Utilization".into(), "0.85".into()),
            ("Anthropic-Ratelimit-Unified-5h-Reset".into(), "1798072200".into()),
            ("Anthropic-Ratelimit-Unified-5h-Status".into(), "allowed".into()),
            ("X-Codex-Primary-Used-Percent".into(), "100".into()),
            ("X-Codex-Primary-Window-Minutes".into(), "300".into()),
            ("X-Codex-Plan-Type".into(), "plus".into()),
        ]);
        let (windows, plan, _) = parse_passive_signals(&sigs);
        assert_eq!(plan.as_deref(), Some("plus"));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].used_pct, 85.0);
        assert_eq!(windows[0].status, "warning");
        assert_eq!(windows[1].used_pct, 100.0);
        assert_eq!(windows[1].status, "limit_reached");
    }
}
