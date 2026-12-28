//! Burn rate, exhaustion ETA, cycle splitting, 5h band, and early reset detection.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::storage::models::{
    AccountSeries, BucketSample, BurnRateEstimate, FiveHourBandSegment, ResetEvent, SeriesPoint,
    UsableRecoveryEvent,
};

pub const DEFAULT_EARLY_RESET_TOLERANCE_SEC: f64 = 300.0;
pub const DEFAULT_MIN_RESET_JUMP_RAW_PCT: f64 = 2.0;
pub const DEFAULT_5H_TO_WEEKLY_RATIO: f64 = 0.28;

pub fn detect_reset_event(
    prev: Option<&BucketSample>,
    curr: &BucketSample,
    tolerance_sec: f64,
    min_jump_raw_pct: f64,
) -> Option<ResetEvent> {
    let prev = prev?;
    if prev.account_email != curr.account_email
        || prev.model_group != curr.model_group
        || prev.bucket_window != curr.bucket_window
    {
        return None;
    }

    let recovered = if !prev.disabled && !curr.disabled {
        (curr.raw_remaining_pct - prev.raw_remaining_pct) >= min_jump_raw_pct
    } else {
        prev.disabled && !curr.disabled && curr.raw_remaining_pct > 0.0
    };

    if !recovered {
        return None;
    }

    let (kind, early_by_sec) = match prev.reset_ts {
        Some(expected) if curr.ts < (expected - tolerance_sec) => {
            ("early_reset".to_string(), expected - curr.ts)
        }
        _ => ("scheduled_reset".to_string(), 0.0),
    };

    Some(ResetEvent {
        id: None,
        ts: curr.ts,
        account_email: curr.account_email.clone(),
        model_group: curr.model_group.clone(),
        bucket_window: curr.bucket_window.clone(),
        kind,
        prev_raw_pct: prev.raw_remaining_pct,
        curr_raw_pct: curr.raw_remaining_pct,
        scale_factor: curr.scale_factor,
        prev_scaled_pct: prev.raw_remaining_pct * curr.scale_factor,
        curr_scaled_pct: curr.scaled_remaining_pct,
        expected_reset_ts: prev.reset_ts,
        new_reset_ts: curr.reset_ts,
        early_by_sec,
    })
}

pub fn detect_usable_recovery(
    prev: Option<&BucketSample>,
    curr: &BucketSample,
) -> Option<UsableRecoveryEvent> {
    let prev = prev?;
    if prev.account_email != curr.account_email
        || prev.model_group != curr.model_group
        || prev.bucket_window != curr.bucket_window
    {
        return None;
    }

    let was_unusable = prev.disabled || prev.raw_remaining_pct <= 0.0;
    let is_usable = !curr.disabled && curr.raw_remaining_pct > 0.0;
    if !(was_unusable && is_usable) {
        return None;
    }

    Some(UsableRecoveryEvent {
        ts: curr.ts,
        account_email: curr.account_email.clone(),
        model_group: curr.model_group.clone(),
        bucket_window: curr.bucket_window.clone(),
        prev_raw_pct: prev.raw_remaining_pct,
        prev_disabled: prev.disabled,
        curr_raw_pct: curr.raw_remaining_pct,
        scale_factor: curr.scale_factor,
        curr_scaled_pct: curr.scaled_remaining_pct,
        new_reset_ts: curr.reset_ts,
    })
}

fn is_cycle_boundary(prev: &BucketSample, curr: &BucketSample) -> bool {
    if (curr.raw_remaining_pct - prev.raw_remaining_pct) >= DEFAULT_MIN_RESET_JUMP_RAW_PCT {
        return true;
    }
    if prev.disabled && !curr.disabled && curr.raw_remaining_pct > 0.0 {
        return true;
    }
    if let (Some(pr), Some(cr)) = (prev.reset_ts, curr.reset_ts) {
        if (cr - pr) > 120.0 {
            return true;
        }
    }
    false
}

pub fn detect_reset_cycles(samples: &[BucketSample]) -> Vec<Vec<BucketSample>> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut ordered = samples.to_vec();
    ordered.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    let mut cycles: Vec<Vec<BucketSample>> = vec![vec![ordered[0].clone()]];
    for curr in ordered.into_iter().skip(1) {
        let split = {
            let prev = cycles.last().unwrap().last().unwrap();
            is_cycle_boundary(prev, &curr)
        };
        if split {
            cycles.push(vec![curr]);
        } else {
            cycles.last_mut().unwrap().push(curr);
        }
    }
    cycles
}

fn ols_drop_rate_per_hour(samples: &[BucketSample]) -> (f64, f64) {
    if samples.len() < 2 {
        return (0.0, 0.0);
    }
    let t0 = samples[0].ts;
    let span = samples[samples.len() - 1].ts - t0;
    if span <= 0.0 {
        return (0.0, 0.0);
    }
    let n = samples.len() as f64;
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    for s in samples {
        sum_x += (s.ts - t0) / 3600.0;
        sum_y += s.raw_remaining_pct;
    }
    let mean_x = sum_x / n;
    let mean_y = sum_y / n;
    let mut denom = 0.0;
    let mut numer = 0.0;
    for s in samples {
        let dx = ((s.ts - t0) / 3600.0) - mean_x;
        let dy = s.raw_remaining_pct - mean_y;
        denom += dx * dx;
        numer += dx * dy;
    }
    if denom <= 1e-12 {
        return (0.0, span);
    }
    let slope = numer / denom;
    ((-slope).max(0.0), span)
}

pub fn estimate_burn_rate(
    samples: &[BucketSample],
    now_ts: f64,
    bucket_window: &str,
    scale_factor: f64,
    reset_ts: Option<f64>,
    disabled: bool,
) -> BurnRateEstimate {
    if disabled {
        return BurnRateEstimate {
            status: "disabled".to_string(),
            ..Default::default()
        };
    }

    let valid: Vec<BucketSample> = samples.iter().filter(|s| !s.disabled).cloned().collect();
    if valid.is_empty() {
        return BurnRateEstimate::default();
    }

    let cycles = detect_reset_cycles(&valid);
    let Some(cycle) = cycles.last() else {
        return BurnRateEstimate::default();
    };
    let latest = cycle.last().unwrap();
    if latest.raw_remaining_pct <= 0.0 {
        return BurnRateEstimate {
            status: "depleted".to_string(),
            sample_count: cycle.len(),
            span_seconds: latest.ts - cycle[0].ts,
            ..Default::default()
        };
    }
    if cycle.len() < 2 {
        return BurnRateEstimate {
            sample_count: cycle.len(),
            ..Default::default()
        };
    }

    let (primary_lookback, max_lookback) = if bucket_window == "5h" {
        (3600.0, 5.0 * 3600.0)
    } else {
        (24.0 * 3600.0, 7.0 * 24.0 * 3600.0)
    };

    let mut window_samples: Vec<BucketSample> = cycle
        .iter()
        .filter(|s| s.ts >= latest.ts - primary_lookback)
        .cloned()
        .collect();
    let distinct: BTreeSet<i64> = window_samples
        .iter()
        .map(|s| (s.raw_remaining_pct * 100.0).round() as i64)
        .collect();
    if distinct.len() < 2 {
        let expanded: Vec<BucketSample> = cycle
            .iter()
            .filter(|s| s.ts >= latest.ts - max_lookback)
            .cloned()
            .collect();
        if expanded.len() >= 2 {
            window_samples = expanded;
        }
    }

    if window_samples.len() < 2 {
        return BurnRateEstimate {
            sample_count: cycle.len(),
            ..Default::default()
        };
    }

    let (mut raw_rate, span) = ols_drop_rate_per_hour(&window_samples);
    if span < 120.0 {
        return BurnRateEstimate {
            sample_count: window_samples.len(),
            span_seconds: span,
            ..Default::default()
        };
    }

    if span < 600.0 && cycle.len() >= 2 {
        let (cycle_rate, cycle_span) = ols_drop_rate_per_hour(cycle);
        if cycle_span > span {
            let weight = span / 600.0;
            raw_rate = weight * raw_rate + (1.0 - weight) * cycle_rate;
        }
    }

    if raw_rate <= 1e-4 {
        return BurnRateEstimate {
            burn_rate_per_hour: 0.0,
            raw_burn_rate_per_hour: 0.0,
            eta_ts: None,
            seconds_until_empty: None,
            will_exhaust_before_reset: reset_ts.map(|_| false),
            status: "idle".to_string(),
            sample_count: window_samples.len(),
            span_seconds: span,
        };
    }

    let seconds_until_empty = (latest.raw_remaining_pct / raw_rate) * 3600.0;
    let eta_ts = latest.ts + seconds_until_empty;
    let remaining_from_now = (eta_ts - now_ts).max(0.0);
    let will_exhaust = reset_ts.map(|r| eta_ts < r);

    BurnRateEstimate {
        burn_rate_per_hour: raw_rate * scale_factor,
        raw_burn_rate_per_hour: raw_rate,
        eta_ts: Some(eta_ts),
        seconds_until_empty: Some(remaining_from_now),
        will_exhaust_before_reset: will_exhaust,
        status: "burning".to_string(),
        sample_count: window_samples.len(),
        span_seconds: span,
    }
}

fn rolling_window_sec(bucket_window: &str, range_key: &str) -> f64 {
    if bucket_window == "weekly" {
        return if range_key == "7d" || range_key == "all" {
            12.0 * 3600.0
        } else {
            4.0 * 3600.0
        };
    }
    match range_key {
        "1h" | "5h" => 1800.0,
        "24h" => 2.0 * 3600.0,
        _ => 6.0 * 3600.0,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_account_series(
    samples: &[BucketSample],
    account_colors: &HashMap<String, String>,
    account_scales: &HashMap<String, f64>,
    mode: &str,
    bucket_window: &str,
    range_key: &str,
    gap_threshold_sec: f64,
    active_account: Option<&str>,
    active_estimate: Option<&BurnRateEstimate>,
    horizon_ts: Option<f64>,
) -> Vec<AccountSeries> {
    if samples.is_empty() {
        return Vec::new();
    }

    let mut ordered = samples.to_vec();
    ordered.sort_by(|a, b| a.ts.total_cmp(&b.ts));

    let roll_sec = rolling_window_sec(bucket_window, range_key);
    let mut order_keys: Vec<String> = Vec::new();
    let mut by_account: BTreeMap<String, AccountSeries> = BTreeMap::new();
    let mut cycle_hist: HashMap<String, Vec<BucketSample>> = HashMap::new();
    let mut prev_global_account: Option<String> = None;

    for s in ordered {
        if s.disabled {
            prev_global_account = Some(s.account_email);
            continue;
        }
        let acct = s.account_email.clone();
        let eff_scale = account_scales
            .get(&acct)
            .copied()
            .unwrap_or(if s.scale_factor > 0.0 {
                s.scale_factor
            } else {
                1.0
            });
        let scaled_pct = s.raw_remaining_pct * eff_scale;

        if !by_account.contains_key(&acct) {
            order_keys.push(acct.clone());
            by_account.insert(
                acct.clone(),
                AccountSeries {
                    account_email: acct.clone(),
                    color_hex: account_colors
                        .get(&acct)
                        .cloned()
                        .unwrap_or_else(|| "#5B8DEF".to_string()),
                    scale_factor: eff_scale,
                    segments: Vec::new(),
                    reset_markers: Vec::new(),
                    projection: Vec::new(),
                },
            );
        }
        let series = by_account.get_mut(&acct).unwrap();
        if eff_scale > series.scale_factor {
            series.scale_factor = eff_scale;
        }

        let hist = cycle_hist.entry(acct.clone()).or_default();
        let mut reset_boundary = false;
        if let Some(last_h) = hist.last() {
            if is_cycle_boundary(last_h, &s) {
                reset_boundary = true;
                series.reset_markers.push(s.ts);
                hist.clear();
            }
        }
        hist.push(s.clone());

        let sub: Vec<BucketSample> = hist
            .iter()
            .filter(|p| p.ts >= s.ts - roll_sec)
            .cloned()
            .collect();
        let burn_rate = if sub.len() >= 2 {
            let (raw_r, span) = ols_drop_rate_per_hour(&sub);
            if span >= 60.0 {
                raw_r * eff_scale
            } else {
                0.0
            }
        } else {
            0.0
        };

        let val = if mode == "burn_rate" {
            burn_rate
        } else {
            scaled_pct
        };
        let pt = SeriesPoint {
            ts: s.ts,
            value: val,
            raw_pct: s.raw_remaining_pct,
            scaled_pct,
            burn_rate_per_hour: Some(burn_rate),
            reset_ts: s.reset_ts,
            scale_factor: eff_scale,
        };

        let switched = prev_global_account
            .as_deref()
            .is_some_and(|p| p != acct.as_str());
        let gap = series
            .segments
            .last()
            .and_then(|seg| seg.last())
            .is_some_and(|last_pt| s.ts - last_pt.ts > gap_threshold_sec);
        let should_split = series.segments.is_empty()
            || switched
            || gap
            || (mode == "remaining" && reset_boundary);

        if should_split {
            series.segments.push(vec![pt]);
        } else {
            series.segments.last_mut().unwrap().push(pt);
        }

        prev_global_account = Some(acct);
    }

    if mode == "remaining" {
        if let (Some(active), Some(est)) = (active_account, active_estimate) {
            if est.status == "burning" {
                if let (Some(eta_ts), Some(series)) = (est.eta_ts, by_account.get_mut(active)) {
                    if let Some(last_pt) = series.segments.last().and_then(|seg| seg.last()) {
                        let mut end_ts = eta_ts;
                        let mut end_val = 0.0;
                        if let Some(hz) = horizon_ts {
                            if end_ts > hz && end_ts > last_pt.ts {
                                let ratio = ((hz - last_pt.ts) / (end_ts - last_pt.ts)).clamp(0.0, 1.0);
                                end_val = last_pt.scaled_pct * (1.0 - ratio);
                                end_ts = hz;
                            }
                        }
                        if end_ts > last_pt.ts {
                            series.projection = vec![(last_pt.ts, last_pt.scaled_pct), (end_ts, end_val)];
                        }
                    }
                }
            }
        }
    }

    order_keys
        .into_iter()
        .filter_map(|k| by_account.remove(&k))
        .collect()
}

fn pair_weekly_and_5h(
    weekly_samples: &[BucketSample],
    five_hour_samples: &[BucketSample],
    account_email: &str,
    max_dt_sec: f64,
) -> Vec<(BucketSample, BucketSample)> {
    let mut w_list: Vec<&BucketSample> = weekly_samples
        .iter()
        .filter(|s| s.account_email == account_email && !s.disabled)
        .collect();
    w_list.sort_by(|a, b| a.ts.total_cmp(&b.ts));

    let mut f_list: Vec<&BucketSample> = five_hour_samples
        .iter()
        .filter(|s| s.account_email == account_email && !s.disabled)
        .collect();
    f_list.sort_by(|a, b| a.ts.total_cmp(&b.ts));

    let mut pairs = Vec::new();
    let mut wi = 0usize;
    let wn = w_list.len();
    for f in f_list {
        while wi + 1 < wn && (w_list[wi + 1].ts - f.ts).abs() <= (w_list[wi].ts - f.ts).abs() {
            wi += 1;
        }
        if wi < wn && (w_list[wi].ts - f.ts).abs() <= max_dt_sec {
            pairs.push((w_list[wi].clone(), f.clone()));
        }
    }
    pairs
}

pub fn estimate_5h_to_weekly_ratio(
    weekly_samples: &[BucketSample],
    five_hour_samples: &[BucketSample],
    account_email: Option<&str>,
    default_ratio: f64,
) -> f64 {
    let accounts: Vec<String> = if let Some(email) = account_email {
        vec![email.to_string()]
    } else {
        let w_set: BTreeSet<&str> = weekly_samples
            .iter()
            .map(|s| s.account_email.as_str())
            .collect();
        let f_set: BTreeSet<&str> = five_hour_samples
            .iter()
            .map(|s| s.account_email.as_str())
            .collect();
        w_set
            .intersection(&f_set)
            .map(|s| (*s).to_string())
            .collect()
    };

    let mut total_dw = 0.0;
    let mut total_d5 = 0.0;
    for acct in accounts {
        let pairs = pair_weekly_and_5h(weekly_samples, five_hour_samples, &acct, 30.0);
        if pairs.len() < 2 {
            continue;
        }
        let f_by_ts: Vec<(f64, &BucketSample)> = pairs.iter().map(|(w, f)| (f.ts, w)).collect();
        let f_only: Vec<BucketSample> = pairs.iter().map(|(_, f)| f.clone()).collect();
        let cycles = detect_reset_cycles(&f_only);
        for cyc in cycles {
            if cyc.len() < 2 {
                continue;
            }
            let f_start = cyc.first().unwrap();
            let f_end = cyc.last().unwrap();
            let w_start = f_by_ts
                .iter()
                .find(|(t, _)| (*t - f_start.ts).abs() < 1e-6)
                .map(|(_, w)| *w);
            let w_end = f_by_ts
                .iter()
                .find(|(t, _)| (*t - f_end.ts).abs() < 1e-6)
                .map(|(_, w)| *w);
            if let (Some(ws), Some(we)) = (w_start, w_end) {
                let d5 = f_start.raw_remaining_pct - f_end.raw_remaining_pct;
                let dw = ws.raw_remaining_pct - we.raw_remaining_pct;
                if d5 >= 5.0 && dw >= 1.0 {
                    total_d5 += d5;
                    total_dw += dw;
                }
            }
        }
    }

    if total_d5 >= 5.0 && total_dw >= 1.0 {
        (total_dw / total_d5).clamp(0.05, 1.0)
    } else {
        default_ratio
    }
}

pub fn build_five_hour_bands(
    weekly_samples: &[BucketSample],
    five_hour_samples: &[BucketSample],
    active_account: Option<&str>,
    scale_factor: f64,
    t_min: f64,
    t_max: f64,
) -> Vec<FiveHourBandSegment> {
    let Some(acct) = active_account else {
        return Vec::new();
    };
    let pairs = pair_weekly_and_5h(weekly_samples, five_hour_samples, acct, 30.0);
    if pairs.is_empty() {
        return Vec::new();
    }

    let ratio = estimate_5h_to_weekly_ratio(
        weekly_samples,
        five_hour_samples,
        Some(acct),
        DEFAULT_5H_TO_WEEKLY_RATIO,
    );
    let max_pct = 100.0 * scale_factor;
    let k = ratio * scale_factor;

    let f_to_w: Vec<(f64, &BucketSample)> = pairs.iter().map(|(w, f)| (f.ts, w)).collect();
    let f_only: Vec<BucketSample> = pairs.iter().map(|(_, f)| f.clone()).collect();
    let cycles = detect_reset_cycles(&f_only);
    let mut bands = Vec::new();

    for (ci, cyc) in cycles.iter().enumerate() {
        let is_current = ci == cycles.len() - 1;
        let anchor_f = cyc.last().unwrap();
        let Some((_, anchor_w)) = f_to_w
            .iter()
            .find(|(t, _)| (*t - anchor_f.ts).abs() < 1e-6)
        else {
            continue;
        };

        let w_scaled = anchor_w.raw_remaining_pct * scale_factor;
        let floor_pct = (w_scaled - k * anchor_f.raw_remaining_pct).max(0.0);
        let ceil_pct = (floor_pct + k * 100.0).min(max_pct);

        let t_start = t_min.max(cyc[0].ts);
        let mut t_end = if is_current {
            t_max
        } else {
            t_max.min(anchor_f.ts)
        };
        if t_end <= t_min || t_start >= t_max {
            continue;
        }
        if t_end <= t_start {
            t_end = t_max.min(t_start + (60.0_f64).max((t_max - t_min) * 0.015));
        }

        bands.push(FiveHourBandSegment {
            t_start,
            t_end,
            ceil_scaled_pct: ceil_pct,
            floor_scaled_pct: floor_pct,
            raw_5h_remaining: anchor_f.raw_remaining_pct,
            is_current,
            account_email: acct.to_string(),
        });
    }

    bands
}

/// Historical average active 5-hour burn rate derived from active working stretches.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveBurnStats {
    pub avg_raw_pct_per_hour: f64,
    pub total_active_hours: f64,
    pub session_count: usize,
}

/// Compute average active raw %/hour across contiguous active stretches in 5h samples.
///
/// Ignores idle gaps (>20 min without drop) and splits cleanly across reset boundaries.
/// Returns None if accumulated active time < 0.25h or total drop < 5.0%.
pub fn compute_active_burn_stats(samples: &[BucketSample]) -> Option<ActiveBurnStats> {
    let valid: Vec<BucketSample> = samples.iter().filter(|s| !s.disabled).cloned().collect();
    if valid.len() < 2 {
        return None;
    }

    let cycles = detect_reset_cycles(&valid);
    let mut tot_dp = 0.0_f64;
    let mut tot_hr = 0.0_f64;
    let mut sessions = 0usize;

    for cyc in cycles {
        if cyc.len() < 2 {
            continue;
        }
        let mut cur_start: Option<(f64, f64)> = None;
        let mut cur_end: Option<(f64, f64)> = None;
        let mut prev_ts = cyc[0].ts;
        let mut prev_p = cyc[0].raw_remaining_pct;

        let mut flush = |start: &mut Option<(f64, f64)>, end: &mut Option<(f64, f64)>| {
            if let (Some((t0, p0)), Some((t1, p1))) = (*start, *end) {
                let dur_h = (t1 - t0) / 3600.0;
                let dp = p0 - p1;
                if dur_h >= 0.08 && dp >= 2.0 {
                    tot_dp += dp;
                    tot_hr += dur_h;
                    sessions += 1;
                }
            }
            *start = None;
            *end = None;
        };

        for s in cyc.iter().skip(1) {
            let dt = s.ts - prev_ts;
            let dp = prev_p - s.raw_remaining_pct;
            if dp > 0.0 && dt <= 1800.0 {
                match cur_end {
                    None => {
                        cur_start = Some((prev_ts, prev_p));
                        cur_end = Some((s.ts, s.raw_remaining_pct));
                    }
                    Some((end_ts, _)) if (s.ts - end_ts) <= 1200.0 => {
                        cur_end = Some((s.ts, s.raw_remaining_pct));
                    }
                    Some(_) => {
                        flush(&mut cur_start, &mut cur_end);
                        cur_start = Some((prev_ts, prev_p));
                        cur_end = Some((s.ts, s.raw_remaining_pct));
                    }
                }
            } else if dp < -2.0 {
                flush(&mut cur_start, &mut cur_end);
            }
            prev_ts = s.ts;
            prev_p = s.raw_remaining_pct;
        }
        flush(&mut cur_start, &mut cur_end);
    }

    if tot_hr < 0.25 || tot_dp < 5.0 {
        return None;
    }

    Some(ActiveBurnStats {
        avg_raw_pct_per_hour: (tot_dp / tot_hr).clamp(2.0, 200.0),
        total_active_hours: tot_hr,
        session_count: sessions,
    })
}
