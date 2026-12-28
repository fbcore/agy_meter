//! Low-overhead post-reset auto-warmup manager (runs strictly on regular polls).

use std::collections::{BTreeMap, BTreeSet};

use chrono::Timelike;

use crate::cli::acp_client::PersistentAcpClient;
use crate::config::AppConfig;
use crate::i18n::{format_absolute_time, local_datetime, tr, tr_fmt};
use crate::storage::db::UsageDatabase;
use crate::storage::models::{
    now_unix_secs, BucketReading, ResetEvent, UsageSnapshot, WarmupRecord,
};

pub const MAX_WARMUP_SESSION_TURNS: i32 = 8;

#[derive(Debug, Clone)]
pub struct WarmupCandidate {
    pub model_group: String,
    pub reason: String,
    pub reset_cycle_key: String,
}

pub fn is_hour_in_active_window(
    hour: i32,
    active_hours_enabled: bool,
    start_hour: i32,
    end_hour: i32,
) -> bool {
    if !active_hours_enabled {
        return true;
    }
    let start = start_hour.rem_euclid(24);
    if end_hour == 24 {
        return hour >= start;
    }
    let end = end_hour.rem_euclid(24);
    if start == end {
        return true;
    }
    if start < end {
        hour >= start && hour < end
    } else {
        hour >= start || hour < end
    }
}

pub fn is_within_active_hours(ts: f64, config: &AppConfig) -> bool {
    let hour = local_datetime(ts).hour() as i32;
    is_hour_in_active_window(
        hour,
        config.warmup_active_hours_enabled,
        config.warmup_start_hour,
        config.warmup_end_hour,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn describe_warmup_preview(
    enabled_groups: &BTreeMap<String, bool>,
    warmup_models: &BTreeMap<String, (String, String)>,
    warmup_on_idle_100: bool,
    active_hours_enabled: bool,
    start_hour: i32,
    end_hour: i32,
    latest_snapshot: Option<&UsageSnapshot>,
    now_ts: f64,
) -> String {
    let active_groups: Vec<&str> = enabled_groups
        .iter()
        .filter(|(_, on)| **on)
        .map(|(g, _)| g.as_str())
        .collect();
    if active_groups.is_empty() {
        return tr("warmup_prev_all_off").to_string();
    }

    let hour_now = local_datetime(now_ts).hour() as i32;
    let start_s = format!("{start_hour:02}");
    let end_s = format!("{end_hour:02}");
    let time_line = if !active_hours_enabled {
        tr("warmup_prev_24h").to_string()
    } else if is_hour_in_active_window(hour_now, true, start_hour, end_hour) {
        tr_fmt("warmup_prev_active", &[("start", &start_s), ("end", &end_s)])
    } else {
        tr_fmt("warmup_prev_quiet", &[("start", &start_s), ("end", &end_s)])
    };

    let mut lines = vec![time_line];
    for group in active_groups {
        let (m_id, effort) = warmup_models
            .get(group)
            .cloned()
            .unwrap_or_else(|| ("gemini-4-hydrogen".to_string(), "low".to_string()));
        let model_label = format!("{m_id} / {effort}");
        let b5 = latest_snapshot.and_then(|s| s.find_bucket(group, "5h"));
        let bw = latest_snapshot.and_then(|s| s.find_bucket(group, "weekly"));

        if b5.is_some_and(|b| b.disabled) {
            lines.push(tr_fmt("warmup_prev_skip_dis", &[("group", group)]));
        } else if bw.is_some_and(|b| b.disabled || b.raw_remaining_pct <= 0.0) {
            lines.push(tr_fmt("warmup_prev_skip_wk", &[("group", group)]));
        } else if b5.is_some_and(|b| b.raw_remaining_pct >= 100.0 && b.reset_ts.is_none()) {
            if warmup_on_idle_100 {
                lines.push(tr_fmt(
                    "warmup_prev_idle_go",
                    &[("group", group), ("model", &model_label)],
                ));
            } else {
                lines.push(tr_fmt("warmup_prev_idle_wait", &[("group", group)]));
            }
        } else if let Some(rst) = b5.and_then(|b| b.reset_ts) {
            let abs_rst = format_absolute_time(rst, now_ts, true, None);
            lines.push(tr_fmt(
                "warmup_prev_after",
                &[("group", group), ("rst", &abs_rst), ("model", &model_label)],
            ));
        } else {
            lines.push(tr_fmt(
                "warmup_prev_wait",
                &[("group", group), ("model", &model_label)],
            ));
        }
    }

    lines.join("\n")
}

pub fn evaluate_candidates(
    account_email: &str,
    buckets: &[BucketReading],
    prev_reset_by_group: &BTreeMap<String, Option<f64>>,
    now_ts: f64,
    config: &AppConfig,
    db: &UsageDatabase,
    early_reset_groups: &BTreeSet<String>,
) -> Vec<WarmupCandidate> {
    if account_email.is_empty() || !is_within_active_hours(now_ts, config) {
        return Vec::new();
    }

    let mut by_group: BTreeMap<&str, BTreeMap<&str, &BucketReading>> = BTreeMap::new();
    for b in buckets {
        by_group
            .entry(b.model_group.as_str())
            .or_default()
            .insert(b.bucket_window.as_str(), b);
    }

    let cooldown_sec = config.warmup_cooldown_min.max(5) as f64 * 60.0;
    let mut candidates = Vec::new();

    for (group_name, windows) in by_group {
        if !config.is_group_warmup_enabled(group_name) {
            continue;
        }
        let Some(b5) = windows.get("5h") else {
            continue;
        };
        if b5.disabled {
            continue;
        }
        if let Some(bw) = windows.get("weekly") {
            if bw.disabled || bw.raw_remaining_pct <= 0.0 {
                continue;
            }
        }
        if b5.raw_remaining_pct < 100.0 {
            continue;
        }

        let prev_reset_ts = prev_reset_by_group.get(group_name).copied().flatten();
        let (reason, cycle_key) = if early_reset_groups.contains(group_name)
            && (b5.reset_ts.is_none()
                || prev_reset_ts.is_some_and(|pr| b5.reset_ts.unwrap() <= pr))
        {
            (
                "early_reset",
                format!("early:{}", (now_ts / 300.0).floor() as i64),
            )
        } else if prev_reset_ts.is_some_and(|pr| now_ts >= pr)
            && (b5.reset_ts.is_none()
                || b5.reset_ts.unwrap() <= prev_reset_ts.unwrap())
        {
            (
                "scheduled_reset",
                format!("reset:{}", prev_reset_ts.unwrap() as i64),
            )
        } else if config.warmup_on_idle_100 && b5.reset_ts.is_none() {
            (
                "idle_100",
                format!("idle:{}", (now_ts / 3600.0).floor() as i64),
            )
        } else {
            continue;
        };

        if db
            .get_last_successful_warmup_for_cycle(account_email, group_name, &cycle_key)
            .is_some()
        {
            continue;
        }
        if let Some(last_evt) = db.get_last_warmup_event(account_email, group_name) {
            if (now_ts - last_evt.ts) < cooldown_sec {
                continue;
            }
        }

        candidates.push(WarmupCandidate {
            model_group: group_name.to_string(),
            reason: reason.to_string(),
            reset_cycle_key: cycle_key,
        });
    }

    candidates
}

pub fn run_warmup_for_group(
    db: &UsageDatabase,
    acp: &mut PersistentAcpClient,
    account_email: &str,
    model_group: &str,
    config: &AppConfig,
    reset_cycle_key: &str,
    now_ts: Option<f64>,
) -> WarmupRecord {
    let ts = now_ts.unwrap_or_else(now_unix_secs);
    let acct = db.get_account(account_email);
    let mut warmup_sid = acct.as_ref().and_then(|a| a.warmup_session_id.clone());
    let mut turn_count = acct.as_ref().map(|a| a.warmup_turn_count).unwrap_or(0);
    if turn_count >= MAX_WARMUP_SESSION_TURNS {
        warmup_sid = None;
        turn_count = 0;
    }

    let (model_id, effort) = config.get_warmup_model(model_group);
    let mut rec = match acp.send_warmup_prompt(warmup_sid.as_deref(), &model_id, &effort) {
        Ok((new_sid, model_used, ok, detail)) => {
            let _ = db.set_account_warmup_session(account_email, Some(&new_sid), turn_count + 1);
            WarmupRecord {
                id: None,
                ts,
                account_email: account_email.to_string(),
                model_group: model_group.to_string(),
                reset_cycle_key: Some(reset_cycle_key.to_string()),
                model_used,
                status: if ok {
                    "success".to_string()
                } else {
                    "error".to_string()
                },
                detail,
            }
        }
        Err(err) => WarmupRecord {
            id: None,
            ts,
            account_email: account_email.to_string(),
            model_group: model_group.to_string(),
            reset_cycle_key: Some(reset_cycle_key.to_string()),
            model_used: model_id,
            status: "error".to_string(),
            detail: err,
        },
    };
    rec.id = db.record_warmup_event(&rec).ok();
    rec
}

pub fn process_poll_warmups(
    db: &UsageDatabase,
    acp: &mut PersistentAcpClient,
    account_email: &str,
    buckets: &[BucketReading],
    prev_reset_by_group: &BTreeMap<String, Option<f64>>,
    reset_events: &[ResetEvent],
    config: &AppConfig,
    now_ts: f64,
) -> Vec<WarmupRecord> {
    let early_groups: BTreeSet<String> = reset_events
        .iter()
        .filter(|e| e.kind == "early_reset" && e.bucket_window == "5h")
        .map(|e| e.model_group.clone())
        .collect();
    let candidates = evaluate_candidates(
        account_email,
        buckets,
        prev_reset_by_group,
        now_ts,
        config,
        db,
        &early_groups,
    );
    let mut records = Vec::with_capacity(candidates.len());
    for cand in candidates {
        records.push(run_warmup_for_group(
            db,
            acp,
            account_email,
            &cand.model_group,
            config,
            &cand.reset_cycle_key,
            Some(now_ts),
        ));
    }
    records
}
