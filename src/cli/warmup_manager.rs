//! Low-overhead post-reset auto-warmup and work-schedule 5h reset optimizer.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration as ChronoDuration, Local, TimeZone, Timelike};

use crate::analytics::burn_rate::ActiveBurnStats;
use crate::cli::acp_client::PersistentAcpClient;
use crate::config::AppConfig;
use crate::i18n::{format_absolute_time, local_datetime, tr, tr_fmt};
use crate::storage::db::UsageDatabase;
use crate::storage::models::{
    now_unix_secs, BucketReading, ResetEvent, UsageSnapshot, WarmupRecord,
};

pub const MAX_WARMUP_SESSION_TURNS: i32 = 8;
const FIVE_HOURS_SEC: f64 = 5.0 * 3600.0;
const WORK_END_TAIL_GUARD_SEC: f64 = 5400.0; // 1.5h before work end, stay idle for tomorrow's align

#[derive(Debug, Clone)]
pub struct WarmupCandidate {
    pub model_group: String,
    pub reason: String,
    pub reset_cycle_key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AlignmentStatus {
    Aligned {
        reset_ts: f64,
    },
    ActiveEarlierReset {
        current_reset_ts: f64,
    },
    ActiveOtherCycle {
        current_reset_ts: f64,
        next_fire_ts: f64,
    },
    ReadyToFireNow {
        expected_reset_ts: f64,
    },
    WaitingToFire {
        fire_ts: f64,
        target_ts: f64,
    },
}

#[derive(Debug, Clone)]
pub struct ResetOptimizationPlan {
    pub work_start_ts: f64,
    pub work_end_ts: f64,
    pub target_reset_ts: f64,
    pub fire_ts: f64,
    pub next_fire_ts: f64,
    pub midpoint_offset_hours: f64,
    pub burn_safe_offset_hours: Option<f64>,
    pub target_offset_hours: f64,
    pub used_burn_rate: bool,
    pub burn_stats: Option<ActiveBurnStats>,
    pub current_reset_ts: Option<f64>,
    pub alignment_status: AlignmentStatus,
}

fn local_ts_for_day(base_date: chrono::NaiveDate, day_offset: i64, hour: i32, minute: i32) -> f64 {
    let date = base_date + ChronoDuration::days(day_offset);
    let h = hour.clamp(0, 23) as u32;
    let m = minute.clamp(0, 59) as u32;
    let naive = date.and_hms_opt(h, m, 0).unwrap();
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp() as f64)
        .unwrap_or(0.0)
}

pub fn compute_reset_optimization_plan(
    config: &AppConfig,
    now_ts: f64,
    burn_stats: Option<ActiveBurnStats>,
    current_reset_ts: Option<f64>,
) -> ResetOptimizationPlan {
    let duration_h = config.work_duration_hours.clamp(2.0, 12.0);
    let margin_pct = config.optimize_safety_margin_pct.clamp(50.0, 95.0);
    let midpoint_offset_hours = (duration_h / 2.0).clamp(0.5, 4.5);
    let burn_safe_offset_hours = burn_stats
        .as_ref()
        .map(|s| (margin_pct / s.avg_raw_pct_per_hour.max(2.0)).clamp(0.75, 4.5));

    let (target_offset_hours, used_burn_rate) = if config.optimize_use_burn_rate {
        if let Some(b_off) = burn_safe_offset_hours {
            if b_off < midpoint_offset_hours {
                (b_off, true)
            } else {
                (midpoint_offset_hours, true)
            }
        } else {
            (midpoint_offset_hours, false)
        }
    } else {
        (midpoint_offset_hours, false)
    };

    let today = local_datetime(now_ts).date_naive();
    let mut chosen_offset = 0i64;
    let mut work_start_ts = 0.0;
    let mut work_end_ts = 0.0;
    for day_offset in -1..=2_i64 {
        let ws = local_ts_for_day(
            today,
            day_offset,
            config.work_start_hour,
            config.work_start_minute,
        );
        let we = ws + duration_h * 3600.0;
        if we > now_ts {
            chosen_offset = day_offset;
            work_start_ts = ws;
            work_end_ts = we;
            break;
        }
    }

    let target_reset_ts = work_start_ts + target_offset_hours * 3600.0;
    let fire_ts = target_reset_ts - FIVE_HOURS_SEC;

    let next_ws = local_ts_for_day(
        today,
        chosen_offset + 1,
        config.work_start_hour,
        config.work_start_minute,
    );
    let next_target_ts = next_ws + target_offset_hours * 3600.0;
    let next_fire_ts = next_target_ts - FIVE_HOURS_SEC;

    let alignment_status = match current_reset_ts {
        Some(cr) if cr > now_ts => {
            if (cr - target_reset_ts).abs() <= 1800.0 {
                AlignmentStatus::Aligned { reset_ts: cr }
            } else if cr > fire_ts && cr < target_reset_ts {
                AlignmentStatus::ActiveEarlierReset {
                    current_reset_ts: cr,
                }
            } else {
                let nf = if cr <= fire_ts { fire_ts } else { next_fire_ts };
                AlignmentStatus::ActiveOtherCycle {
                    current_reset_ts: cr,
                    next_fire_ts: nf,
                }
            }
        }
        _ => {
            if now_ts >= fire_ts && now_ts < work_end_ts - WORK_END_TAIL_GUARD_SEC {
                AlignmentStatus::ReadyToFireNow {
                    expected_reset_ts: now_ts + FIVE_HOURS_SEC,
                }
            } else if now_ts < fire_ts {
                AlignmentStatus::WaitingToFire {
                    fire_ts,
                    target_ts: target_reset_ts,
                }
            } else {
                AlignmentStatus::WaitingToFire {
                    fire_ts: next_fire_ts,
                    target_ts: next_target_ts,
                }
            }
        }
    };

    ResetOptimizationPlan {
        work_start_ts,
        work_end_ts,
        target_reset_ts,
        fire_ts,
        next_fire_ts,
        midpoint_offset_hours,
        burn_safe_offset_hours,
        target_offset_hours,
        used_burn_rate,
        burn_stats,
        current_reset_ts,
        alignment_status,
    }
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
    config: &AppConfig,
    latest_snapshot: Option<&UsageSnapshot>,
    burn_stats_by_group: &BTreeMap<String, Option<ActiveBurnStats>>,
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

    let mode = config.effective_warmup_mode();
    if mode == "target_reset" {
        let primary_group = active_groups[0];
        let primary_stats = burn_stats_by_group.get(primary_group).cloned().flatten();
        let primary_rst = latest_snapshot
            .and_then(|s| s.find_bucket(primary_group, "5h"))
            .and_then(|b| b.reset_ts);
        let plan = compute_reset_optimization_plan(config, now_ts, primary_stats, primary_rst);

        let ws_s = local_datetime(plan.work_start_ts).format("%H:%M").to_string();
        let we_s = local_datetime(plan.work_end_ts).format("%H:%M").to_string();
        let tgt_s = local_datetime(plan.target_reset_ts).format("%H:%M").to_string();
        let fire_s = local_datetime(plan.fire_ts).format("%H:%M").to_string();
        let margin_s = format!("{:.0}", config.optimize_safety_margin_pct);

        let header = if let Some(ref st) = plan.burn_stats {
            if config.optimize_use_burn_rate {
                let rate_s = format!("{:.1}", st.avg_raw_pct_per_hour);
                tr_fmt(
                    "warmup_prev_opt_header",
                    &[
                        ("start", &ws_s),
                        ("end", &we_s),
                        ("target", &tgt_s),
                        ("fire", &fire_s),
                        ("rate", &rate_s),
                        ("margin", &margin_s),
                    ],
                )
            } else {
                tr_fmt(
                    "warmup_prev_opt_header_mid",
                    &[
                        ("start", &ws_s),
                        ("end", &we_s),
                        ("target", &tgt_s),
                        ("fire", &fire_s),
                    ],
                )
            }
        } else {
            tr_fmt(
                "warmup_prev_opt_header_mid",
                &[
                    ("start", &ws_s),
                    ("end", &we_s),
                    ("target", &tgt_s),
                    ("fire", &fire_s),
                ],
            )
        };

        let mut lines = vec![header];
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
                continue;
            }
            if bw.is_some_and(|b| b.disabled || b.raw_remaining_pct <= 0.0) {
                lines.push(tr_fmt("warmup_prev_skip_wk", &[("group", group)]));
                continue;
            }
            let g_stats = burn_stats_by_group.get(group).cloned().flatten();
            let g_rst = b5.and_then(|b| b.reset_ts);
            let g_plan = compute_reset_optimization_plan(config, now_ts, g_stats, g_rst);

            match g_plan.alignment_status {
                AlignmentStatus::Aligned { reset_ts } => {
                    let r_s = format_absolute_time(reset_ts, now_ts, true, None);
                    lines.push(tr_fmt(
                        "warmup_prev_opt_aligned",
                        &[("group", group), ("rst", &r_s)],
                    ));
                }
                AlignmentStatus::ActiveEarlierReset { current_reset_ts }
                | AlignmentStatus::ActiveOtherCycle {
                    current_reset_ts, ..
                } => {
                    let r_s = format_absolute_time(current_reset_ts, now_ts, true, None);
                    let nf_s = format_absolute_time(g_plan.fire_ts, now_ts, true, None);
                    let next_s = match g_plan.alignment_status {
                        AlignmentStatus::ActiveOtherCycle { next_fire_ts, .. } => {
                            format_absolute_time(next_fire_ts, now_ts, true, None)
                        }
                        _ => nf_s,
                    };
                    lines.push(tr_fmt(
                        "warmup_prev_opt_other_cycle",
                        &[("group", group), ("rst", &r_s), ("fire", &next_s)],
                    ));
                }
                AlignmentStatus::ReadyToFireNow { expected_reset_ts } => {
                    let r_s = format_absolute_time(expected_reset_ts, now_ts, true, None);
                    lines.push(tr_fmt(
                        "warmup_prev_opt_fire_now",
                        &[("group", group), ("model", &model_label), ("rst", &r_s)],
                    ));
                }
                AlignmentStatus::WaitingToFire { fire_ts, .. } => {
                    let f_s = format_absolute_time(fire_ts, now_ts, true, None);
                    lines.push(tr_fmt(
                        "warmup_prev_opt_wait_fire",
                        &[("group", group), ("fire", &f_s), ("model", &model_label)],
                    ));
                }
            }
        }
        return lines.join("\n");
    }

    let hour_now = local_datetime(now_ts).hour() as i32;
    let start_s = format!("{:02}", config.warmup_start_hour);
    let end_s = format!("{:02}", config.warmup_end_hour);
    let time_line = if !config.warmup_active_hours_enabled {
        tr("warmup_prev_24h").to_string()
    } else if is_hour_in_active_window(
        hour_now,
        true,
        config.warmup_start_hour,
        config.warmup_end_hour,
    ) {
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
            if mode == "idle_100" {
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

#[allow(clippy::too_many_arguments)]
pub fn evaluate_candidates(
    account_email: &str,
    buckets: &[BucketReading],
    prev_reset_by_group: &BTreeMap<String, Option<f64>>,
    now_ts: f64,
    config: &AppConfig,
    db: &UsageDatabase,
    early_reset_groups: &BTreeSet<String>,
    burn_stats_by_group: &BTreeMap<String, Option<ActiveBurnStats>>,
) -> Vec<WarmupCandidate> {
    if account_email.is_empty() {
        return Vec::new();
    }

    let mode = config.effective_warmup_mode();
    if mode != "target_reset" && !is_within_active_hours(now_ts, config) {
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

        let (reason, cycle_key) = if mode == "target_reset" {
            // Only trigger when 5h timer is idle (reset_ts is None)
            if b5.reset_ts.is_some() {
                continue;
            }
            let stats = burn_stats_by_group.get(group_name).cloned().flatten();
            let plan = compute_reset_optimization_plan(config, now_ts, stats, None);

            if now_ts >= plan.fire_ts && now_ts < plan.target_reset_ts {
                ("target_optimize", format!("opt:{}", plan.work_start_ts as i64))
            } else if now_ts >= plan.target_reset_ts
                && now_ts < (plan.work_end_ts - WORK_END_TAIL_GUARD_SEC)
                && (now_ts + FIVE_HOURS_SEC) <= (plan.next_fire_ts - 600.0)
            {
                let slot = ((now_ts - plan.target_reset_ts).max(0.0) / 14_400.0).floor() as i64;
                (
                    "target_continue",
                    format!("opt_cont:{}:{slot}", plan.work_start_ts as i64),
                )
            } else {
                continue;
            }
        } else {
            let prev_reset_ts = prev_reset_by_group.get(group_name).copied().flatten();
            if early_reset_groups.contains(group_name)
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
            } else if mode == "idle_100" && b5.reset_ts.is_none() {
                (
                    "idle_100",
                    format!("idle:{}", (now_ts / 3600.0).floor() as i64),
                )
            } else {
                continue;
            }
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

#[allow(clippy::too_many_arguments)]
pub fn process_poll_warmups(
    db: &UsageDatabase,
    acp: &mut PersistentAcpClient,
    account_email: &str,
    buckets: &[BucketReading],
    prev_reset_by_group: &BTreeMap<String, Option<f64>>,
    reset_events: &[ResetEvent],
    config: &AppConfig,
    burn_stats_by_group: &BTreeMap<String, Option<ActiveBurnStats>>,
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
        burn_stats_by_group,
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
