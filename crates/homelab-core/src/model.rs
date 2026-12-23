use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Debug, Clone, Deserialize)]
pub struct ClusterGuest {
    pub vmid: u32,
    #[serde(rename = "type")]
    pub guest_type: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub tags: Option<String>,
    #[serde(default)]
    pub template: Option<u8>,
}

impl ClusterGuest {
    pub fn is_template(&self) -> bool {
        self.template.unwrap_or(0) != 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedDescription {
    pub raw_clean: String,
    pub since: Option<String>,
    pub claimed_by: Option<String>,
    pub thread_id: Option<String>,
    pub purpose: String,
}

pub fn parse_tags(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(|c: char| c == ';' || c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

pub fn has_tag(cfg: &Value, tag: &str) -> bool {
    parse_tags(cfg.get("tags").and_then(Value::as_str))
        .iter()
        .any(|t| t == tag)
}

pub fn strip_claim(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\s*\[(?:claim|thread)\s+[^\]]+\]").unwrap());
    re.replace_all(text, "").trim().to_string()
}

pub fn extract_thread_id(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\[thread\s+([^\]]+)\]").unwrap());
    re.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn parse_description(raw: Option<&str>) -> ParsedDescription {
    static RE_IN_USE: OnceLock<Regex> = OnceLock::new();
    static RE_BY: OnceLock<Regex> = OnceLock::new();

    let raw_str = raw.unwrap_or("");
    let thread_id = extract_thread_id(raw_str);
    let clean = strip_claim(raw_str);
    let first_line = clean.lines().next().unwrap_or("").trim().to_string();

    let re_in_use = RE_IN_USE.get_or_init(|| {
        Regex::new(r"^In use since (\d{4}-\d{2}-\d{2} \d{2}:\d{2})(?: by ([^:]+))?:\s*(.*)$")
            .unwrap()
    });
    let re_by = RE_BY.get_or_init(|| Regex::new(r"^(.*?)\s*\[by\s+([^\]]+)\]$").unwrap());

    if let Some(caps) = re_in_use.captures(&first_line) {
        let since = caps.get(1).map(|m| m.as_str().to_string());
        let claimed_by = caps
            .get(2)
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty());
        let purpose = caps
            .get(3)
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        return ParsedDescription {
            raw_clean: first_line,
            since,
            claimed_by,
            thread_id,
            purpose,
        };
    }

    if let Some(caps) = re_by.captures(&first_line) {
        let purpose = caps
            .get(1)
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        let claimed_by = caps.get(2).map(|m| m.as_str().trim().to_string());
        return ParsedDescription {
            raw_clean: first_line,
            since: None,
            claimed_by,
            thread_id,
            purpose,
        };
    }

    ParsedDescription {
        raw_clean: first_line.clone(),
        since: None,
        claimed_by: None,
        thread_id,
        purpose: first_line,
    }
}

pub fn extract_disk_gb(cfg: &Value) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"size=(\d+(?:\.\d+)?)([GMKT])").unwrap());

    for key in ["scsi0", "virtio0", "sata0", "rootfs"] {
        if let Some(val) = cfg.get(key).and_then(Value::as_str)
            && let Some(caps) = re.captures(val) {
                let num: f64 = caps[1].parse().ok()?;
                let gb = match &caps[2] {
                    "G" => (num * 10.0).round() / 10.0,
                    "T" => (num * 1024.0 * 10.0).round() / 10.0,
                    "M" => (num / 1024.0 * 100.0).round() / 100.0,
                    "K" => (num / (1024.0 * 1024.0) * 100.0).round() / 100.0,
                    _ => continue,
                };
                return Some(gb);
            }
    }
    None
}

pub fn value_as_u64(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f as u64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn value_as_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn value_is_truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.trim(), "1" | "true" | "yes"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strips_claim_code_and_parses_in_use_description() {
        let d = parse_description(Some(
            "In use since 2026-12-23 17:44 by mgmt: Build and test demo [claim a1b2c3] [thread fafc9aa6-b1ae]\nextra",
        ));
        assert_eq!(d.since.as_deref(), Some("2026-12-23 17:44"));
        assert_eq!(d.claimed_by.as_deref(), Some("mgmt"));
        assert_eq!(d.thread_id.as_deref(), Some("fafc9aa6-b1ae"));
        assert_eq!(d.purpose, "Build and test demo");
        assert!(!d.raw_clean.contains("a1b2c3"));
        assert!(!d.raw_clean.contains("fafc9aa6"));
    }

    #[test]
    fn parses_created_by_description() {
        let d = parse_description(Some("Sandbox VM [by SSH 192.168.1.50]"));
        assert_eq!(d.purpose, "Sandbox VM");
        assert_eq!(d.claimed_by.as_deref(), Some("SSH 192.168.1.50"));
        assert!(d.since.is_none());
    }

    #[test]
    fn parses_tags_with_mixed_separators() {
        assert_eq!(
            parse_tags(Some("agent;busy,spare extra")),
            vec!["agent", "busy", "spare", "extra"]
        );
    }

    #[test]
    fn extracts_disk_size_gb() {
        let cfg = json!({"scsi0": "local-lvm:vm-121-disk-0,discard=on,iothread=1,size=60G"});
        assert_eq!(extract_disk_gb(&cfg), Some(60.0));
        let cfg_t = json!({"virtio0": "local-lvm:vm-100-disk-0,size=1.5T"});
        assert_eq!(extract_disk_gb(&cfg_t), Some(1536.0));
    }
}
