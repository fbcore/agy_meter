//! Parsers for `agy acp` /usage markdown, `agy usage --json`, and `agy login --status`.

use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, TimeZone, Utc};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

use crate::storage::models::BucketReading;

fn group_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*-\s+\*\*(.+?)\*\*\s*$").unwrap())
}

fn bucket_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*-\s+([^:]+):\s*(.+?)\s*$").unwrap())
}

fn pct_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([0-9]+(?:\.[0-9]+)?)\s*%").unwrap())
}

fn reset_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\(resets\s+(\d{4}-\d{2}-\d{2}\s+\d{2}:\d{2}(?::\d{2})?)(?:\s+([A-Za-z0-9_+\-:]+))?\)",
        )
        .unwrap()
    })
}

fn offset_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^([+-])(\d{1,2}):?(\d{2})?$").unwrap())
}

fn login_email_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)Signed in as\s+([^\s(]+)").unwrap())
}

fn log_email_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:applyAuthResult:\s*email=|authenticated successfully as\s+)([^\s,]+)")
            .unwrap()
    })
}

fn resolve_offset_seconds(label: Option<&str>) -> Option<i32> {
    let raw = label?.trim();
    if raw.is_empty() {
        return None;
    }
    let upper = raw.to_uppercase();
    let hours = match upper.as_str() {
        "UTC" | "GMT" | "Z" => return Some(0),
        "KST" | "JST" => 9,
        "PST" => -8,
        "PDT" => -7,
        "EST" => -5,
        "EDT" => -4,
        "CST" => -6,
        "CDT" => -5,
        "MST" => -7,
        "MDT" => -6,
        "CET" => 1,
        "CEST" => 2,
        "IST" => return Some(5 * 3600 + 30 * 60),
        _ => {
            if let Some(caps) = offset_re().captures(raw) {
                let sign = if &caps[1] == "+" { 1 } else { -1 };
                let hh: i32 = caps[2].parse().ok()?;
                let mm: i32 = caps.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                return Some(sign * (hh * 3600 + mm * 60));
            }
            return None;
        }
    };
    Some(hours * 3600)
}

fn parse_reset_datetime(dt_str: &str, tz_label: Option<&str>) -> Option<f64> {
    let trimmed = dt_str.trim();
    let fmt = if trimmed.matches(':').count() == 2 {
        "%Y-%m-%d %H:%M:%S"
    } else {
        "%Y-%m-%d %H:%M"
    };
    let naive = NaiveDateTime::parse_from_str(trimmed, fmt).ok()?;
    if let Some(off_sec) = resolve_offset_seconds(tz_label) {
        let offset = FixedOffset::east_opt(off_sec)?;
        return offset
            .from_local_datetime(&naive)
            .single()
            .map(|dt| dt.timestamp() as f64);
    }
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.timestamp() as f64)
        .or_else(|| Some(Utc.from_utc_datetime(&naive).timestamp() as f64))
}

fn parse_iso_ts(raw: Option<&str>) -> Option<f64> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Some(dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 * 1e-9);
    }
    let normalized = text.replace(' ', "T");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&normalized) {
        return Some(dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 * 1e-9);
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(Utc.from_utc_datetime(&naive).timestamp() as f64);
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, "%Y-%m-%dT%H:%M:%S") {
        return Some(Utc.from_utc_datetime(&naive).timestamp() as f64);
    }
    None
}

fn normalize_window(name: &str) -> Option<&'static str> {
    let low = name.trim().to_lowercase();
    if low.contains("week") {
        Some("weekly")
    } else if low.contains("five hour")
        || low.contains("5-hour")
        || low.contains("5 hour")
        || low == "5h"
    {
        Some("5h")
    } else {
        None
    }
}

pub fn parse_acp_usage_markdown(text: &str) -> Vec<BucketReading> {
    let mut readings = Vec::new();
    let mut in_quota = false;
    let mut current_group: Option<String> = None;

    for raw_line in text.lines() {
        let stripped = raw_line.trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped.starts_with("###") {
            in_quota = stripped.to_lowercase().contains("quota");
            current_group = None;
            continue;
        }
        if !in_quota {
            continue;
        }

        if let Some(mg) = group_re().captures(raw_line) {
            current_group = Some(mg[1].trim().to_string());
            continue;
        }

        let Some(group) = current_group.as_deref() else {
            continue;
        };
        let Some(mb) = bucket_re().captures(raw_line) else {
            continue;
        };
        let label = mb[1].trim();
        let value_part = mb[2].trim();
        let Some(window) = normalize_window(label) else {
            continue;
        };

        if value_part.to_lowercase().contains("disabled") {
            readings.push(BucketReading {
                model_group: group.to_string(),
                bucket_window: window.to_string(),
                raw_remaining_pct: 0.0,
                reset_ts: None,
                disabled: true,
                raw_description: value_part.to_string(),
            });
            continue;
        }

        let Some(mp) = pct_re().captures(value_part) else {
            continue;
        };
        let Ok(pct_raw) = mp[1].parse::<f64>() else {
            continue;
        };
        let pct = pct_raw.clamp(0.0, 100.0);
        let reset_ts = reset_re()
            .captures(value_part)
            .and_then(|mr| parse_reset_datetime(&mr[1], mr.get(2).map(|m| m.as_str())));

        readings.push(BucketReading {
            model_group: group.to_string(),
            bucket_window: window.to_string(),
            raw_remaining_pct: pct,
            reset_ts,
            disabled: false,
            raw_description: value_part.to_string(),
        });
    }

    readings
}

pub fn parse_cli_usage_json(raw_json: &str) -> Vec<BucketReading> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(payload) = serde_json::from_str::<Value>(trimmed) else {
        return Vec::new();
    };
    let groups = payload
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(|g| g.as_array());
    let Some(groups) = groups else {
        return Vec::new();
    };

    let mut readings = Vec::new();
    for group in groups {
        let Some(group_name) = group
            .get("name")
            .and_then(|n| n.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(buckets) = group.get("buckets").and_then(|b| b.as_array()) else {
            continue;
        };
        for bucket in buckets {
            let mut window = bucket
                .get("window")
                .and_then(|w| w.as_str())
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            if window != "weekly" && window != "5h" {
                window = bucket
                    .get("name")
                    .and_then(|n| n.as_str())
                    .and_then(normalize_window)
                    .unwrap_or("")
                    .to_string();
            }
            if window != "weekly" && window != "5h" {
                continue;
            }
            let disabled = bucket
                .get("disabled")
                .and_then(|d| d.as_bool())
                .unwrap_or(false);
            let frac = bucket.get("remaining_fraction").and_then(|f| f.as_f64());
            let pct = if disabled {
                0.0
            } else if let Some(f) = frac {
                (f * 100.0).clamp(0.0, 100.0)
            } else {
                100.0
            };
            let reset_ts = parse_iso_ts(bucket.get("reset_time").and_then(|r| r.as_str()));
            let raw_desc = bucket
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string();

            readings.push(BucketReading {
                model_group: group_name.to_string(),
                bucket_window: window,
                raw_remaining_pct: pct,
                reset_ts,
                disabled,
                raw_description: raw_desc,
            });
        }
    }
    readings
}

pub fn parse_login_status(text: &str) -> Option<String> {
    login_email_re()
        .captures(text)
        .map(|m| m[1].trim().to_string())
}

pub fn parse_email_from_acp_log(log_text: &str) -> Option<String> {
    log_email_re()
        .captures_iter(log_text)
        .last()
        .map(|m| m[1].trim().to_string())
}
