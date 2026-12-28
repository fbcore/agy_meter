//! Lightweight English/Korean internationalization synced to Windows UI language.

use chrono::{Datelike, Local, NaiveDate, TimeZone, Weekday};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Lang {
    En = 0,
    Ko = 1,
}

static CURRENT_LANG: AtomicU8 = AtomicU8::new(Lang::En as u8);

const WEEKDAYS_KO: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

pub fn detect_system_language() -> Lang {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Globalization::GetUserDefaultUILanguage;
        let lang_id = GetUserDefaultUILanguage();
        if (lang_id & 0x3FF) == 0x12 {
            return Lang::Ko;
        }
        return Lang::En;
    }
    #[cfg(not(windows))]
    {
        if let Ok(lang) = std::env::var("LANG") {
            if lang.to_lowercase().starts_with("ko") {
                return Lang::Ko;
            }
        }
        Lang::En
    }
}

pub fn resolve_language(pref: &str) -> Lang {
    match pref.trim().to_lowercase().as_str() {
        "ko" => Lang::Ko,
        "en" => Lang::En,
        _ => detect_system_language(),
    }
}

pub fn set_language(pref: &str) -> Lang {
    let lang = resolve_language(pref);
    CURRENT_LANG.store(lang as u8, Ordering::Relaxed);
    lang
}

pub fn get_language() -> Lang {
    match CURRENT_LANG.load(Ordering::Relaxed) {
        1 => Lang::Ko,
        _ => Lang::En,
    }
}

pub fn tr(key: &str) -> &'static str {
    tr_lang(key, get_language())
}

pub fn tr_fmt(key: &str, args: &[(&str, &str)]) -> String {
    let mut s = tr(key).to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

pub fn tr_lang(key: &str, lang: Lang) -> &'static str {
    match lang {
        Lang::En => match key {
            "connecting" => "Connecting...",
            "not_signed_in" => "Not signed in",
            "login_required" => "Sign in required",
            "btn_login" => "Sign in",
            "btn_save" => "Save",
            "btn_cancel" => "Cancel",
            "btn_test" => "Send test",
            "btn_yes" => "Yes",
            "btn_no" => "No",
            "window_5h" => "5h",
            "window_weekly" => "Weekly",
            "window_5h_long" => "5-Hour",
            "window_weekly_long" => "Weekly",
            "group_gemini" => "Gemini",
            "group_claude" => "Claude / GPT",
            "disabled" => "Off",
            "weekly_exhausted" => "Weekly limit hit",
            "weekly_exhausted_sub" => "Unlocks after weekly reset",
            "no_data" => "No data",
            "pending_trend" => "Collecting data",
            "depleted" => "Limit reached",
            "idle_no_burn" => "Idle",
            "eta_before_reset" => "Out {clock} ({delta} early)",
            "eta_safe" => "Safe past reset",
            "timer_not_started" => "Idle",
            "timer_not_started_tip" => "Starts on first request",
            "reset_pending" => "Resetting",
            "reset_pending_tip" => "Scheduled reset passed: {dt}",
            "reset_abs_tip" => "Remaining: {rel} ({dt})",
            "reset_rel_tip" => "Resets: {dt}",
            "reset_both_tip" => "{dt} · {rel} left",
            "reset_after_suffix" => "",
            "today" => "Today",
            "tomorrow" => "Tmrw",
            "chart_quota" => "Quota",
            "chart_rate" => "Rate",
            "chart_empty" => "Waiting for samples",
            "band_5h_label" => "5h limit {pct}",
            "legend_early_reset" => "Early reset",
            "tooltip_early_reset" => "Early Reset",
            "tooltip_earlier_by" => "{delta} earlier than scheduled",
            "tooltip_raw" => "raw {pct}",
            "tooltip_remaining" => "Weekly: {pct}",
            "tooltip_5h_floor" => "5h floor: {pct}",
            "tooltip_rate" => "Rate: {rate}/h",
            "early_banner" => "Early reset ({count}) · {group} {win} {prev}→{curr} ({delta} early)",
            "usable_banner_both" => "{group} available · Weekly {w} · 5h {f}",
            "usable_banner_one" => "{group} available · {win} {c}",
            "auto_on" => "Auto {hrs}",
            "auto_off" => "Auto Off",
            "auto_24h" => "24h",
            "auto_opt_footer" => "Opt → {clock}",
            "auto_tip_suffix" => "Click to configure",
            "acp_connected_tip" => "Single agy acp · PID {pid} · polls {polls} · restarts {restarts}",
            "acp_polling" => "Refreshing...",
            "acp_switching" => "Switching account in browser...",
            "acp_switching_external" => "Switching to {account}...",
            "acp_error" => "Error: {msg}",
            "hdr_tip_theme" => "Toggle Light / Dark",
            "hdr_tip_refresh" => "Refresh (Shift: precise JSON)",
            "hdr_tip_switch" => "Switch account",
            "hdr_tip_pin" => "Always on top",
            "hdr_tip_settings" => "Settings",
            "hdr_tip_hide" => "Hide to tray",
            "title_compact_tip" => "Click to switch to mini-bar",
            "compact_expand_tip" => "Click to expand",
            "card_toggle_tip" => "Click to toggle absolute / remaining time",
            "tray_toggle" => "Show / Hide",
            "tray_compact" => "Compact Mode",
            "tray_theme" => "Switch Theme",
            "tray_refresh" => "Refresh (ACP)",
            "tray_precision" => "Sync Precise (JSON)",
            "tray_switch" => "Switch Account",
            "tray_resets" => "Reset History",
            "tray_settings" => "Settings...",
            "tray_quit" => "Quit",
            "tray_starting" => "agy_meter — Starting...",
            "notif_switch_title" => "Account switched",
            "notif_switch_body" => "Connected as {email}",
            "notif_switch_done_title" => "Switch complete",
            "notif_switch_done_body" => "Loading quota for the new account.",
            "notif_switch_fail_title" => "Switch failed",
            "notif_early_title" => "Early Reset Detected",
            "notif_early_body" => "{group} {win}: {prev} → {curr} ({delta} early)",
            "notif_usable_title" => "{group} Available",
            "notif_usable_both" => "Weekly ({w}) and 5h ({f}) are available again.",
            "notif_usable_one" => "{win} limit recovered ({c}).",
            "notif_warmup_ok" => "Timer started",
            "notif_warmup_err" => "Timer start failed",
            "settings_title" => "agy_meter Settings",
            "tab_general" => "General",
            "tab_accounts" => "Accounts",
            "tab_warmup" => "Auto-Start",
            "tab_resets" => "Resets",
            "lbl_language" => "Language:",
            "lang_system" => "System default",
            "lang_en" => "English",
            "lang_ko" => "한국어",
            "lbl_theme" => "Theme:",
            "theme_dark" => "Dark",
            "theme_light" => "Light",
            "lbl_font_scale" => "Text size:",
            "font_small" => "Compact (90%)",
            "font_default" => "Default (100%)",
            "font_large" => "Large (115%)",
            "font_xlarge" => "Extra Large (130%)",
            "lbl_reset_fmt" => "Reset time:",
            "fmt_abs" => "Absolute (e.g. 16:45)",
            "fmt_rel" => "Remaining (e.g. 3h 30m)",
            "fmt_both" => "Both",
            "lbl_poll" => "Poll interval:",
            "unit_sec" => " s",
            "unit_hr" => "h",
            "unit_hrs" => "h",
            "unit_min" => "m",
            "lbl_opacity" => "Opacity:",
            "chk_top" => "Always on top",
            "chk_usable_notify" => "Notify when exhausted quota recovers",
            "chk_precision" => "Use precise JSON on manual refresh",
            "chk_autostart" => "Launch on Windows startup",
            "general_note" => "Uses one persistent agy acp process; restarts only on account change.",
            "accounts_note" => "Auto-scales Pro (1x), Ultra (5x), and Ultra 20x (20x). Override per account below.",
            "col_color" => "",
            "col_email" => "Account",
            "col_tier" => "Plan",
            "col_detected" => "Detected",
            "col_override" => "Scale",
            "scale_auto" => "Auto",
            "scale_1x" => "Pro 1x (100%)",
            "scale_5x" => "Ultra 5x (500%)",
            "scale_20x" => "Ultra 20x (2000%)",
            "btn_switch_account" => "Switch account",
            "warmup_summary_title" => "How it works",
            "warmup_summary_body" => "Sends a minimal \"ok\" request on the lowest-cost model once after a 5h reset to start the next 5h cycle. Uses an empty cwd and disables default customizations and tools.",
            "warmup_trigger_title" => "Trigger timing",
            "warmup_rb_optimize" => "Optimize reset for work schedule (recommended)",
            "warmup_rb_optimize_desc" => "Starts the 5h timer 5 hours before your target mid-work reset so quota refreshes before exhaustion.",
            "warmup_rb_after" => "Only after reset time passes",
            "warmup_rb_after_desc" => "Fires once when a tracked reset time passes and quota returns to 100%.",
            "warmup_rb_idle" => "Whenever 100% and idle",
            "warmup_rb_idle_desc" => "Also fires on the next poll if 5h is already at 100% with no timer started.",
            "lbl_work_start" => "Work start:",
            "lbl_work_duration" => "Duration:",
            "chk_use_burn_rate" => "Factor in avg active burn rate ({margin}% safe buffer)",
            "lbl_burn_stats_found" => "Avg {rate}%/h · {sessions} sessions · 100% lasts ≈ {hours}h",
            "lbl_burn_stats_none" => "No burn history yet — using work midpoint",
            "lbl_opt_target_line" => "Work {start}–{end}  →  Target reset {target}  (Auto-start {fire})",
            "active_hours_ignored_note" => "(controlled by work schedule)",
            "warmup_preview_title" => "Next action preview",
            "warmup_groups_title" => "Groups & schedule",
            "lbl_model" => "Model:",
            "chk_active_hours" => "Active hours:",
            "lbl_cooldown" => "Cooldown:",
            "warmup_history_title" => "Recent history",
            "col_time" => "Time",
            "col_group" => "Group",
            "col_status" => "Status",
            "warmup_confirm_title" => "Send test request",
            "warmup_confirm_body" => "Send a minimal \"ok\" prompt to [{group}] using {model} ({effort})?",
            "warmup_prev_all_off" => "Disabled for all groups.",
            "warmup_prev_24h" => "Schedule: 24/7",
            "warmup_prev_active" => "Schedule: {start}:00–{end}:00 (active now)",
            "warmup_prev_quiet" => "Schedule: {start}:00–{end}:00 (quiet · resumes {start}:00)",
            "warmup_prev_skip_dis" => "• {group}: 5h disabled — skipped",
            "warmup_prev_skip_wk" => "• {group}: weekly depleted — skipped",
            "warmup_prev_idle_go" => "• {group}: idle at 100% — fires next poll ({model})",
            "warmup_prev_idle_wait" => "• {group}: idle at 100% — waiting for reset mode",
            "warmup_prev_after" => "• {group}: fires after {rst} reset ({model})",
            "warmup_prev_wait" => "• {group}: waiting ({model})",
            "warmup_prev_opt_header" => "Work {start}–{end} · Target reset {target} · Start {fire} (avg {rate}%/h, {margin}% safe)",
            "warmup_prev_opt_header_mid" => "Work {start}–{end} · Target reset {target} · Start {fire} (midpoint)",
            "warmup_prev_opt_aligned" => "• {group}: aligned (resets {rst})",
            "warmup_prev_opt_wait_fire" => "• {group}: idle — waiting until {fire} ({model})",
            "warmup_prev_opt_fire_now" => "• {group}: fires next poll ({model} · resets ~{rst})",
            "warmup_prev_opt_other_cycle" => "• {group}: active cycle resets {rst} (next align {fire})",
            "chk_early_only" => "Early resets only",
            "lbl_early_total" => "Early resets: {count}",
            "col_kind" => "Type",
            "col_bucket" => "Bucket",
            "col_change" => "Change",
            "col_expected" => "Scheduled",
            "col_delta" => "Early by",
            "kind_early" => "Early",
            "kind_scheduled" => "Scheduled",
            "resets_note" => "Recorded when Google restores quota more than 5 minutes before the scheduled time.",
            _ => "",
        },
        Lang::Ko => match key {
            "connecting" => "연결 중...",
            "not_signed_in" => "미로그인",
            "login_required" => "로그인이 필요합니다",
            "btn_login" => "로그인",
            "btn_save" => "저장",
            "btn_cancel" => "취소",
            "btn_test" => "테스트",
            "btn_yes" => "예",
            "btn_no" => "아니오",
            "window_5h" => "5시간",
            "window_weekly" => "주간",
            "window_5h_long" => "5시간",
            "window_weekly_long" => "주간",
            "group_gemini" => "Gemini",
            "group_claude" => "Claude / GPT",
            "disabled" => "비활성",
            "weekly_exhausted" => "주간 한도 소진",
            "weekly_exhausted_sub" => "주간 리셋 후 재활성화",
            "no_data" => "데이터 없음",
            "pending_trend" => "수집 중",
            "depleted" => "한도 소진",
            "idle_no_burn" => "대기",
            "eta_before_reset" => "{clock} 소진 ({delta} 전)",
            "eta_safe" => "리셋까지 여유",
            "timer_not_started" => "미시작",
            "timer_not_started_tip" => "첫 요청 시 5시간 타이머 시작",
            "reset_pending" => "리셋 대기",
            "reset_pending_tip" => "예정 리셋 시각 경과: {dt}",
            "reset_abs_tip" => "남은 시간: {rel} ({dt})",
            "reset_rel_tip" => "리셋 시각: {dt}",
            "reset_both_tip" => "{dt} · {rel} 남음",
            "reset_after_suffix" => " 후",
            "today" => "오늘",
            "tomorrow" => "내일",
            "chart_quota" => "잔여량",
            "chart_rate" => "소진률",
            "chart_empty" => "데이터 수집 대기 중",
            "band_5h_label" => "5h 하한 {pct}",
            "legend_early_reset" => "조기 리셋",
            "tooltip_early_reset" => "조기 리셋",
            "tooltip_earlier_by" => "예정보다 {delta} 빠름",
            "tooltip_raw" => "원본 {pct}",
            "tooltip_remaining" => "주간: {pct}",
            "tooltip_5h_floor" => "5h 하한: {pct}",
            "tooltip_rate" => "소진률: {rate}/h",
            "early_banner" => "조기 리셋 {count}건 · {group} {win} {prev}→{curr} ({delta} 전)",
            "usable_banner_both" => "{group} 사용 가능 · 주간 {w} · 5h {f}",
            "usable_banner_one" => "{group} 사용 가능 · {win} {c}",
            "auto_on" => "자동 {hrs}",
            "auto_off" => "자동 꺼짐",
            "auto_24h" => "24시간",
            "auto_opt_footer" => "최적 → {clock}",
            "auto_tip_suffix" => "클릭하여 설정",
            "acp_connected_tip" => "단일 agy acp · PID {pid} · 조회 {polls}회 · 재기동 {restarts}회",
            "acp_polling" => "조회 중...",
            "acp_switching" => "브라우저에서 계정 전환 중...",
            "acp_switching_external" => "{account} 계정으로 전환 중...",
            "acp_error" => "오류: {msg}",
            "hdr_tip_theme" => "라이트 / 다크 전환",
            "hdr_tip_refresh" => "새로고침 (Shift: 고정밀 JSON)",
            "hdr_tip_switch" => "계정 전환",
            "hdr_tip_pin" => "항상 위 고정",
            "hdr_tip_settings" => "설정",
            "hdr_tip_hide" => "트레이로 숨기기",
            "title_compact_tip" => "클릭하여 미니바로 전환",
            "compact_expand_tip" => "클릭하여 전체 위젯으로 전환",
            "card_toggle_tip" => "클릭하여 절대 시각 / 남은 시간 전환",
            "tray_toggle" => "표시 / 숨기기",
            "tray_compact" => "미니바 전환",
            "tray_theme" => "테마 전환",
            "tray_refresh" => "새로고침 (ACP)",
            "tray_precision" => "고정밀 동기화 (JSON)",
            "tray_switch" => "계정 전환",
            "tray_resets" => "리셋 기록",
            "tray_settings" => "설정...",
            "tray_quit" => "종료",
            "tray_starting" => "agy_meter — 시작 중...",
            "notif_switch_title" => "계정 전환",
            "notif_switch_body" => "{email} 연결됨",
            "notif_switch_done_title" => "전환 완료",
            "notif_switch_done_body" => "새 계정 사용량을 불러옵니다.",
            "notif_switch_fail_title" => "전환 실패",
            "notif_early_title" => "조기 리셋 감지",
            "notif_early_body" => "{group} {win}: {prev} → {curr} (예정보다 {delta} 전)",
            "notif_usable_title" => "{group} 사용 가능",
            "notif_usable_both" => "주간({w}) 및 5시간({f}) 한도가 복구되었습니다.",
            "notif_usable_one" => "{win} 한도가 복구되었습니다 ({c}).",
            "notif_warmup_ok" => "카운터 시작 완료",
            "notif_warmup_err" => "카운터 시작 실패",
            "settings_title" => "agy_meter 설정",
            "tab_general" => "일반",
            "tab_accounts" => "계정",
            "tab_warmup" => "자동 시작",
            "tab_resets" => "리셋 기록",
            "lbl_language" => "언어:",
            "lang_system" => "시스템 기본값",
            "lang_en" => "English",
            "lang_ko" => "한국어",
            "lbl_theme" => "테마:",
            "theme_dark" => "다크",
            "theme_light" => "라이트",
            "lbl_font_scale" => "글자 크기:",
            "font_small" => "작게 (90%)",
            "font_default" => "기본 (100%)",
            "font_large" => "크게 (115%)",
            "font_xlarge" => "매우 크게 (130%)",
            "lbl_reset_fmt" => "리셋 시간:",
            "fmt_abs" => "절대 시각 (예: 16:45)",
            "fmt_rel" => "남은 시간 (예: 3시간 30분)",
            "fmt_both" => "함께 표시",
            "lbl_poll" => "폴링 주기:",
            "unit_sec" => "초",
            "unit_hr" => "시",
            "unit_hrs" => "시간",
            "unit_min" => "분",
            "lbl_opacity" => "불투명도:",
            "chk_top" => "항상 다른 창 위에 표시",
            "chk_usable_notify" => "소진 후 리셋되어 사용 가능해지면 알림",
            "chk_precision" => "수동 새로고침 시 JSON 고정밀 보정",
            "chk_autostart" => "Windows 시작 시 자동 실행",
            "general_note" => "단일 agy acp 프로세스를 재사용하며 계정 전환 시에만 재기동합니다.",
            "accounts_note" => "Pro(1x) · Ultra(5x) · Ultra 20x(20x)를 자동 환산합니다. 필요 시 수동 지정하세요.",
            "col_color" => "",
            "col_email" => "계정",
            "col_tier" => "플랜",
            "col_detected" => "감지 배율",
            "col_override" => "설정",
            "scale_auto" => "자동",
            "scale_1x" => "Pro 1x (100%)",
            "scale_5x" => "Ultra 5x (500%)",
            "scale_20x" => "Ultra 20x (2000%)",
            "btn_switch_account" => "계정 전환",
            "warmup_summary_title" => "동작 방식",
            "warmup_summary_body" => "5시간 리셋 후 최저 비용 모델로 짧은 요청(\"ok\") 1회를 보내 다음 5시간 타이머를 시작합니다. 빈 작업 폴더·기본 커스터마이징 제외·도구 차단으로 토큰 소모를 최소화합니다.",
            "warmup_trigger_title" => "발송 시점",
            "warmup_rb_optimize" => "작업 시간 기반 리셋 최적화 (권장)",
            "warmup_rb_optimize_desc" => "목표 리셋 시각보다 5시간 앞서 타이머를 시작해 주요 작업 도중 한도가 끊기지 않고 갱신되도록 맞춥니다.",
            "warmup_rb_after" => "리셋 시각 통과 직후에만",
            "warmup_rb_after_desc" => "예정 리셋 시각이 지나 100%로 복구된 것을 감지했을 때만 1회 보냅니다.",
            "warmup_rb_idle" => "100% 미시작이면 언제든",
            "warmup_rb_idle_desc" => "위젯을 늦게 켰더라도 5시간 한도가 100% 미시작 상태면 다음 폴링 때 1회 보냅니다.",
            "lbl_work_start" => "작업 시작:",
            "lbl_work_duration" => "작업 시간:",
            "chk_use_burn_rate" => "평균 소진률 반영 ({margin}% 안전 한도)",
            "lbl_burn_stats_found" => "평균 {rate}%/h · {sessions}개 구간 · 100% 기준 약 {hours}시간",
            "lbl_burn_stats_none" => "소진 기록 부족 — 작업 중간 시점 기준",
            "lbl_opt_target_line" => "작업 {start}~{end}  →  목표 리셋 {target}  (자동 시작 {fire})",
            "active_hours_ignored_note" => "(작업 시간 설정 우선)",
            "warmup_preview_title" => "예상 동작",
            "warmup_groups_title" => "그룹 및 시간 제한",
            "lbl_model" => "모델:",
            "chk_active_hours" => "활성 시간:",
            "lbl_cooldown" => "쿨다운:",
            "warmup_history_title" => "최근 이력",
            "col_time" => "시각",
            "col_group" => "그룹",
            "col_status" => "상태",
            "warmup_confirm_title" => "테스트 발송",
            "warmup_confirm_body" => "[{group}]에 {model} ({effort})로 짧은 요청(\"ok\") 1회를 보낼까요?",
            "warmup_prev_all_off" => "모든 그룹이 꺼져 있습니다.",
            "warmup_prev_24h" => "시간: 24시간 활성",
            "warmup_prev_active" => "시간: {start}:00~{end}:00 (발송 가능)",
            "warmup_prev_quiet" => "시간: {start}:00~{end}:00 (대기 · {start}:00 재개)",
            "warmup_prev_skip_dis" => "• {group}: 5시간 비활성 — 건너뜀",
            "warmup_prev_skip_wk" => "• {group}: 주간 소진 — 건너뜀",
            "warmup_prev_idle_go" => "• {group}: 100% 미시작 — 다음 폴링 발송 ({model})",
            "warmup_prev_idle_wait" => "• {group}: 100% 미시작 — 리셋 직후 모드 대기",
            "warmup_prev_after" => "• {group}: {rst} 리셋 후 발송 ({model})",
            "warmup_prev_wait" => "• {group}: 대기 중 ({model})",
            "warmup_prev_opt_header" => "작업 {start}~{end} · 목표 리셋 {target} · 자동 시작 {fire} (평균 {rate}%/h, {margin}% 안전)",
            "warmup_prev_opt_header_mid" => "작업 {start}~{end} · 목표 리셋 {target} · 자동 시작 {fire} (중간 시점)",
            "warmup_prev_opt_aligned" => "• {group}: 최적화됨 (리셋 {rst})",
            "warmup_prev_opt_wait_fire" => "• {group}: 대기 — {fire} 발송 예정 ({model})",
            "warmup_prev_opt_fire_now" => "• {group}: 다음 폴링 발송 ({model} · 약 {rst} 리셋)",
            "warmup_prev_opt_other_cycle" => "• {group}: 진행 중 ({rst} 리셋 · 다음 정렬 {fire})",
            "chk_early_only" => "조기 리셋만",
            "lbl_early_total" => "조기 리셋 {count}건",
            "col_kind" => "구분",
            "col_bucket" => "항목",
            "col_change" => "변화",
            "col_expected" => "예정 시각",
            "col_delta" => "단축",
            "kind_early" => "조기",
            "kind_scheduled" => "정기",
            "resets_note" => "예정 리셋 시각보다 5분 이상 일찍 복구된 경우 조기 리셋으로 기록됩니다.",
            _ => tr_lang(key, Lang::En),
        },
    }
}

pub fn format_duration_loc(seconds: f64, lang: Option<Lang>) -> String {
    let lg = lang.unwrap_or_else(get_language);
    let sec = seconds.round().max(0.0) as u64;
    let days = sec / 86400;
    let rem = sec % 86400;
    let hours = rem / 3600;
    let rem = rem % 3600;
    let minutes = rem / 60;
    let s = rem % 60;

    if lg == Lang::Ko {
        if days > 0 {
            return if hours > 0 {
                format!("{days}일 {hours}시간")
            } else {
                format!("{days}일")
            };
        }
        if hours > 0 {
            return if minutes > 0 {
                format!("{hours}시간 {minutes}분")
            } else {
                format!("{hours}시간")
            };
        }
        if minutes > 0 {
            return format!("{minutes}분");
        }
        return format!("{s}초");
    }

    if days > 0 {
        return if hours > 0 {
            format!("{days}d {hours}h")
        } else {
            format!("{days}d")
        };
    }
    if hours > 0 {
        return if minutes > 0 {
            format!("{hours}h {minutes}m")
        } else {
            format!("{hours}h")
        };
    }
    if minutes > 0 {
        return format!("{minutes}m");
    }
    format!("{s}s")
}

pub fn format_duration_compact_loc(seconds: f64) -> String {
    crate::storage::models::format_duration_compact(seconds)
}

fn weekday_ko(wd: Weekday) -> &'static str {
    WEEKDAYS_KO[wd.num_days_from_monday() as usize]
}

pub fn local_datetime(ts: f64) -> chrono::DateTime<Local> {
    let secs = ts.floor() as i64;
    let nsecs = ((ts - ts.floor()) * 1e9).clamp(0.0, 999_999_999.0) as u32;
    Local
        .timestamp_opt(secs, nsecs)
        .single()
        .unwrap_or_else(Local::now)
}

pub fn format_absolute_time(reset_ts: f64, now_ts: f64, compact: bool, lang: Option<Lang>) -> String {
    let lg = lang.unwrap_or_else(get_language);
    let reset_dt = local_datetime(reset_ts);
    let now_dt = local_datetime(now_ts);
    let hm = reset_dt.format("%H:%M").to_string();
    let r_date: NaiveDate = reset_dt.date_naive();
    let n_date: NaiveDate = now_dt.date_naive();

    if r_date == n_date {
        return if compact {
            hm
        } else {
            format!("{} {hm}", tr_lang("today", lg))
        };
    }
    if Some(r_date) == n_date.succ_opt() {
        return if compact && lg == Lang::En {
            hm
        } else {
            format!("{} {hm}", tr_lang("tomorrow", lg))
        };
    }
    if lg == Lang::Ko {
        if compact {
            return reset_dt.format("%m/%d %H:%M").to_string();
        }
        return format!(
            "{}({}) {hm}",
            reset_dt.format("%m/%d"),
            weekday_ko(reset_dt.weekday())
        );
    }
    if compact {
        reset_dt.format("%m/%d %H:%M").to_string()
    } else {
        reset_dt.format("%b %d %H:%M").to_string()
    }
}

pub fn format_reset_label(
    reset_ts: Option<f64>,
    now_ts: f64,
    fmt: &str,
    compact: bool,
    lang: Option<Lang>,
) -> (String, String) {
    let lg = lang.unwrap_or_else(get_language);
    let Some(rts) = reset_ts else {
        return (
            tr_lang("timer_not_started", lg).to_string(),
            tr_lang("timer_not_started_tip", lg).to_string(),
        );
    };

    let rem = rts - now_ts;
    let abs_str = format_absolute_time(rts, now_ts, compact, Some(lg));
    let full_dt = local_datetime(rts);
    let full_dt_str = if lg == Lang::Ko {
        format!(
            "{}({}) {}",
            full_dt.format("%Y-%m-%d"),
            weekday_ko(full_dt.weekday()),
            full_dt.format("%H:%M")
        )
    } else {
        full_dt.format("%Y-%m-%d %H:%M").to_string()
    };

    if rem <= 0.0 {
        return (
            tr_lang("reset_pending", lg).to_string(),
            tr_lang("reset_pending_tip", lg).replace("{dt}", &full_dt_str),
        );
    }

    let rel_compact = format_duration_compact_loc(rem);
    let rel_full = format_duration_loc(rem, Some(lg));

    match fmt {
        "relative" => (
            format!("{rel_compact}{}", tr_lang("reset_after_suffix", lg)),
            tr_lang("reset_rel_tip", lg).replace("{dt}", &full_dt_str),
        ),
        "both" => (
            format!("{abs_str} · {rel_compact}"),
            tr_lang("reset_both_tip", lg)
                .replace("{dt}", &full_dt_str)
                .replace("{rel}", &rel_full),
        ),
        _ => (
            abs_str,
            tr_lang("reset_abs_tip", lg)
                .replace("{rel}", &rel_full)
                .replace("{dt}", &full_dt_str),
        ),
    }
}
