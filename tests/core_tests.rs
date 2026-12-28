use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use chrono::{Local, TimeZone};
use tempfile::tempdir;

use agy_meter::analytics::burn_rate::{
    build_account_series, build_five_hour_bands, compute_active_burn_stats, detect_reset_cycles,
    detect_reset_event, detect_usable_recovery, estimate_5h_to_weekly_ratio, estimate_burn_rate,
    ActiveBurnStats, DEFAULT_5H_TO_WEEKLY_RATIO, DEFAULT_EARLY_RESET_TOLERANCE_SEC,
    DEFAULT_MIN_RESET_JUMP_RAW_PCT,
};
use agy_meter::cli::account_watcher::{AccountWatcher, LoginStatusResult};
use agy_meter::cli::parser::{
    parse_acp_usage_markdown, parse_cli_usage_json, parse_email_from_acp_log, parse_login_status,
};
use agy_meter::cli::warmup_manager::{
    compute_reset_optimization_plan, describe_warmup_preview, evaluate_candidates, AlignmentStatus,
};
use agy_meter::config::{get_empty_cwd, AppConfig, GROUP_CLAUDE, GROUP_GEMINI};
use agy_meter::i18n::{format_reset_label, resolve_language, set_language, Lang};
use agy_meter::storage::db::UsageDatabase;
use agy_meter::storage::models::{
    infer_scale_factor, BucketReading, BucketSample, UsageSnapshot, WarmupRecord,
};

fn make_sample(
    ts: f64,
    email: &str,
    group: &str,
    window: &str,
    raw: f64,
    scale: f64,
    reset_ts: Option<f64>,
    disabled: bool,
) -> BucketSample {
    BucketSample {
        id: None,
        ts,
        account_email: email.to_string(),
        model_group: group.to_string(),
        bucket_window: window.to_string(),
        raw_remaining_pct: raw,
        scale_factor: scale,
        scaled_remaining_pct: raw * scale,
        reset_ts,
        disabled,
        source: "acp".to_string(),
    }
}

#[test]
fn test_infer_scale_factor() {
    assert_eq!(infer_scale_factor(Some("g1-pro-tier"), Some("Google AI Pro")), 1.0);
    assert_eq!(infer_scale_factor(Some("g1-ultra-tier"), Some("Google AI Ultra")), 5.0);
    assert_eq!(infer_scale_factor(None, Some("Team Premium")), 5.0);
    assert_eq!(infer_scale_factor(Some("g1-ultra-20x"), Some("Google AI Ultra 20x")), 20.0);
    assert_eq!(infer_scale_factor(None, None), 1.0);
}

#[test]
fn test_parse_acp_usage_markdown_standard() {
    let md = r#"
### Quota Usage
- **Gemini Models**
  - Weekly Limit Remaining: 97% (resets 2027-01-03 06:53 KST)
  - Five Hour Limit Remaining: 93% (resets 2026-12-27 17:44 KST)
- **Claude and GPT models**
  - Weekly Limit Remaining: 0% (resets 2026-12-31 11:09 KST)
  - Five Hour Limit Remaining: disabled
"#;
    let res = parse_acp_usage_markdown(md);
    assert_eq!(res.len(), 4);
    assert_eq!(res[0].model_group, GROUP_GEMINI);
    assert_eq!(res[0].bucket_window, "weekly");
    assert!((res[0].raw_remaining_pct - 97.0).abs() < 0.01);
    assert!(res[0].reset_ts.is_some());
    assert!(!res[0].disabled);

    assert_eq!(res[3].model_group, GROUP_CLAUDE);
    assert_eq!(res[3].bucket_window, "5h");
    assert!(res[3].disabled);
    assert!(res[3].reset_ts.is_none());
}

#[test]
fn test_parse_acp_usage_markdown_missing_reset_and_decimal() {
    let md = r#"
### Usage Quota
- **Gemini Models**
  - Five Hour Limit Remaining: 100%
  - Weekly Limit Remaining: 84.5% (resets 2027-01-02 21:53:06 UTC)
"#;
    let res = parse_acp_usage_markdown(md);
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].raw_remaining_pct, 100.0);
    assert!(res[0].reset_ts.is_none());
    assert!((res[1].raw_remaining_pct - 84.5).abs() < 0.01);
    assert!(res[1].reset_ts.is_some());
}

#[test]
fn test_parse_cli_usage_json() {
    let raw = r#"{
      "command": {
        "data": {
          "groups": [
            {
              "name": "Gemini Models",
              "buckets": [
                {"window": "5h", "remaining_fraction": 0.875, "reset_time": "2026-12-27T12:00:00Z", "disabled": false},
                {"window": "weekly", "remaining_fraction": 0.72, "reset_time": "2027-01-03T00:00:00Z", "disabled": false}
              ]
            },
            {
              "name": "Claude and GPT models",
              "buckets": [
                {"window": "5h", "remaining_fraction": 0.0, "disabled": true}
              ]
            }
          ]
        }
      }
    }"#;
    let res = parse_cli_usage_json(raw);
    assert_eq!(res.len(), 3);
    assert!((res[0].raw_remaining_pct - 87.5).abs() < 0.01);
    assert!((res[1].raw_remaining_pct - 72.0).abs() < 0.01);
    assert!(res[2].disabled);
}

#[test]
fn test_parse_login_status_and_log_email() {
    assert_eq!(
        parse_login_status("Signed in as alice@gmail.com (Google OAuth)."),
        Some("alice@gmail.com".to_string())
    );
    assert_eq!(parse_login_status("Not signed in"), None);

    let log = r#"
I1228 08:37:20 server_oauth.go:390] applyAuthResult: email=first@gmail.com, authMethod=consumer
I1228 09:00:00 server_oauth.go:408] OAuth: authenticated successfully as second@gmail.com
"#;
    assert_eq!(
        parse_email_from_acp_log(log),
        Some("second@gmail.com".to_string())
    );
}

#[test]
fn test_burn_rate_and_eta_scale_invariance() {
    let t0 = 1_700_000_000.0;
    let mk = |scale: f64| -> Vec<BucketSample> {
        (0..=5)
            .map(|i| {
                make_sample(
                    t0 + (i as f64) * 300.0,
                    "a@x.com",
                    GROUP_GEMINI,
                    "5h",
                    90.0 - (i as f64) * 2.0,
                    scale,
                    Some(t0 + 10_000.0),
                    false,
                )
            })
            .collect()
    };
    let e_pro = estimate_burn_rate(&mk(1.0), t0 + 1500.0, "5h", 1.0, Some(t0 + 10_000.0), false);
    let e_ultra = estimate_burn_rate(&mk(5.0), t0 + 1500.0, "5h", 5.0, Some(t0 + 10_000.0), false);
    assert_eq!(e_pro.status, "burning");
    assert_eq!(e_ultra.status, "burning");
    assert!((e_ultra.burn_rate_per_hour - e_pro.burn_rate_per_hour * 5.0).abs() < 1e-4);
    assert!((e_ultra.eta_ts.unwrap() - e_pro.eta_ts.unwrap()).abs() < 1e-3);
}

#[test]
fn test_burn_rate_idle_and_insufficient() {
    let t0 = 1_700_000_000.0;
    let single = vec![make_sample(t0, "a@x.com", GROUP_GEMINI, "5h", 90.0, 1.0, None, false)];
    assert_eq!(
        estimate_burn_rate(&single, t0 + 60.0, "5h", 1.0, None, false).status,
        "insufficient_data"
    );

    let flat: Vec<BucketSample> = (0..5)
        .map(|i| make_sample(t0 + (i as f64) * 300.0, "a@x.com", GROUP_GEMINI, "5h", 80.0, 1.0, None, false))
        .collect();
    assert_eq!(
        estimate_burn_rate(&flat, t0 + 1500.0, "5h", 1.0, None, false).status,
        "idle"
    );
}

#[test]
fn test_detect_reset_event_early_vs_scheduled() {
    let t0 = 1_700_000_000.0;
    let prev = make_sample(t0, "a@x.com", GROUP_GEMINI, "5h", 20.0, 1.0, Some(t0 + 3600.0), false);
    let curr_early = make_sample(t0 + 60.0, "a@x.com", GROUP_GEMINI, "5h", 100.0, 1.0, None, false);
    let ev = detect_reset_event(
        Some(&prev),
        &curr_early,
        DEFAULT_EARLY_RESET_TOLERANCE_SEC,
        DEFAULT_MIN_RESET_JUMP_RAW_PCT,
    )
    .unwrap();
    assert_eq!(ev.kind, "early_reset");
    assert!((ev.early_by_sec - 3540.0).abs() < 1.0);

    let curr_sched = make_sample(t0 + 3700.0, "a@x.com", GROUP_GEMINI, "5h", 100.0, 1.0, None, false);
    let ev2 = detect_reset_event(
        Some(&prev),
        &curr_sched,
        DEFAULT_EARLY_RESET_TOLERANCE_SEC,
        DEFAULT_MIN_RESET_JUMP_RAW_PCT,
    )
    .unwrap();
    assert_eq!(ev2.kind, "scheduled_reset");
    assert_eq!(ev2.early_by_sec, 0.0);
}

#[test]
fn test_detect_usable_recovery_transitions() {
    let t0 = 1_700_000_000.0;
    let ev1 = detect_usable_recovery(
        Some(&make_sample(t0, "a@x.com", GROUP_CLAUDE, "5h", 0.0, 1.0, None, false)),
        &make_sample(t0 + 60.0, "a@x.com", GROUP_CLAUDE, "5h", 100.0, 5.0, None, false),
    )
    .unwrap();
    assert_eq!(ev1.curr_scaled_pct, 500.0);

    let ev2 = detect_usable_recovery(
        Some(&make_sample(t0, "a@x.com", GROUP_CLAUDE, "5h", 0.0, 1.0, None, true)),
        &make_sample(t0 + 60.0, "a@x.com", GROUP_CLAUDE, "5h", 100.0, 1.0, None, false),
    )
    .unwrap();
    assert!(ev2.prev_disabled);

    assert!(detect_usable_recovery(
        Some(&make_sample(t0, "a@x.com", GROUP_CLAUDE, "5h", 50.0, 1.0, None, false)),
        &make_sample(t0 + 60.0, "a@x.com", GROUP_CLAUDE, "5h", 100.0, 1.0, None, false),
    )
    .is_none());
    assert!(detect_usable_recovery(
        Some(&make_sample(t0, "a@x.com", GROUP_CLAUDE, "5h", 0.0, 1.0, None, false)),
        &make_sample(t0 + 60.0, "b@x.com", GROUP_CLAUDE, "5h", 100.0, 1.0, None, false),
    )
    .is_none());
}

#[test]
fn test_five_hour_band_and_ratio_math() {
    let t0 = 1_700_000_000.0;
    let w = vec![
        make_sample(t0, "a@x.com", GROUP_GEMINI, "weekly", 80.0, 1.0, None, false),
        make_sample(t0 + 600.0, "a@x.com", GROUP_GEMINI, "weekly", 70.0, 1.0, None, false),
    ];
    let f = vec![
        make_sample(t0, "a@x.com", GROUP_GEMINI, "5h", 100.0, 1.0, None, false),
        make_sample(t0 + 600.0, "a@x.com", GROUP_GEMINI, "5h", 60.0, 1.0, None, false),
    ];
    let ratio = estimate_5h_to_weekly_ratio(&w, &f, Some("a@x.com"), DEFAULT_5H_TO_WEEKLY_RATIO);
    assert!((ratio - 0.25).abs() < 1e-4);

    let bands = build_five_hour_bands(&w, &f, Some("a@x.com"), 1.0, t0 - 300.0, t0 + 1800.0);
    assert_eq!(bands.len(), 1);
    assert!((bands[0].floor_scaled_pct - 55.0).abs() < 0.05);
    assert!((bands[0].ceil_scaled_pct - 80.0).abs() < 0.05);
    assert!(bands[0].is_current);
}

#[test]
fn test_account_series_splits_on_switch_and_cycles() {
    let t0 = 1_700_000_000.0;
    let samples = vec![
        make_sample(t0, "a@x.com", GROUP_GEMINI, "weekly", 90.0, 1.0, None, false),
        make_sample(t0 + 60.0, "a@x.com", GROUP_GEMINI, "weekly", 89.0, 1.0, None, false),
        make_sample(t0 + 120.0, "b@x.com", GROUP_GEMINI, "weekly", 70.0, 1.0, None, false),
        make_sample(t0 + 180.0, "a@x.com", GROUP_GEMINI, "weekly", 88.0, 1.0, None, false),
    ];
    let series = build_account_series(
        &samples,
        &HashMap::new(),
        &HashMap::new(),
        "remaining",
        "weekly",
        "5h",
        300.0,
        Some("a@x.com"),
        None,
        None,
    );
    let a = series.iter().find(|s| s.account_email == "a@x.com").unwrap();
    assert_eq!(a.segments.len(), 2);

    let jump = vec![
        make_sample(t0, "a@x.com", GROUP_GEMINI, "5h", 10.0, 1.0, None, false),
        make_sample(t0 + 60.0, "a@x.com", GROUP_GEMINI, "5h", 100.0, 1.0, None, false),
    ];
    assert_eq!(detect_reset_cycles(&jump).len(), 2);
}

#[test]
fn test_storage_accounts_snapshots_and_reset_events() {
    let dir = tempdir().unwrap();
    let db = UsageDatabase::open(&dir.path().join("usage.db")).unwrap();
    let acct = db
        .upsert_account(
            "u1@gmail.com",
            Some("g1-ultra-tier"),
            Some("Google AI Ultra"),
            Some("sid-1"),
            None,
            None,
            Some(1000.0),
        )
        .unwrap();
    assert_eq!(acct.effective_scale(), 5.0);

    db.set_account_scale_override("u1@gmail.com", Some(20.0)).unwrap();
    assert_eq!(db.get_account("u1@gmail.com").unwrap().effective_scale(), 20.0);

    let snap = UsageSnapshot {
        ts: 1010.0,
        account_email: "u1@gmail.com".to_string(),
        tier_id: Some("g1-ultra-tier".to_string()),
        tier_name: Some("Google AI Ultra".to_string()),
        scale_factor: 20.0,
        buckets: vec![BucketReading {
            model_group: GROUP_GEMINI.to_string(),
            bucket_window: "5h".to_string(),
            raw_remaining_pct: 50.0,
            reset_ts: Some(5000.0),
            disabled: false,
            raw_description: String::new(),
        }],
        source: "acp".to_string(),
    };
    let saved = db.save_snapshot(&snap).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].scaled_remaining_pct, 1000.0);

    let latest = db.get_latest_snapshot_for_account("u1@gmail.com").unwrap();
    assert_eq!(latest.buckets.len(), 1);
    assert_eq!(latest.buckets[0].raw_remaining_pct, 50.0);
}

#[test]
fn test_warmup_triggers_and_guards() {
    let dir = tempdir().unwrap();
    let db = UsageDatabase::open(&dir.path().join("usage.db")).unwrap();
    let mut cfg = AppConfig::default();
    cfg.warmup_active_hours_enabled = false;
    cfg.warmup_cooldown_min = 15;

    let now_ts = 1_700_010_000.0;
    let buckets = vec![
        BucketReading {
            model_group: GROUP_GEMINI.to_string(),
            bucket_window: "5h".to_string(),
            raw_remaining_pct: 100.0,
            reset_ts: None,
            disabled: false,
            raw_description: String::new(),
        },
        BucketReading {
            model_group: GROUP_GEMINI.to_string(),
            bucket_window: "weekly".to_string(),
            raw_remaining_pct: 80.0,
            reset_ts: Some(now_ts + 86_400.0),
            disabled: false,
            raw_description: String::new(),
        },
    ];
    let mut prev_resets = BTreeMap::new();
    prev_resets.insert(GROUP_GEMINI.to_string(), Some(now_ts - 60.0));

    let cands = evaluate_candidates(
        "a@x.com",
        &buckets,
        &prev_resets,
        now_ts,
        &cfg,
        &db,
        &BTreeSet::new(),
        &BTreeMap::new(),
    );
    assert_eq!(cands.len(), 1);
    assert_eq!(cands[0].reason, "scheduled_reset");

    // Recording a successful warmup suppresses duplicate firing for same cycle
    db.record_warmup_event(&WarmupRecord {
        id: None,
        ts: now_ts,
        account_email: "a@x.com".to_string(),
        model_group: GROUP_GEMINI.to_string(),
        reset_cycle_key: Some(cands[0].reset_cycle_key.clone()),
        model_used: "gemini-4-hydrogen".to_string(),
        status: "success".to_string(),
        detail: "ok".to_string(),
    })
    .unwrap();

    let cands2 = evaluate_candidates(
        "a@x.com",
        &buckets,
        &prev_resets,
        now_ts + 60.0,
        &cfg,
        &db,
        &BTreeSet::new(),
        &BTreeMap::new(),
    );
    assert!(cands2.is_empty());
}

#[test]
fn test_account_watcher_metadata_and_error_resilience() {
    let dir = tempdir().unwrap();
    let sess = dir.path().join("antigravity-unified-session");
    std::fs::write(&sess, b"").unwrap();

    let mut watcher = AccountWatcher::new("test-target", sess.clone());
    let (ch, em, sp) = watcher.check_for_change_with(
        false,
        || (Some(100), Some(10)),
        || LoginStatusResult::SignedIn("first@gmail.com".to_string()),
    );
    assert!(ch);
    assert_eq!(em.as_deref(), Some("first@gmail.com"));
    assert!(sp);

    // Transient error must NOT clear current_email or advance cached LastWritten
    let (ch, em, _) = watcher.check_for_change_with(
        false,
        || (Some(200), Some(10)),
        || LoginStatusResult::Error,
    );
    assert!(!ch);
    assert_eq!(em.as_deref(), Some("first@gmail.com"));
    assert_eq!(watcher.last_written(), Some(100));

    // SignedOut transitions cleanly
    let (ch, em, _) = watcher.check_for_change_with(
        false,
        || (Some(200), Some(10)),
        || LoginStatusResult::SignedOut,
    );
    assert!(ch);
    assert!(em.is_none());
    assert!(watcher.current_email.is_none());
}

#[test]
fn test_config_python_json_compat_and_i18n() {
    let py_json = r#"{
      "poll_interval_sec": 60,
      "always_on_top": true,
      "compact_mode": false,
      "window_geometry": {"h": 320, "w": 365, "x": 100, "y": 40},
      "opacity": 1.0,
      "selected_group": "Gemini Models",
      "selected_window": "5h",
      "chart_mode": "remaining",
      "chart_range": "5h",
      "warmup_enabled_groups": {"Gemini Models": true, "Claude and GPT models": false},
      "warmup_on_idle_100": true,
      "warmup_active_hours_enabled": false,
      "start_with_windows": true,
      "theme": "light",
      "font_scale": 2.5,
      "reset_time_format": "relative",
      "notify_on_usable_recovery": true,
      "language": "ko"
    }"#;
    let mut cfg: AppConfig = serde_json::from_str(py_json).unwrap();
    cfg.clamp();
    assert_eq!(cfg.theme, "light");
    assert_eq!(cfg.font_scale, 1.40);
    assert!(cfg.start_with_windows);
    assert_eq!(cfg.language, "ko");
    assert_eq!(cfg.window_geometry.as_ref().unwrap().x, 100);

    assert_eq!(resolve_language("en"), Lang::En);
    assert_eq!(resolve_language("ko"), Lang::Ko);
    set_language("ko");
    let now_dt = Local.with_ymd_and_hms(2026, 12, 27, 13, 0, 0).unwrap();
    let now_ts = now_dt.timestamp() as f64;
    let (txt, tip) = format_reset_label(Some(now_ts + 3600.0), now_ts, "absolute", false, Some(Lang::Ko));
    assert!(txt.contains("오늘 14:00"));
    assert!(tip.contains("1시간"));

    let mut en_groups = BTreeMap::new();
    en_groups.insert(GROUP_GEMINI.to_string(), false);
    let pv = describe_warmup_preview(&en_groups, &BTreeMap::new(), &cfg, None, &BTreeMap::new(), now_ts);
    assert!(pv.contains("꺼져"));

    let cwd = get_empty_cwd();
    assert!(Path::new(&cwd).exists());
}

#[test]
fn test_compute_active_burn_stats_filters_idle_and_resets() {
    let t0 = 1_700_000_000.0;
    let mut samples = Vec::new();
    // Session 1: 1h burning 30%/h (100 -> 70 in 6 steps of 10m)
    for i in 0..=6 {
        samples.push(make_sample(
            t0 + (i as f64) * 600.0,
            "a@x.com",
            GROUP_GEMINI,
            "5h",
            100.0 - (i as f64) * 5.0,
            1.0,
            None,
            false,
        ));
    }
    // 2h idle flat at 70%
    for i in 1..=6 {
        samples.push(make_sample(
            t0 + 3600.0 + (i as f64) * 1200.0,
            "a@x.com",
            GROUP_GEMINI,
            "5h",
            70.0,
            1.0,
            None,
            false,
        ));
    }
    // Reset jump back to 100% + Session 2: 30m burning 20%/h (100 -> 90 in 3 steps of 10m)
    let t2 = t0 + 14_400.0;
    for i in 0..=3 {
        samples.push(make_sample(
            t2 + (i as f64) * 600.0,
            "a@x.com",
            GROUP_GEMINI,
            "5h",
            100.0 - (i as f64) * (10.0 / 3.0),
            1.0,
            None,
            false,
        ));
    }

    let stats = compute_active_burn_stats(&samples).expect("should compute stats");
    assert_eq!(stats.session_count, 2);
    // Total drop = 30 + 10 = 40%, total active = 1.0 + 0.5 = 1.5h -> 26.67%/h
    assert!((stats.avg_raw_pct_per_hour - 26.6667).abs() < 0.2);
    assert!((stats.total_active_hours - 1.5).abs() < 0.05);

    // Insufficient data returns None
    let tiny = vec![make_sample(t0, "a@x.com", GROUP_GEMINI, "5h", 100.0, 1.0, None, false)];
    assert!(compute_active_burn_stats(&tiny).is_none());
}

#[test]
fn test_reset_optimization_plan_midpoint_burn_and_night_shift() {
    let mut cfg = AppConfig::default();
    cfg.warmup_mode = "target_reset".to_string();
    cfg.work_start_hour = 9;
    cfg.work_start_minute = 0;
    cfg.work_duration_hours = 8.0;
    cfg.optimize_use_burn_rate = true;
    cfg.optimize_safety_margin_pct = 85.0;

    let morning_8 = Local.with_ymd_and_hms(2026, 12, 28, 8, 0, 0).unwrap().timestamp() as f64;
    let work_9 = Local.with_ymd_and_hms(2026, 12, 28, 9, 0, 0).unwrap().timestamp() as f64;

    // 1. No burn stats -> pure midpoint (9:00 + 4h = 13:00, fire 08:00)
    let plan_mid = compute_reset_optimization_plan(&cfg, morning_8, None, None);
    assert!((plan_mid.target_reset_ts - (work_9 + 4.0 * 3600.0)).abs() < 1.0);
    assert!((plan_mid.fire_ts - morning_8).abs() < 1.0);
    assert!(matches!(plan_mid.alignment_status, AlignmentStatus::ReadyToFireNow { .. }));

    // 2. Fast burn (30%/h, 85% safe = 2.833h < 4h midpoint) -> pulls reset earlier!
    let fast = ActiveBurnStats {
        avg_raw_pct_per_hour: 30.0,
        total_active_hours: 3.0,
        session_count: 3,
    };
    let plan_fast = compute_reset_optimization_plan(&cfg, morning_8, Some(fast), None);
    assert!((plan_fast.target_offset_hours - (85.0 / 30.0)).abs() < 0.01);
    assert!(plan_fast.target_reset_ts < plan_mid.target_reset_ts);
    assert!(plan_fast.used_burn_rate);

    // 3. Slow burn (10%/h, 85% safe = 8.5h -> clamped 4.5h > 4h midpoint) -> stays at midpoint
    let slow = ActiveBurnStats {
        avg_raw_pct_per_hour: 10.0,
        total_active_hours: 4.0,
        session_count: 2,
    };
    let plan_slow = compute_reset_optimization_plan(&cfg, morning_8, Some(slow), None);
    assert!((plan_slow.target_offset_hours - 4.0).abs() < 0.01);

    // 4. Night shift (22:00, 8h -> ends 06:00 next day, midpoint 02:00, fire 21:00)
    cfg.work_start_hour = 22;
    cfg.work_start_minute = 0;
    cfg.optimize_use_burn_rate = false;
    let night_23 = Local.with_ymd_and_hms(2026, 12, 28, 23, 0, 0).unwrap().timestamp() as f64;
    let plan_night = compute_reset_optimization_plan(&cfg, night_23, None, None);
    let expected_end = Local.with_ymd_and_hms(2026, 12, 29, 6, 0, 0).unwrap().timestamp() as f64;
    let expected_target = Local.with_ymd_and_hms(2026, 12, 29, 2, 0, 0).unwrap().timestamp() as f64;
    let expected_fire = Local.with_ymd_and_hms(2026, 12, 28, 21, 0, 0).unwrap().timestamp() as f64;
    assert!((plan_night.work_end_ts - expected_end).abs() < 1.0);
    assert!((plan_night.target_reset_ts - expected_target).abs() < 1.0);
    assert!((plan_night.fire_ts - expected_fire).abs() < 1.0);
}

#[test]
fn test_target_reset_evaluate_candidates_and_legacy_config_migration() {
    let dir = tempdir().unwrap();
    let db = UsageDatabase::open(&dir.path().join("usage.db")).unwrap();

    // Legacy config migration (warmup_on_idle_100: true, no warmup_mode)
    let legacy_path = dir.path().join("config.json");
    std::fs::write(&legacy_path, r#"{"warmup_on_idle_100": true}"#).unwrap();
    let migrated = AppConfig::load_from(&legacy_path);
    assert_eq!(migrated.effective_warmup_mode(), "idle_100");

    let mut cfg = AppConfig::default();
    cfg.warmup_mode = "target_reset".to_string();
    cfg.work_start_hour = 9;
    cfg.work_start_minute = 0;
    cfg.work_duration_hours = 8.0;
    cfg.optimize_use_burn_rate = true;
    cfg.optimize_safety_margin_pct = 85.0;
    // Deliberately narrow active hours to prove target_reset bypasses them
    cfg.warmup_active_hours_enabled = true;
    cfg.warmup_start_hour = 10;
    cfg.warmup_end_hour = 18;

    let mut stats_map = BTreeMap::new();
    stats_map.insert(
        GROUP_GEMINI.to_string(),
        Some(ActiveBurnStats {
            avg_raw_pct_per_hour: 30.0,
            total_active_hours: 3.0,
            session_count: 3,
        }),
    );

    let buckets = vec![
        BucketReading {
            model_group: GROUP_GEMINI.to_string(),
            bucket_window: "5h".to_string(),
            raw_remaining_pct: 100.0,
            reset_ts: None,
            disabled: false,
            raw_description: String::new(),
        },
        BucketReading {
            model_group: GROUP_GEMINI.to_string(),
            bucket_window: "weekly".to_string(),
            raw_remaining_pct: 80.0,
            reset_ts: None,
            disabled: false,
            raw_description: String::new(),
        },
    ];

    // Before fire_ts (target = 09:00 + 2:50 = 11:50 -> fire = 06:50). At 06:30 -> hold off!
    let t_before = Local.with_ymd_and_hms(2026, 12, 28, 6, 30, 0).unwrap().timestamp() as f64;
    let c_before = evaluate_candidates(
        "a@x.com",
        &buckets,
        &BTreeMap::new(),
        t_before,
        &cfg,
        &db,
        &BTreeSet::new(),
        &stats_map,
    );
    assert!(c_before.is_empty());

    // At 06:55 (outside 10..18 active hours, but past 06:50 fire_ts) -> fires!
    let t_fire = Local.with_ymd_and_hms(2026, 12, 28, 6, 55, 0).unwrap().timestamp() as f64;
    let c_fire = evaluate_candidates(
        "a@x.com",
        &buckets,
        &BTreeMap::new(),
        t_fire,
        &cfg,
        &db,
        &BTreeSet::new(),
        &stats_map,
    );
    assert_eq!(c_fire.len(), 1);
    assert_eq!(c_fire[0].reason, "target_optimize");

    // Idempotent for same workday
    db.record_warmup_event(&WarmupRecord {
        id: None,
        ts: t_fire,
        account_email: "a@x.com".to_string(),
        model_group: GROUP_GEMINI.to_string(),
        reset_cycle_key: Some(c_fire[0].reset_cycle_key.clone()),
        model_used: "gemini-4-hydrogen".to_string(),
        status: "success".to_string(),
        detail: "ok".to_string(),
    })
    .unwrap();
    let c_dup = evaluate_candidates(
        "a@x.com",
        &buckets,
        &BTreeMap::new(),
        t_fire + 1800.0,
        &cfg,
        &db,
        &BTreeSet::new(),
        &stats_map,
    );
    assert!(c_dup.is_empty());

    // Late evening after work_end - 1.5h (16:00) -> holds off overnight for tomorrow's alignment
    let t_late = Local.with_ymd_and_hms(2026, 12, 28, 16, 0, 0).unwrap().timestamp() as f64;
    let c_late = evaluate_candidates(
        "a@x.com",
        &buckets,
        &BTreeMap::new(),
        t_late,
        &cfg,
        &db,
        &BTreeSet::new(),
        &stats_map,
    );
    assert!(c_late.is_empty());
}
