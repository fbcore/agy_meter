//! Data models for accounts, quota samples, reset events, and analytics.

use serde::{Deserialize, Serialize};

pub const ACCOUNT_PALETTE: &[&str] = &[
    "#5B8DEF", // muted slate blue
    "#8B7ED8", // muted indigo-violet
    "#4E9F78", // muted sage green
    "#C98A4B", // muted ochre
    "#B86B82", // muted dusty rose
    "#4B9AA0", // muted teal
    "#8E94A3", // neutral slate
    "#C96A6A", // muted brick
];

/// Return 20.0 for Ultra 20x, 5.0 for Ultra / Team Premium, 1.0 otherwise.
pub fn infer_scale_factor(tier_id: Option<&str>, tier_name: Option<&str>) -> f64 {
    let tid = tier_id.unwrap_or("").to_lowercase();
    let tname = tier_name.unwrap_or("").to_lowercase();
    if tid.contains("20x") || tname.contains("20x") {
        20.0
    } else if tid.contains("ultra") || tname.contains("ultra") || tname.contains("team premium") {
        5.0
    } else {
        1.0
    }
}

pub fn format_duration_compact(seconds: f64) -> String {
    let sec = seconds.round().max(0.0) as u64;
    let days = sec / 86400;
    let rem = sec % 86400;
    let hours = rem / 3600;
    let minutes = (rem % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else {
        format!("{minutes}m")
    }
}

pub fn short_account_label(email: &str) -> String {
    if email.is_empty() {
        return "알 수 없음".to_string();
    }
    let local = email.split('@').next().unwrap_or(email);
    let chars: Vec<char> = local.chars().collect();
    if chars.len() <= 18 {
        local.to_string()
    } else {
        let prefix: String = chars.into_iter().take(16).collect();
        format!("{prefix}…")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountInfo {
    pub email: String,
    pub tier_id: Option<String>,
    pub tier_name: Option<String>,
    pub detected_scale: f64,
    pub scale_override: Option<f64>,
    pub color_hex: String,
    pub meter_session_id: Option<String>,
    pub warmup_session_id: Option<String>,
    pub warmup_turn_count: i32,
    pub first_seen_ts: f64,
    pub last_seen_ts: f64,
}

impl AccountInfo {
    pub fn effective_scale(&self) -> f64 {
        if let Some(ov) = self.scale_override {
            if ov > 0.0 {
                return ov;
            }
        }
        if self.detected_scale > 0.0 {
            self.detected_scale
        } else {
            1.0
        }
    }

    pub fn max_pct(&self) -> f64 {
        100.0 * self.effective_scale()
    }

    pub fn tier_display(&self) -> String {
        let scale = self.effective_scale();
        if scale >= 19.5 {
            return "Ultra 20x".to_string();
        }
        if scale >= 4.5 {
            return "Ultra 5x".to_string();
        }
        let name = self.tier_name.as_deref().unwrap_or("").trim();
        if name.is_empty() || name.eq_ignore_ascii_case("google ai pro") {
            return "Pro".to_string();
        }
        if name.len() > 10 && name[..10].eq_ignore_ascii_case("google ai ") {
            return name[10..].trim().to_string();
        }
        name.to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BucketReading {
    pub model_group: String,
    pub bucket_window: String, // "5h" or "weekly"
    pub raw_remaining_pct: f64,
    pub reset_ts: Option<f64>,
    pub disabled: bool,
    pub raw_description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BucketSample {
    pub id: Option<i64>,
    pub ts: f64,
    pub account_email: String,
    pub model_group: String,
    pub bucket_window: String,
    pub raw_remaining_pct: f64,
    pub scale_factor: f64,
    pub scaled_remaining_pct: f64,
    pub reset_ts: Option<f64>,
    pub disabled: bool,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct UsageSnapshot {
    pub ts: f64,
    pub account_email: String,
    pub tier_id: Option<String>,
    pub tier_name: Option<String>,
    pub scale_factor: f64,
    pub buckets: Vec<BucketReading>,
    pub source: String,
}

impl UsageSnapshot {
    pub fn find_bucket(&self, model_group: &str, bucket_window: &str) -> Option<&BucketReading> {
        self.buckets
            .iter()
            .find(|b| b.model_group == model_group && b.bucket_window == bucket_window)
    }
}

#[derive(Debug, Clone)]
pub struct WarmupRecord {
    pub id: Option<i64>,
    pub ts: f64,
    pub account_email: String,
    pub model_group: String,
    pub reset_cycle_key: Option<String>,
    pub model_used: String,
    pub status: String, // "success" | "error" | "skipped"
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct ResetEvent {
    pub id: Option<i64>,
    pub ts: f64,
    pub account_email: String,
    pub model_group: String,
    pub bucket_window: String,
    pub kind: String, // "early_reset" | "scheduled_reset"
    pub prev_raw_pct: f64,
    pub curr_raw_pct: f64,
    pub scale_factor: f64,
    pub prev_scaled_pct: f64,
    pub curr_scaled_pct: f64,
    pub expected_reset_ts: Option<f64>,
    pub new_reset_ts: Option<f64>,
    pub early_by_sec: f64,
}

#[derive(Debug, Clone)]
pub struct UsableRecoveryEvent {
    pub ts: f64,
    pub account_email: String,
    pub model_group: String,
    pub bucket_window: String,
    pub prev_raw_pct: f64,
    pub prev_disabled: bool,
    pub curr_raw_pct: f64,
    pub scale_factor: f64,
    pub curr_scaled_pct: f64,
    pub new_reset_ts: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct BurnRateEstimate {
    pub burn_rate_per_hour: f64,
    pub raw_burn_rate_per_hour: f64,
    pub eta_ts: Option<f64>,
    pub seconds_until_empty: Option<f64>,
    pub will_exhaust_before_reset: Option<bool>,
    pub status: String, // "burning" | "idle" | "depleted" | "disabled" | "insufficient_data"
    pub sample_count: usize,
    pub span_seconds: f64,
}

impl Default for BurnRateEstimate {
    fn default() -> Self {
        Self {
            burn_rate_per_hour: 0.0,
            raw_burn_rate_per_hour: 0.0,
            eta_ts: None,
            seconds_until_empty: None,
            will_exhaust_before_reset: None,
            status: "insufficient_data".to_string(),
            sample_count: 0,
            span_seconds: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SeriesPoint {
    pub ts: f64,
    pub value: f64,
    pub raw_pct: f64,
    pub scaled_pct: f64,
    pub burn_rate_per_hour: Option<f64>,
    pub reset_ts: Option<f64>,
    pub scale_factor: f64,
}

#[derive(Debug, Clone)]
pub struct AccountSeries {
    pub account_email: String,
    pub color_hex: String,
    pub scale_factor: f64,
    pub segments: Vec<Vec<SeriesPoint>>,
    pub reset_markers: Vec<f64>,
    pub projection: Vec<(f64, f64)>,
}

#[derive(Debug, Clone)]
pub struct FiveHourBandSegment {
    pub t_start: f64,
    pub t_end: f64,
    pub ceil_scaled_pct: f64,
    pub floor_scaled_pct: f64,
    pub raw_5h_remaining: f64,
    pub is_current: bool,
    pub account_email: String,
}

pub fn now_unix_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
