"""Background polling controller orchestrating ACP client, watcher, DB, i18n, and UI."""

from __future__ import annotations

import threading
import time
from typing import Any

from PySide6.QtCore import QObject, QTimer, Signal

from agy_meter.analytics.burn_rate import (
    build_account_series,
    build_five_hour_bands,
    detect_reset_event,
    detect_usable_recovery,
    estimate_burn_rate,
)
from agy_meter.cli.account_watcher import AccountWatcher, query_cli_login_email
from agy_meter.cli.acp_client import (
    PersistentAcpClient,
    fetch_usage_json_once,
    run_account_switch_flow,
)
from agy_meter.cli.warmup_manager import WarmupManager
from agy_meter.config import AppConfig
from agy_meter.i18n import format_absolute_time, format_duration_loc, set_language, tr
from agy_meter.storage.db import UsageDatabase
from agy_meter.storage.models import (
    AccountInfo,
    BucketSample,
    ResetEvent,
    UsageSnapshot,
    UsableRecoveryEvent,
    WarmupRecord,
)
from agy_meter.ui.settings_dialog import SettingsDialog
from agy_meter.ui.theme import format_scaled_pct, get_palette
from agy_meter.ui.tray import MeterTrayIcon
from agy_meter.ui.widget_window import MeterWidgetWindow

RANGE_SECONDS: dict[str, float | None] = {
    "1h": 3600.0,
    "5h": 5 * 3600.0,
    "24h": 24 * 3600.0,
    "7d": 7 * 24 * 3600.0,
    "all": None,
}


class MeterController(QObject):
    poll_finished = Signal(object)       # dict payload
    account_switched = Signal(str, str)  # old_email, new_email
    early_reset_detected = Signal(object)  # ResetEvent
    usable_recovered = Signal(object)      # list[UsableRecoveryEvent] for one model_group
    warmup_completed = Signal(object)    # WarmupRecord
    status_error = Signal(str, bool)     # message, is_logged_out
    switch_flow_done = Signal(bool, str)

    def __init__(self, config: AppConfig, db: UsageDatabase) -> None:
        super().__init__()
        self.config = config
        self.db = db
        set_language(self.config.language)

        self.acp = PersistentAcpClient()
        self.watcher = AccountWatcher()
        self.warmup = WarmupManager(db)

        self._poll_busy = False
        self._switch_busy = False
        self._stopped = False
        self._active_account: AccountInfo | None = None
        self._latest_snapshot: UsageSnapshot | None = None
        self._status_text = tr("connecting")
        self._connected = False
        self._settings_dlg: SettingsDialog | None = None

        self.window = MeterWidgetWindow(config)
        self.tray = MeterTrayIcon()
        self.tray.show()

        self._wire_signals()

        self.poll_timer = QTimer(self)
        self.poll_timer.timeout.connect(lambda: self.trigger_poll(force_account_check=False))
        self.poll_timer.start(self.config.poll_interval_sec * 1000)

        self.tick_timer = QTimer(self)
        self.tick_timer.timeout.connect(self._refresh_ui_from_db)
        self.tick_timer.start(15_000)

        accounts = self.db.list_accounts()
        if accounts:
            self._active_account = accounts[0]
            self._latest_snapshot = self.db.get_latest_snapshot_for_account(accounts[0].email)
            self._refresh_ui_from_db()

        self.window.show()
        QTimer.singleShot(150, lambda: self.trigger_poll(force_account_check=True, is_initial=True))

    def _wire_signals(self) -> None:
        self.poll_finished.connect(self._on_poll_finished)
        self.account_switched.connect(self._on_account_switched)
        self.early_reset_detected.connect(self._on_early_reset)
        self.usable_recovered.connect(self._on_usable_recovered)
        self.warmup_completed.connect(self._on_warmup_completed)
        self.status_error.connect(self._on_status_error)
        self.switch_flow_done.connect(self._on_switch_flow_done)

        w = self.window
        w.refresh_requested.connect(self._on_manual_refresh)
        w.switch_account_requested.connect(self.start_account_switch)
        w.open_settings_requested.connect(self.open_settings)
        w.group_changed.connect(self._on_group_changed)
        w.reset_format_toggle_requested.connect(self._on_reset_format_toggled)
        w.chart_mode_changed.connect(self._on_chart_mode_changed)
        w.chart_range_changed.connect(self._on_chart_range_changed)
        w.compact_toggled.connect(self._on_compact_toggled)
        w.pin_toggled.connect(self._on_pin_toggled)
        w.theme_toggled.connect(self._on_theme_toggled)
        w.geometry_changed.connect(self._on_geometry_changed)

        t = self.tray
        t.toggle_window_requested.connect(self.toggle_window)
        t.toggle_compact_requested.connect(lambda: w.set_compact_mode(not w._compact))
        t.toggle_theme_requested.connect(
            lambda: self._on_theme_toggled("light" if self.config.theme != "light" else "dark")
        )
        t.refresh_requested.connect(lambda: self.trigger_poll(force_account_check=True))
        t.precision_refresh_requested.connect(lambda: self.trigger_poll(force_account_check=True, use_json=True))
        t.switch_account_requested.connect(self.start_account_switch)
        t.open_settings_requested.connect(lambda idx: self.open_settings(idx, idx == 3))
        t.quit_requested.connect(self.quit_app)

    def toggle_window(self) -> None:
        if self.window.isVisible():
            self.window.hide()
        else:
            self.window.show()
            self.window.raise_()
            self.window.activateWindow()

    def _on_manual_refresh(self, shift_held: bool) -> None:
        use_json = shift_held or self.config.high_precision_on_manual_refresh
        self.trigger_poll(force_account_check=True, use_json=use_json)

    def trigger_poll(
        self,
        force_account_check: bool = False,
        use_json: bool = False,
        is_initial: bool = False,
    ) -> None:
        if self._stopped or self._poll_busy or self._switch_busy:
            return
        self._poll_busy = True
        self.window.set_status_message(self._connected, self.acp.pid, tr("acp_polling"))

        thread = threading.Thread(
            target=self._poll_worker,
            args=(force_account_check, use_json, is_initial),
            daemon=True,
            name="agy-meter-poll",
        )
        thread.start()

    def _poll_worker(self, force_account_check: bool, use_json: bool, is_initial: bool) -> None:
        try:
            now_ts = time.time()
            old_email = self.watcher.current_email

            if is_initial:
                known_email = query_cli_login_email()
                if not known_email:
                    self.watcher.seed(None)
                    self.acp.close()
                    self.status_error.emit(tr("login_required"), True)
                    return
                self.watcher.seed(known_email)
                acct_existing = self.db.get_account(known_email)
                saved_sid = acct_existing.meter_session_id if acct_existing else None
                meta = self.acp.ensure_started(saved_meter_session_id=saved_sid)
                active_email = meta.email or known_email
                if active_email != known_email:
                    self.watcher.seed(active_email)
                acct = self.db.upsert_account(
                    email=active_email,
                    tier_id=meta.tier_id,
                    tier_name=meta.tier_name,
                    meter_session_id=meta.session_id,
                    now_ts=now_ts,
                )
            else:
                changed, active_email, _spawned = self.watcher.check_for_change(force=force_account_check)
                if active_email is None:
                    if self.acp.is_running():
                        self.acp.close()
                    if changed and old_email:
                        self.account_switched.emit(old_email, "")
                    self.status_error.emit(tr("login_required"), True)
                    return
                if changed:
                    self.acp.restart()
                    self.account_switched.emit(old_email or "", active_email)

                acct_existing = self.db.get_account(active_email)
                saved_sid = acct_existing.meter_session_id if acct_existing else None
                meta = self.acp.ensure_started(saved_meter_session_id=saved_sid)
                acct = self.db.upsert_account(
                    email=active_email,
                    tier_id=meta.tier_id,
                    tier_name=meta.tier_name,
                    meter_session_id=meta.session_id,
                    now_ts=now_ts,
                )

            prev_samples: dict[tuple[str, str], BucketSample | None] = {}
            prev_5h_resets: dict[str, float | None] = {}
            for g in ("Gemini Models", "Claude and GPT models"):
                s5 = self.db.get_latest_sample_for_bucket(acct.email, g, "5h")
                sw = self.db.get_latest_sample_for_bucket(acct.email, g, "weekly")
                prev_samples[(g, "5h")] = s5
                prev_samples[(g, "weekly")] = sw
                prev_5h_resets[g] = s5.reset_ts if s5 else None

            if use_json:
                readings = fetch_usage_json_once()
                source = "json"
            else:
                readings = self.acp.fetch_usage(saved_meter_session_id=acct.meter_session_id)
                source = "acp"

            scale = acct.effective_scale
            snapshot = UsageSnapshot(
                ts=now_ts,
                account_email=acct.email,
                tier_id=acct.tier_id,
                tier_name=acct.tier_name,
                scale_factor=scale,
                buckets=readings,
                source=source,
            )

            detected_resets: list[ResetEvent] = []
            recoveries_by_group: dict[str, list[UsableRecoveryEvent]] = {}
            for b in readings:
                prev_s = prev_samples.get((b.model_group, b.bucket_window))
                curr_s = BucketSample(
                    ts=now_ts,
                    account_email=acct.email,
                    model_group=b.model_group,
                    bucket_window=b.bucket_window,
                    raw_remaining_pct=b.raw_remaining_pct,
                    scale_factor=scale,
                    scaled_remaining_pct=b.raw_remaining_pct * scale,
                    reset_ts=b.reset_ts,
                    disabled=b.disabled,
                    source=source,
                )
                ev = detect_reset_event(prev_s, curr_s)
                if ev is not None:
                    ev.id = self.db.record_reset_event(ev)
                    detected_resets.append(ev)
                    if ev.kind == "early_reset":
                        self.early_reset_detected.emit(ev)
                rec_ev = detect_usable_recovery(prev_s, curr_s)
                if rec_ev is not None:
                    recoveries_by_group.setdefault(rec_ev.model_group, []).append(rec_ev)

            if self.config.notify_on_usable_recovery:
                for grp_events in recoveries_by_group.values():
                    self.usable_recovered.emit(grp_events)

            self.db.save_snapshot(snapshot)

            warmup_records: list[WarmupRecord] = []
            if not use_json:
                warmup_records = self.warmup.process_poll(
                    acp=self.acp,
                    account_email=acct.email,
                    buckets=readings,
                    prev_reset_by_group=prev_5h_resets,
                    reset_events=detected_resets,
                    config=self.config,
                    now_ts=now_ts,
                )
                for rec in warmup_records:
                    self.warmup_completed.emit(rec)

            self.poll_finished.emit(
                {
                    "account": acct,
                    "snapshot": snapshot,
                    "acp_pid": self.acp.pid,
                }
            )
        except Exception as exc:
            self.status_error.emit(str(exc), False)
        finally:
            self._poll_busy = False

    def _on_poll_finished(self, payload: dict[str, Any]) -> None:
        self._active_account = payload["account"]
        self._latest_snapshot = payload["snapshot"]
        self._connected = True
        pid = payload.get("acp_pid")
        self._status_text = tr(
            "acp_connected_tip",
            pid=pid,
            polls=self.acp.poll_count,
            restarts=self.acp.restart_count,
        )
        self._refresh_ui_from_db()

    def _on_status_error(self, msg: str, is_logged_out: bool) -> None:
        self._connected = False
        self._status_text = tr("acp_error", msg=msg)
        if is_logged_out:
            self.window.set_logged_out(msg)
            self.tray.update_status(None, "#D15B5B", f"agy_meter — {msg}", disabled=True)
        else:
            self.window.set_status_message(False, self.acp.pid, self._status_text)

    def _on_account_switched(self, old_email: str, new_email: str) -> None:
        if new_email:
            self.tray.showMessage(
                tr("notif_switch_title"),
                tr("notif_switch_body", email=new_email),
                self.tray.MessageIcon.Information,
                4000,
            )

    def _on_early_reset(self, ev: ResetEvent) -> None:
        win_lbl = tr("window_weekly") if ev.bucket_window == "weekly" else tr("window_5h")
        prev_s = format_scaled_pct(ev.prev_raw_pct, ev.scale_factor)
        curr_s = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor)
        early_s = format_duration_loc(ev.early_by_sec)
        self.tray.showMessage(
            tr("notif_early_title"),
            tr("notif_early_body", group=ev.model_group, win=win_lbl, prev=prev_s, curr=curr_s, delta=early_s),
            self.tray.MessageIcon.Information,
            7000,
        )

    def _on_usable_recovered(self, events: list[UsableRecoveryEvent]) -> None:
        if not events:
            return
        group = events[0].model_group
        g_short = tr("group_gemini") if group.startswith("Gemini") else tr("group_claude")
        by_win = {e.bucket_window: e for e in events}
        if "weekly" in by_win and "5h" in by_win:
            ws = format_scaled_pct(by_win["weekly"].curr_raw_pct, by_win["weekly"].scale_factor)
            fs = format_scaled_pct(by_win["5h"].curr_raw_pct, by_win["5h"].scale_factor)
            body = tr("notif_usable_both", w=ws, f=fs)
            banner = tr("usable_banner_both", group=g_short, w=ws, f=fs)
        else:
            ev = events[0]
            win_lbl = tr("window_weekly") if ev.bucket_window == "weekly" else tr("window_5h")
            cs = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor)
            body = tr("notif_usable_one", win=win_lbl, c=cs)
            banner = tr("usable_banner_one", group=g_short, win=win_lbl, c=cs)

        self.window.show_usable_recovery_banner(banner)
        self.tray.showMessage(
            tr("notif_usable_title", group=g_short),
            body,
            self.tray.MessageIcon.Information,
            7000,
        )

    def _on_warmup_completed(self, rec: WarmupRecord) -> None:
        title = tr("notif_warmup_ok") if rec.status == "success" else tr("notif_warmup_err")
        msg = f"{rec.model_group} ({rec.model_used}): {rec.detail or rec.status}"
        icon = (
            self.tray.MessageIcon.Information
            if rec.status == "success"
            else self.tray.MessageIcon.Warning
        )
        self.tray.showMessage(title, msg, icon, 4500)

    def _refresh_ui_from_db(self) -> None:
        acct = self._active_account
        if acct is None:
            return
        fresh = self.db.get_account(acct.email)
        if fresh is not None:
            acct = fresh
            self._active_account = fresh
        snap = self._latest_snapshot or self.db.get_latest_snapshot_for_account(acct.email)
        now_ts = time.time()
        scale = acct.effective_scale
        sel_group = self.config.selected_group

        b5 = snap.find_bucket(sel_group, "5h") if snap else None
        bw = snap.find_bucket(sel_group, "weekly") if snap else None

        s5_hist = self.db.get_recent_samples_for_bucket(
            acct.email, sel_group, "5h", since_ts=now_ts - 6 * 3600.0
        )
        sw_hist = self.db.get_recent_samples_for_bucket(
            acct.email, sel_group, "weekly", since_ts=now_ts - 7 * 24 * 3600.0
        )
        est_5h = estimate_burn_rate(
            s5_hist,
            now_ts=now_ts,
            bucket_window="5h",
            scale_factor=scale,
            reset_ts=b5.reset_ts if b5 else None,
            disabled=b5.disabled if b5 else False,
        )
        est_weekly = estimate_burn_rate(
            sw_hist,
            now_ts=now_ts,
            bucket_window="weekly",
            scale_factor=scale,
            reset_ts=bw.reset_ts if bw else None,
            disabled=bw.disabled if bw else False,
        )

        # Unified chart always plots Weekly total axis + 5h horizontal highlight band
        range_sec = RANGE_SECONDS.get(self.config.chart_range)
        since_ts = (now_ts - range_sec) if range_sec is not None else None
        weekly_samples = self.db.get_samples_in_range(sel_group, "weekly", since_ts=since_ts)
        five_hour_samples = self.db.get_samples_in_range(sel_group, "5h", since_ts=since_ts)

        if since_ts is not None:
            t_min = since_ts
        elif weekly_samples:
            t_min = weekly_samples[0].ts
        else:
            t_min = now_ts - 3600.0
        t_max = max(now_ts, t_min + 300.0)

        horizon_ts = t_max
        if self.config.chart_mode == "remaining" and est_weekly.status == "burning" and est_weekly.eta_ts:
            pad_span = min((t_max - t_min) * 0.22, max(0.0, est_weekly.eta_ts - now_ts))
            if pad_span > 60.0:
                t_max = now_ts + pad_span
                horizon_ts = t_max

        accounts = self.db.list_accounts()
        color_map = {a.email: a.color_hex for a in accounts}
        scale_map = {a.email: a.effective_scale for a in accounts}
        gap_thr = max(300.0, self.config.poll_interval_sec * 3.5)

        series = build_account_series(
            samples=weekly_samples,
            account_colors=color_map,
            account_scales=scale_map,
            mode=self.config.chart_mode,
            bucket_window="weekly",
            range_key=self.config.chart_range,
            gap_threshold_sec=gap_thr,
            active_account=acct.email,
            active_estimate=est_weekly,
            now_ts=now_ts,
            horizon_ts=horizon_ts,
        )

        # Build 5h highlight band using wider history for accurate ratio estimation
        ratio_weekly = self.db.get_samples_in_range(sel_group, "weekly", since_ts=now_ts - 7 * 24 * 3600.0)
        ratio_5h = self.db.get_samples_in_range(sel_group, "5h", since_ts=now_ts - 7 * 24 * 3600.0)
        five_hour_bands = build_five_hour_bands(
            weekly_samples=ratio_weekly if ratio_weekly else weekly_samples,
            five_hour_samples=ratio_5h if ratio_5h else five_hour_samples,
            active_account=acct.email,
            scale_factor=scale,
            t_min=t_min,
            t_max=t_max,
            gap_threshold_sec=gap_thr,
        )

        chart_resets = self.db.list_reset_events(
            since_ts=t_min,
            model_group=sel_group,
            early_only=False,
            limit=200,
        )
        early_total = self.db.count_early_resets()
        early_list = self.db.list_reset_events(early_only=True, limit=1)
        latest_early = early_list[0] if early_list else None
        last_warmup = self.db.get_last_warmup_event(acct.email, sel_group)

        self.window.update_view(
            account=acct,
            snapshot=snap,
            est_5h=est_5h,
            est_weekly=est_weekly,
            series=series,
            five_hour_bands=five_hour_bands,
            reset_events=chart_resets,
            early_reset_total=early_total,
            latest_early_reset=latest_early,
            last_warmup=last_warmup,
            t_min=t_min,
            t_max=t_max,
            acp_pid=self.acp.pid,
            connected=self._connected,
            status_text=self._status_text,
            now_ts=now_ts,
        )

        raw5 = b5.raw_remaining_pct if b5 else None
        dis5 = bool(b5.disabled) if b5 else False
        t5 = tr("disabled") if dis5 else (format_scaled_pct(raw5, scale) if raw5 is not None else "—")
        tw = (
            tr("disabled")
            if (bw and bw.disabled)
            else (format_scaled_pct(bw.raw_remaining_pct, scale) if bw else "—")
        )
        tooltip = f"agy_meter · {acct.email} ({acct.tier_display})\n{tr('window_5h')}: {t5} | {tr('window_weekly')}: {tw}"
        if b5 and not b5.disabled and b5.reset_ts is not None:
            tooltip += f"\n5h: {format_absolute_time(b5.reset_ts, now_ts, compact=True)}"
        self.tray.update_status(raw5, acct.color_hex, tooltip, disabled=dis5)

    def start_account_switch(self) -> None:
        if self._switch_busy:
            return
        self._switch_busy = True
        self.window.set_status_message(False, self.acp.pid, tr("acp_switching"))
        self.acp.close()

        def worker() -> None:
            ok, msg = run_account_switch_flow()
            self.switch_flow_done.emit(ok, msg)

        threading.Thread(target=worker, daemon=True, name="agy-switch").start()

    def _on_switch_flow_done(self, ok: bool, msg: str) -> None:
        self._switch_busy = False
        if ok:
            self.tray.showMessage(
                tr("notif_switch_done_title"),
                tr("notif_switch_done_body"),
                self.tray.MessageIcon.Information,
                3500,
            )
            self.trigger_poll(force_account_check=True)
        else:
            self.tray.showMessage(tr("notif_switch_fail_title"), msg, self.tray.MessageIcon.Warning, 5000)
            self.window.set_status_message(False, None, tr("acp_error", msg=msg))

    def run_manual_warmup(self, model_group: str) -> None:
        if self._active_account is None or self._poll_busy:
            return
        email = self._active_account.email

        def worker() -> None:
            rec = self.warmup.run_warmup_for_group(
                acp=self.acp,
                account_email=email,
                model_group=model_group,
                config=self.config,
                reset_cycle_key=f"manual:{int(time.time())}",
            )
            self.warmup_completed.emit(rec)

        threading.Thread(target=worker, daemon=True, name="agy-warmup-test").start()

    def open_settings(self, tab_index: int = 0, early_only: bool = False) -> None:
        dlg = SettingsDialog(
            config=self.config,
            db=self.db,
            initial_tab=tab_index,
            early_only_default=early_only,
            latest_snapshot=self._latest_snapshot,
            parent=self.window,
        )
        self._settings_dlg = dlg
        dlg.config_saved.connect(self._on_settings_saved)
        dlg.scales_changed.connect(self._refresh_ui_from_db)
        dlg.switch_account_requested.connect(self.start_account_switch)
        dlg.warmup_test_requested.connect(self.run_manual_warmup)
        QTimer.singleShot(0, lambda: (dlg.raise_(), dlg.activateWindow()))
        dlg.exec()
        self._settings_dlg = None

    def _on_settings_saved(self) -> None:
        set_language(self.config.language)
        self.poll_timer.setInterval(self.config.poll_interval_sec * 1000)
        self.window.apply_opacity(self.config.opacity)
        self.window.set_always_on_top(self.config.always_on_top)
        self.window.apply_theme(get_palette(self.config.theme), self.config.font_scale)
        self.tray.retranslate_ui()
        self._refresh_ui_from_db()

    def _on_theme_toggled(self, theme_name: str) -> None:
        if theme_name not in ("dark", "light"):
            return
        self.config.theme = theme_name
        self.config.save()
        self.window.apply_theme(get_palette(theme_name), self.config.font_scale)
        self._refresh_ui_from_db()

    def _on_reset_format_toggled(self) -> None:
        self.config.reset_time_format = (
            "relative" if self.config.reset_time_format == "absolute" else "absolute"
        )
        self.config.save()
        self._refresh_ui_from_db()

    def _on_group_changed(self, group_name: str) -> None:
        self.config.selected_group = group_name
        self.config.save()
        self._refresh_ui_from_db()

    def _on_chart_mode_changed(self, mode: str) -> None:
        self.config.chart_mode = mode
        self.config.save()
        self._refresh_ui_from_db()

    def _on_chart_range_changed(self, range_key: str) -> None:
        self.config.chart_range = range_key
        self.config.save()
        self._refresh_ui_from_db()

    def _on_compact_toggled(self, compact: bool) -> None:
        self.config.compact_mode = compact
        self.config.save()

    def _on_pin_toggled(self, on_top: bool) -> None:
        self.config.always_on_top = on_top
        self.config.save()

    def _on_geometry_changed(self, geo: dict) -> None:
        self.config.window_geometry = geo
        self.config.save()

    def shutdown(self) -> None:
        if self._stopped:
            return
        self._stopped = True
        self.poll_timer.stop()
        self.tick_timer.stop()
        self.acp.close()
        self.tray.hide()
        self.db.close()

    def quit_app(self) -> None:
        from PySide6.QtWidgets import QApplication

        self.shutdown()
        app = QApplication.instance()
        if app is not None:
            app.quit()
