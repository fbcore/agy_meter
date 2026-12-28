//! Background polling controller coordinating ACP client, watcher, SQLite, and UI.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use crate::analytics::burn_rate::{
    build_account_series, build_five_hour_bands, compute_active_burn_stats, detect_reset_event,
    detect_usable_recovery, estimate_burn_rate, ActiveBurnStats, DEFAULT_EARLY_RESET_TOLERANCE_SEC,
    DEFAULT_MIN_RESET_JUMP_RAW_PCT,
};
use crate::autostart::sync_windows_autostart_if_enabled;
use crate::cli::account_watcher::{query_cli_login_email, AccountWatcher};
use crate::cli::acp_client::{
    fetch_usage_json_once, run_account_switch_flow, PersistentAcpClient,
};
use crate::cli::warmup_manager::{
    compute_reset_optimization_plan, process_poll_warmups, run_warmup_for_group,
    ResetOptimizationPlan,
};
use crate::config::{AppConfig, GROUP_CLAUDE, GROUP_GEMINI};
use crate::i18n::{format_absolute_time, format_duration_loc, set_language, tr, tr_fmt};
use crate::notify::show_notification;
use crate::storage::db::UsageDatabase;
use crate::storage::models::{
    now_unix_secs, short_account_label, AccountInfo, AccountSeries, BucketSample,
    BurnRateEstimate, FiveHourBandSegment, ResetEvent, UsageSnapshot, UsableRecoveryEvent,
    WarmupRecord,
};
use crate::ui::tray::TrayHandle;

#[derive(Debug, Clone)]
pub struct ViewSnapshot {
    pub account: AccountInfo,
    pub snapshot: Option<UsageSnapshot>,
    pub est_5h: BurnRateEstimate,
    pub est_weekly: BurnRateEstimate,
    pub series: Vec<AccountSeries>,
    pub five_hour_bands: Vec<FiveHourBandSegment>,
    pub reset_events: Vec<ResetEvent>,
    pub early_reset_total: i64,
    pub latest_early_reset: Option<ResetEvent>,
    pub last_warmup: Option<WarmupRecord>,
    pub burn_stats_by_group: BTreeMap<String, Option<ActiveBurnStats>>,
    pub optimization_plan: Option<ResetOptimizationPlan>,
    pub t_min: f64,
    pub t_max: f64,
    pub acp_pid: Option<u32>,
    pub connected: bool,
    pub status_text: String,
    pub now_ts: f64,
}

#[derive(Debug)]
pub enum BackendCmd {
    Poll {
        force_account_check: bool,
        use_json: bool,
    },
    SwitchAccount,
    ManualWarmup(String),
    ReloadConfig(AppConfig),
    RefreshView,
    Shutdown,
}

#[derive(Debug)]
pub enum UiUpdate {
    ViewState(Box<ViewSnapshot>),
    LoggedOut {
        message: String,
    },
    Switching {
        account_email: String,
        cached_view: Option<Box<ViewSnapshot>>,
    },
    StatusMessage {
        connected: bool,
        acp_pid: Option<u32>,
        text: String,
    },
    UsableRecoveryBanner(String),
    Toast {
        title: String,
        body: String,
    },
}

fn range_seconds(key: &str) -> Option<f64> {
    match key {
        "1h" => Some(3600.0),
        "5h" => Some(5.0 * 3600.0),
        "24h" => Some(24.0 * 3600.0),
        "7d" => Some(7.0 * 24.0 * 3600.0),
        _ => None,
    }
}

fn compute_group_burn_stats(
    db: &UsageDatabase,
    account_email: &str,
    now_ts: f64,
) -> BTreeMap<String, Option<ActiveBurnStats>> {
    let since_ts = now_ts - 14.0 * 24.0 * 3600.0;
    let mut map = BTreeMap::new();
    for g in [GROUP_GEMINI, GROUP_CLAUDE] {
        let samples = db.get_recent_samples_for_bucket(account_email, g, "5h", since_ts);
        map.insert(g.to_string(), compute_active_burn_stats(&samples));
    }
    map
}

fn format_scaled_pct(raw_pct: f64, scale_factor: f64) -> String {
    let val = raw_pct * scale_factor;
    if (val - val.round()).abs() < 0.05 {
        format!("{}%", val.round() as i64)
    } else {
        format!("{val:.1}%")
    }
}

pub fn format_tray_status_from_view(
    vs: &ViewSnapshot,
    selected_group: &str,
) -> (Option<f64>, String, String, bool) {
    let scale = vs.account.effective_scale();
    let b5 = vs
        .snapshot
        .as_ref()
        .and_then(|s| s.find_bucket(selected_group, "5h"));
    let bw = vs
        .snapshot
        .as_ref()
        .and_then(|s| s.find_bucket(selected_group, "weekly"));
    let raw5 = b5.map(|b| b.raw_remaining_pct);
    let dis5 = b5.is_some_and(|b| b.disabled);
    let t5 = if dis5 {
        tr("disabled").to_string()
    } else {
        raw5.map(|p| format_scaled_pct(p, scale))
            .unwrap_or_else(|| "—".to_string())
    };
    let tw = match bw {
        Some(b) if b.disabled => tr("disabled").to_string(),
        Some(b) => format_scaled_pct(b.raw_remaining_pct, scale),
        None => "—".to_string(),
    };
    let mut tooltip = format!(
        "agy_meter · {} ({})\n{}: {t5} | {}: {tw}",
        vs.account.email,
        vs.account.tier_display(),
        tr("window_5h"),
        tr("window_weekly"),
    );
    if let Some(b) = b5 {
        if !b.disabled {
            if let Some(rt) = b.reset_ts {
                tooltip.push_str(&format!(
                    "\n5h: {}",
                    format_absolute_time(rt, vs.now_ts, true, None)
                ));
            }
        }
    }
    (raw5, vs.account.color_hex.clone(), tooltip, dis5)
}

pub fn build_view_snapshot(
    db: &UsageDatabase,
    config: &AppConfig,
    acct: &AccountInfo,
    latest_snapshot: Option<&UsageSnapshot>,
    acp_pid: Option<u32>,
    connected: bool,
    status_text: &str,
) -> ViewSnapshot {
    let fresh_acct = db.get_account(&acct.email).unwrap_or_else(|| acct.clone());
    let snap = latest_snapshot
        .cloned()
        .or_else(|| db.get_latest_snapshot_for_account(&fresh_acct.email));
    let now_ts = now_unix_secs();
    let scale = fresh_acct.effective_scale();
    let sel_group = config.selected_group.as_str();

    let b5 = snap.as_ref().and_then(|s| s.find_bucket(sel_group, "5h"));
    let bw = snap
        .as_ref()
        .and_then(|s| s.find_bucket(sel_group, "weekly"));

    let s5_hist = db.get_recent_samples_for_bucket(
        &fresh_acct.email,
        sel_group,
        "5h",
        now_ts - 6.0 * 3600.0,
    );
    let sw_hist = db.get_recent_samples_for_bucket(
        &fresh_acct.email,
        sel_group,
        "weekly",
        now_ts - 7.0 * 24.0 * 3600.0,
    );

    let est_5h = estimate_burn_rate(
        &s5_hist,
        now_ts,
        "5h",
        scale,
        b5.and_then(|b| b.reset_ts),
        b5.is_some_and(|b| b.disabled),
    );
    let est_weekly = estimate_burn_rate(
        &sw_hist,
        now_ts,
        "weekly",
        scale,
        bw.and_then(|b| b.reset_ts),
        bw.is_some_and(|b| b.disabled),
    );

    let range_sec = range_seconds(&config.chart_range);
    let since_ts = range_sec.map(|sec| now_ts - sec);
    let weekly_samples = db.get_samples_in_range(sel_group, "weekly", since_ts, None);
    let five_hour_samples = db.get_samples_in_range(sel_group, "5h", since_ts, None);

    let t_min = since_ts
        .or_else(|| weekly_samples.first().map(|s| s.ts))
        .unwrap_or(now_ts - 3600.0);
    let mut t_max = now_ts.max(t_min + 300.0);
    let mut horizon_ts = t_max;

    if config.chart_mode == "remaining" && est_weekly.status == "burning" {
        if let Some(eta_ts) = est_weekly.eta_ts {
            let pad_span = ((t_max - t_min) * 0.22).min((eta_ts - now_ts).max(0.0));
            if pad_span > 60.0 {
                t_max = now_ts + pad_span;
                horizon_ts = t_max;
            }
        }
    }

    let accounts = db.list_accounts();
    let color_map: HashMap<String, String> = accounts
        .iter()
        .map(|a| (a.email.clone(), a.color_hex.clone()))
        .collect();
    let scale_map: HashMap<String, f64> = accounts
        .iter()
        .map(|a| (a.email.clone(), a.effective_scale()))
        .collect();
    let gap_thr = (300.0_f64).max(config.poll_interval_sec as f64 * 3.5);

    let series = build_account_series(
        &weekly_samples,
        &color_map,
        &scale_map,
        &config.chart_mode,
        "weekly",
        &config.chart_range,
        gap_thr,
        Some(&fresh_acct.email),
        Some(&est_weekly),
        Some(horizon_ts),
    );

    let ratio_weekly = db.get_samples_in_range(
        sel_group,
        "weekly",
        Some(now_ts - 7.0 * 24.0 * 3600.0),
        None,
    );
    let ratio_5h = db.get_samples_in_range(
        sel_group,
        "5h",
        Some(now_ts - 7.0 * 24.0 * 3600.0),
        None,
    );
    let five_hour_bands = build_five_hour_bands(
        if !ratio_weekly.is_empty() {
            &ratio_weekly
        } else {
            &weekly_samples
        },
        if !ratio_5h.is_empty() {
            &ratio_5h
        } else {
            &five_hour_samples
        },
        Some(&fresh_acct.email),
        scale,
        t_min,
        t_max,
    );

    let chart_resets = db.list_reset_events(Some(t_min), None, Some(sel_group), None, false, 200);
    let early_total = db.count_early_resets(None, None);
    let latest_early = db
        .list_reset_events(None, None, None, None, true, 1)
        .into_iter()
        .next();
    let last_warmup = db.get_last_warmup_event(&fresh_acct.email, sel_group);
    let burn_stats_by_group = compute_group_burn_stats(db, &fresh_acct.email, now_ts);
    let sel_stats = burn_stats_by_group.get(sel_group).cloned().flatten();
    let optimization_plan = Some(compute_reset_optimization_plan(
        config,
        now_ts,
        sel_stats,
        b5.and_then(|b| b.reset_ts),
    ));

    ViewSnapshot {
        account: fresh_acct,
        snapshot: snap,
        est_5h,
        est_weekly,
        series,
        five_hour_bands,
        reset_events: chart_resets,
        early_reset_total: early_total,
        latest_early_reset: latest_early,
        last_warmup,
        burn_stats_by_group,
        optimization_plan,
        t_min,
        t_max,
        acp_pid,
        connected,
        status_text: status_text.to_string(),
        now_ts,
    }
}

struct ControllerState {
    config: AppConfig,
    db: Arc<UsageDatabase>,
    acp: PersistentAcpClient,
    watcher: AccountWatcher,
    active_account: Option<AccountInfo>,
    latest_snapshot: Option<UsageSnapshot>,
    connected: bool,
    logged_out: bool,
    status_text: String,
    ui_tx: Sender<UiUpdate>,
    tray: Option<TrayHandle>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl ControllerState {
    fn update_tray_from_view(&self, vs: &ViewSnapshot) {
        if let Some(ref tray) = self.tray {
            let (raw5, color, tooltip, dis5) =
                format_tray_status_from_view(vs, &self.config.selected_group);
            tray.update_status(raw5, &color, &tooltip, dis5);
        }
    }

    fn emit(&self, update: UiUpdate) {
        if let UiUpdate::Toast { ref title, ref body } = update {
            show_notification(title, body);
        }
        let _ = self.ui_tx.send(update);
        (self.repaint)();
    }

    fn emit_view(&mut self) {
        if self.logged_out {
            return;
        }
        let Some(acct) = self.active_account.clone() else {
            return;
        };
        let pid = self.acp.pid();
        let vs = build_view_snapshot(
            &self.db,
            &self.config,
            &acct,
            self.latest_snapshot.as_ref(),
            pid,
            self.connected,
            &self.status_text,
        );
        self.active_account = Some(vs.account.clone());
        self.update_tray_from_view(&vs);
        self.emit(UiUpdate::ViewState(Box::new(vs)));
    }

    fn emit_switching(&mut self, new_email: &str) {
        self.logged_out = false;
        self.connected = false;
        let short = short_account_label(new_email);
        let msg = tr_fmt("acp_switching_external", &[("account", &short)]);
        self.status_text = msg.clone();
        let cached_view = if let Some(acct) = self.db.get_account(new_email) {
            let snap = self.db.get_latest_snapshot_for_account(new_email);
            self.active_account = Some(acct.clone());
            self.latest_snapshot = snap.clone();
            Some(Box::new(build_view_snapshot(
                &self.db,
                &self.config,
                &acct,
                snap.as_ref(),
                self.acp.pid(),
                false,
                &msg,
            )))
        } else {
            self.latest_snapshot = None;
            None
        };
        if let Some(ref vs) = cached_view {
            self.update_tray_from_view(vs);
        } else if let Some(ref tray) = self.tray {
            tray.update_status(None, "#5B8DEF", &format!("agy_meter — {msg}"), true);
        }
        self.emit(UiUpdate::Switching {
            account_email: new_email.to_string(),
            cached_view,
        });
    }

    fn emit_logged_out(&mut self) {
        self.connected = false;
        self.logged_out = true;
        let msg = tr("login_required").to_string();
        self.status_text = msg.clone();
        if let Some(ref tray) = self.tray {
            tray.update_status(None, "#D15B5B", &format!("agy_meter — {msg}"), true);
        }
        self.emit(UiUpdate::LoggedOut { message: msg });
    }

    fn emit_error(&mut self, msg: String) {
        self.connected = false;
        self.status_text = tr_fmt("acp_error", &[("msg", &msg)]);
        let pid = self.acp.pid();
        self.emit(UiUpdate::StatusMessage {
            connected: false,
            acp_pid: pid,
            text: self.status_text.clone(),
        });
    }

    fn emit_warmup_toast(&self, rec: &WarmupRecord) {
        let title = if rec.status == "success" {
            tr("notif_warmup_ok")
        } else {
            tr("notif_warmup_err")
        };
        let detail = if rec.detail.is_empty() {
            rec.status.as_str()
        } else {
            rec.detail.as_str()
        };
        self.emit(UiUpdate::Toast {
            title: title.to_string(),
            body: format!("{} ({}): {detail}", rec.model_group, rec.model_used),
        });
    }

    fn run_poll(&mut self, force_account_check: bool, use_json: bool, is_initial: bool) {
        let pid = self.acp.pid();
        self.emit(UiUpdate::StatusMessage {
            connected: self.connected,
            acp_pid: pid,
            text: tr("acp_polling").to_string(),
        });

        let now_ts = now_unix_secs();
        let old_email = self.watcher.current_email.clone();

        let acct = if is_initial {
            let (lw, sess_mtime) = self.watcher.peek_metadata();
            if cfg!(windows) && lw.is_none() {
                self.watcher.seed(None);
                self.acp.close();
                self.emit_logged_out();
                return;
            }

            // Fast boot: skip cold `agy login --status` spawn; start ACP directly and read email from log.
            let seed_acct = self.active_account.clone();
            let saved_sid = seed_acct
                .as_ref()
                .and_then(|a| a.meter_session_id.as_deref());
            let mut meta = match self.acp.ensure_started(saved_sid) {
                Ok(m) => m,
                Err(err) => {
                    self.emit_error(err);
                    return;
                }
            };
            let active_email = meta.email.clone().or_else(query_cli_login_email);
            let Some(active_email) = active_email else {
                self.watcher.seed(None);
                self.acp.close();
                self.emit_logged_out();
                return;
            };

            let acct_existing = self.db.get_account(&active_email);
            let mut meter_sid = meta.session_id.clone();
            if seed_acct
                .as_ref()
                .is_some_and(|s| s.email != active_email)
            {
                self.emit_switching(&active_email);
                let target_sid = acct_existing
                    .as_ref()
                    .and_then(|a| a.meter_session_id.as_deref());
                if target_sid != Some(meta.session_id.as_str()) {
                    if let Ok(switched) = self.acp.switch_meter_session(target_sid) {
                        meta = switched;
                        meter_sid = meta.session_id.clone();
                    } else if let Some(tsid) = target_sid {
                        meter_sid = tsid.to_string();
                    }
                }
            }

            self.watcher.seed(Some(active_email.clone()));
            self.watcher.sync_metadata_after_self_op(sess_mtime);

            match self.db.upsert_account(
                &active_email,
                meta.tier_id.as_deref(),
                meta.tier_name.as_deref(),
                Some(&meter_sid),
                None,
                None,
                Some(now_ts),
            ) {
                Ok(a) => a,
                Err(e) => {
                    self.emit_error(e.to_string());
                    return;
                }
            }
        } else {
            let sess_before = self.watcher.peek_metadata().1;
            let (changed, active_opt, _spawned) =
                self.watcher.check_for_change(force_account_check);
            let Some(mut active_email) = active_opt else {
                if self.acp.is_running() {
                    self.acp.close();
                }
                self.emit_logged_out();
                return;
            };
            if changed {
                self.emit_switching(&active_email);
                self.acp.restart();
                self.emit(UiUpdate::Toast {
                    title: tr("notif_switch_title").to_string(),
                    body: tr_fmt("notif_switch_body", &[("email", &active_email)]),
                });
            }

            let acct_existing = self.db.get_account(&active_email);
            let saved_sid = acct_existing
                .as_ref()
                .and_then(|a| a.meter_session_id.as_deref());

            if use_json && acct_existing.is_some() {
                match self
                    .db
                    .upsert_account(&active_email, None, None, None, None, None, Some(now_ts))
                {
                    Ok(a) => a,
                    Err(e) => {
                        self.emit_error(e.to_string());
                        return;
                    }
                }
            } else {
                let was_running = self.acp.is_running();
                let mut meta = match self.acp.ensure_started(saved_sid) {
                    Ok(m) => m,
                    Err(err) => {
                        self.emit_error(err);
                        return;
                    }
                };
                if let Some(meta_email) = meta.email.clone() {
                    if meta_email != active_email {
                        if was_running {
                            self.emit_switching(&meta_email);
                            self.acp.restart();
                            let target_ex = self.db.get_account(&meta_email);
                            let target_sid = target_ex
                                .as_ref()
                                .and_then(|a| a.meter_session_id.as_deref());
                            if let Ok(new_meta) = self.acp.ensure_started(target_sid) {
                                meta = new_meta;
                            }
                            active_email = meta.email.clone().unwrap_or(meta_email);
                            self.watcher.seed(Some(active_email.clone()));
                            self.emit(UiUpdate::Toast {
                                title: tr("notif_switch_title").to_string(),
                                body: tr_fmt("notif_switch_body", &[("email", &active_email)]),
                            });
                        } else {
                            active_email = meta_email;
                            self.watcher.seed(Some(active_email.clone()));
                            if old_email.as_deref() != Some(active_email.as_str()) {
                                self.emit_switching(&active_email);
                                self.emit(UiUpdate::Toast {
                                    title: tr("notif_switch_title").to_string(),
                                    body: tr_fmt("notif_switch_body", &[("email", &active_email)]),
                                });
                            }
                        }
                    }
                }
                self.watcher.sync_metadata_after_self_op(sess_before);
                match self.db.upsert_account(
                    &active_email,
                    meta.tier_id.as_deref(),
                    meta.tier_name.as_deref(),
                    Some(&meta.session_id),
                    None,
                    None,
                    Some(now_ts),
                ) {
                    Ok(a) => a,
                    Err(e) => {
                        self.emit_error(e.to_string());
                        return;
                    }
                }
            }
        };

        let mut prev_samples: BTreeMap<(String, String), Option<BucketSample>> = BTreeMap::new();
        let mut prev_5h_resets: BTreeMap<String, Option<f64>> = BTreeMap::new();
        for g in [GROUP_GEMINI, GROUP_CLAUDE] {
            let s5 = self.db.get_latest_sample_for_bucket(&acct.email, g, "5h");
            let sw = self
                .db
                .get_latest_sample_for_bucket(&acct.email, g, "weekly");
            prev_5h_resets.insert(g.to_string(), s5.as_ref().and_then(|s| s.reset_ts));
            prev_samples.insert((g.to_string(), "5h".to_string()), s5);
            prev_samples.insert((g.to_string(), "weekly".to_string()), sw);
        }

        let (readings, source) = if use_json {
            match fetch_usage_json_once() {
                Ok(r) => (r, "json"),
                Err(e) => {
                    self.emit_error(e);
                    return;
                }
            }
        } else {
            match self.acp.fetch_usage(acct.meter_session_id.as_deref()) {
                Ok(r) => (r, "acp"),
                Err(e) => {
                    self.emit_error(e);
                    return;
                }
            }
        };

        let scale = acct.effective_scale();
        let snapshot = UsageSnapshot {
            ts: now_ts,
            account_email: acct.email.clone(),
            tier_id: acct.tier_id.clone(),
            tier_name: acct.tier_name.clone(),
            scale_factor: scale,
            buckets: readings.clone(),
            source: source.to_string(),
        };

        let mut detected_resets: Vec<ResetEvent> = Vec::new();
        let mut recoveries_by_group: BTreeMap<String, Vec<UsableRecoveryEvent>> = BTreeMap::new();
        for b in &readings {
            let key = (b.model_group.clone(), b.bucket_window.clone());
            let prev_s = prev_samples.get(&key).and_then(|o| o.as_ref());
            let curr_s = BucketSample {
                id: None,
                ts: now_ts,
                account_email: acct.email.clone(),
                model_group: b.model_group.clone(),
                bucket_window: b.bucket_window.clone(),
                raw_remaining_pct: b.raw_remaining_pct,
                scale_factor: scale,
                scaled_remaining_pct: b.raw_remaining_pct * scale,
                reset_ts: b.reset_ts,
                disabled: b.disabled,
                source: source.to_string(),
            };
            if let Some(mut ev) = detect_reset_event(
                prev_s,
                &curr_s,
                DEFAULT_EARLY_RESET_TOLERANCE_SEC,
                DEFAULT_MIN_RESET_JUMP_RAW_PCT,
            ) {
                ev.id = self.db.record_reset_event(&ev).ok();
                if ev.kind == "early_reset" {
                    let win_lbl = if ev.bucket_window == "weekly" {
                        tr("window_weekly")
                    } else {
                        tr("window_5h")
                    };
                    let prev_p = format_scaled_pct(ev.prev_raw_pct, ev.scale_factor);
                    let curr_p = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor);
                    let early_s = format_duration_loc(ev.early_by_sec, None);
                    self.emit(UiUpdate::Toast {
                        title: tr("notif_early_title").to_string(),
                        body: tr_fmt(
                            "notif_early_body",
                            &[
                                ("group", &ev.model_group),
                                ("win", win_lbl),
                                ("prev", &prev_p),
                                ("curr", &curr_p),
                                ("delta", &early_s),
                            ],
                        ),
                    });
                }
                detected_resets.push(ev);
            }
            if let Some(rec_ev) = detect_usable_recovery(prev_s, &curr_s) {
                recoveries_by_group
                    .entry(rec_ev.model_group.clone())
                    .or_default()
                    .push(rec_ev);
            }
        }

        if self.config.notify_on_usable_recovery {
            for (group, events) in recoveries_by_group {
                let g_short = if group.starts_with("Gemini") {
                    tr("group_gemini")
                } else {
                    tr("group_claude")
                };
                let ev_w = events.iter().find(|e| e.bucket_window == "weekly");
                let ev_5 = events.iter().find(|e| e.bucket_window == "5h");
                let (body, banner) = if let (Some(w), Some(f)) = (ev_w, ev_5) {
                    let ws = format_scaled_pct(w.curr_raw_pct, w.scale_factor);
                    let fs = format_scaled_pct(f.curr_raw_pct, f.scale_factor);
                    (
                        tr_fmt("notif_usable_both", &[("w", &ws), ("f", &fs)]),
                        tr_fmt(
                            "usable_banner_both",
                            &[("group", g_short), ("w", &ws), ("f", &fs)],
                        ),
                    )
                } else {
                    let ev = &events[0];
                    let win_lbl = if ev.bucket_window == "weekly" {
                        tr("window_weekly")
                    } else {
                        tr("window_5h")
                    };
                    let cs = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor);
                    (
                        tr_fmt("notif_usable_one", &[("win", win_lbl), ("c", &cs)]),
                        tr_fmt(
                            "usable_banner_one",
                            &[("group", g_short), ("win", win_lbl), ("c", &cs)],
                        ),
                    )
                };
                self.emit(UiUpdate::UsableRecoveryBanner(banner));
                self.emit(UiUpdate::Toast {
                    title: tr_fmt("notif_usable_title", &[("group", g_short)]),
                    body,
                });
            }
        }

        let _ = self.db.save_snapshot(&snapshot);

        if !use_json {
            let burn_stats_by_group = compute_group_burn_stats(&self.db, &acct.email, now_ts);
            let warmups = process_poll_warmups(
                &self.db,
                &mut self.acp,
                &acct.email,
                &readings,
                &prev_5h_resets,
                &detected_resets,
                &self.config,
                &burn_stats_by_group,
                now_ts,
            );
            for rec in warmups {
                self.emit_warmup_toast(&rec);
            }
        }

        self.logged_out = false;
        self.active_account = Some(acct);
        self.latest_snapshot = Some(snapshot);
        self.connected = true;
        let pid_s = self
            .acp
            .pid()
            .map(|p| p.to_string())
            .unwrap_or_else(|| "—".to_string());
        let polls_s = self.acp.poll_count.to_string();
        let restarts_s = self.acp.restart_count.to_string();
        self.status_text = tr_fmt(
            "acp_connected_tip",
            &[
                ("pid", &pid_s),
                ("polls", &polls_s),
                ("restarts", &restarts_s),
            ],
        );
        self.emit_view();
    }
}

pub fn spawn_controller(
    config: AppConfig,
    db: Arc<UsageDatabase>,
    cmd_rx: Receiver<BackendCmd>,
    ui_tx: Sender<UiUpdate>,
    tray: Option<TrayHandle>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("agy-controller".to_string())
        .spawn(move || {
            set_language(&config.language);
            let accounts = db.list_accounts();
            let active_account = accounts.into_iter().next();
            let latest_snapshot = active_account
                .as_ref()
                .and_then(|a| db.get_latest_snapshot_for_account(&a.email));

            let mut state = ControllerState {
                config,
                db,
                acp: PersistentAcpClient::new(),
                watcher: AccountWatcher::new_default(),
                active_account,
                latest_snapshot,
                connected: false,
                logged_out: false,
                status_text: tr("connecting").to_string(),
                ui_tx,
                tray,
                repaint,
            };

            if state.active_account.is_some() {
                state.emit_view();
            }

            if state.config.start_with_windows {
                thread::Builder::new()
                    .name("agy-autostart-sync".to_string())
                    .spawn(|| {
                        let _ = sync_windows_autostart_if_enabled(true);
                    })
                    .ok();
            }

            // Immediate initial poll
            state.run_poll(true, false, true);

            let mut last_poll = Instant::now();
            let mut last_tick = Instant::now();
            let mut last_watch = Instant::now();
            let mut debounce_until: Option<Instant> = None;
            let mut missing_cred_since: Option<Instant> = None;
            let mut switch_busy = false;
            let (sw_tx, sw_rx) = crossbeam_channel::unbounded::<(bool, String)>();

            loop {
                let wait = Duration::from_millis(250);
                if let Ok(cmd) = cmd_rx.recv_timeout(wait) {
                    match cmd {
                        BackendCmd::Poll {
                            force_account_check,
                            use_json,
                        } => {
                            if !switch_busy {
                                debounce_until = None;
                                state.run_poll(force_account_check, use_json, false);
                                last_poll = Instant::now();
                            }
                        }
                        BackendCmd::SwitchAccount => {
                            if !switch_busy {
                                switch_busy = true;
                                debounce_until = None;
                                state.acp.close();
                                state.emit(UiUpdate::StatusMessage {
                                    connected: false,
                                    acp_pid: None,
                                    text: tr("acp_switching").to_string(),
                                });
                                let tx = sw_tx.clone();
                                let _ = thread::Builder::new()
                                    .name("agy-switch".to_string())
                                    .spawn(move || {
                                        let _ = tx.send(run_account_switch_flow());
                                    });
                            }
                        }
                        BackendCmd::ManualWarmup(group_name) => {
                            if !switch_busy {
                                if let Some(acct) = state.active_account.clone() {
                                    let key = format!("manual:{}", now_unix_secs() as i64);
                                    let rec = run_warmup_for_group(
                                        &state.db,
                                        &mut state.acp,
                                        &acct.email,
                                        &group_name,
                                        &state.config,
                                        &key,
                                        None,
                                    );
                                    state.emit_warmup_toast(&rec);
                                    state.emit_view();
                                }
                            }
                        }
                        BackendCmd::ReloadConfig(new_cfg) => {
                            state.config = new_cfg;
                            set_language(&state.config.language);
                            state.emit_view();
                        }
                        BackendCmd::RefreshView => {
                            state.emit_view();
                        }
                        BackendCmd::Shutdown => {
                            break;
                        }
                    }
                }

                // Drain completed switch flow
                while let Ok((ok, msg)) = sw_rx.try_recv() {
                    switch_busy = false;
                    if ok {
                        state.emit(UiUpdate::Toast {
                            title: tr("notif_switch_done_title").to_string(),
                            body: tr("notif_switch_done_body").to_string(),
                        });
                        state.run_poll(true, false, false);
                        last_poll = Instant::now();
                    } else {
                        state.emit(UiUpdate::Toast {
                            title: tr("notif_switch_fail_title").to_string(),
                            body: msg.clone(),
                        });
                        state.emit_error(msg);
                    }
                }

                if switch_busy {
                    continue;
                }

                let now = Instant::now();

                // 2-second zero-spawn external account change check
                if now.duration_since(last_watch) >= Duration::from_secs(2)
                    && state.watcher.is_initialized()
                {
                    last_watch = now;
                    let (changed, cred_missing) = state.watcher.has_external_change_signal();
                    if cred_missing && !state.logged_out {
                        match missing_cred_since {
                            None => missing_cred_since = Some(now),
                            Some(since) if now.duration_since(since) >= Duration::from_secs(2) => {
                                missing_cred_since = None;
                                if debounce_until.is_none() {
                                    debounce_until = Some(now + Duration::from_millis(200));
                                }
                            }
                            _ => {}
                        }
                    } else {
                        missing_cred_since = None;
                        if changed && debounce_until.is_none() {
                            debounce_until = Some(now + Duration::from_millis(700));
                        }
                    }
                }

                if let Some(due) = debounce_until {
                    if now >= due {
                        debounce_until = None;
                        state.run_poll(false, false, false);
                        last_poll = Instant::now();
                    }
                }

                // Regular poll timer
                let poll_interval =
                    Duration::from_secs(state.config.poll_interval_sec.max(30) as u64);
                if now.duration_since(last_poll) >= poll_interval {
                    state.run_poll(false, false, false);
                    last_poll = Instant::now();
                }

                // 15-second relative clock / view refresh
                if now.duration_since(last_tick) >= Duration::from_secs(15) {
                    last_tick = now;
                    state.emit_view();
                }
            }

            state.acp.close();
            state.db.flush();
        })
        .expect("Failed to spawn controller thread")
}
