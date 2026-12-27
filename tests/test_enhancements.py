"""Unit tests for usable recovery detection, reset time formatting, and config fields."""

from __future__ import annotations

from datetime import datetime, timedelta

from agy_meter.analytics.burn_rate import detect_usable_recovery
from agy_meter.cli.warmup_manager import describe_warmup_preview
from agy_meter.config import AppConfig, get_empty_cwd
from agy_meter.i18n import format_reset_label, resolve_language, set_language, tr
from agy_meter.storage.models import BucketReading, BucketSample, UsageSnapshot, format_reset_display


def _s(ts: float, email: str, raw: float, disabled: bool = False, window: str = "5h", scale: float = 1.0) -> BucketSample:
    return BucketSample(
        ts=ts,
        account_email=email,
        model_group="Claude and GPT models",
        bucket_window=window,
        raw_remaining_pct=raw,
        scale_factor=scale,
        scaled_remaining_pct=raw * scale,
        disabled=disabled,
    )


def test_detect_usable_recovery_transitions():
    t0 = 1_700_000_000.0
    # 0% -> 100% triggers recovery
    ev1 = detect_usable_recovery(_s(t0, "a@x.com", 0.0), _s(t0 + 60, "a@x.com", 100.0, scale=5.0))
    assert ev1 is not None
    assert ev1.curr_scaled_pct == 500.0

    # disabled -> 100% triggers recovery
    ev2 = detect_usable_recovery(_s(t0, "a@x.com", 0.0, disabled=True), _s(t0 + 60, "a@x.com", 100.0))
    assert ev2 is not None
    assert ev2.prev_disabled is True

    # 0% -> 25% partial recovery triggers
    assert detect_usable_recovery(_s(t0, "a@x.com", 0.0), _s(t0 + 60, "a@x.com", 25.0)) is not None

    # Non-triggering transitions
    assert detect_usable_recovery(_s(t0, "a@x.com", 50.0), _s(t0 + 60, "a@x.com", 100.0)) is None
    assert detect_usable_recovery(_s(t0, "a@x.com", 0.0), _s(t0 + 60, "a@x.com", 0.0)) is None
    assert detect_usable_recovery(_s(t0, "a@x.com", 0.0, disabled=True), _s(t0 + 60, "a@x.com", 0.0, disabled=True)) is None
    assert detect_usable_recovery(_s(t0, "a@x.com", 0.0), _s(t0 + 60, "b@x.com", 100.0)) is None


def test_format_reset_display_modes():
    now_dt = datetime(2026, 12, 27, 13, 0)
    now_ts = now_dt.timestamp()

    same_day = (now_dt + timedelta(hours=3, minutes=34)).timestamp()
    txt, tip = format_reset_display(same_day, now_ts, "5h", fmt="absolute")
    assert txt == "오늘 16:34 리셋"
    assert "3시간 34분" in tip

    next_day = datetime(2026, 12, 28, 9, 15).timestamp()
    txt_n, _ = format_reset_display(next_day, now_ts, "weekly", fmt="absolute")
    assert txt_n == "내일 09:15 리셋"

    later = datetime(2027, 1, 2, 13, 4).timestamp()  # Saturday
    txt_l, _ = format_reset_display(later, now_ts, "weekly", fmt="absolute")
    assert txt_l == "01/02(토) 13:04 리셋"

    txt_rel, tip_rel = format_reset_display(same_day, now_ts, "5h", fmt="relative")
    assert "후 리셋" in txt_rel
    assert "16:34" in tip_rel

    txt_both, _ = format_reset_display(same_day, now_ts, "5h", fmt="both")
    assert "오늘 16:34" in txt_both and "3h 34m" in txt_both

    txt_none, _ = format_reset_display(None, now_ts, "5h", fmt="absolute")
    assert txt_none == "타이머 미시작"


def test_config_new_fields_and_clamping():
    cfg = AppConfig.from_dict(
        {
            "theme": "light",
            "font_scale": 2.5,
            "reset_time_format": "both",
            "notify_on_usable_recovery": False,
        }
    )
    assert cfg.theme == "light"
    assert cfg.font_scale == 1.40
    assert cfg.reset_time_format == "both"
    assert cfg.notify_on_usable_recovery is False

    cfg_bad = AppConfig.from_dict({"theme": "neon", "reset_time_format": "invalid", "font_scale": 0.2})
    assert cfg_bad.theme == "dark"
    assert cfg_bad.reset_time_format == "absolute"
    assert cfg_bad.font_scale == 0.85


def test_describe_warmup_preview_and_empty_cwd(tmp_path, monkeypatch):
    monkeypatch.setenv("AGY_METER_DATA_DIR", str(tmp_path))
    cwd = get_empty_cwd()
    assert cwd.exists() and cwd.is_dir()
    assert list(cwd.iterdir()) == []

    now_dt = datetime(2026, 12, 27, 15, 0)
    now_ts = now_dt.timestamp()
    models = {
        "Gemini Models": ("gemini-4-hydrogen", "low"),
        "Claude and GPT models": ("claude-sonnet-5-5", "low"),
    }

    # All off
    set_language("ko")
    msg_off = describe_warmup_preview(
        {"Gemini Models": False, "Claude and GPT models": False},
        models, False, True, 7, 23, None, now_ts,
    )
    assert "꺼져" in msg_off

    # Idle 100% with after-reset mode vs idle-100 mode
    snap_idle = UsageSnapshot(
        ts=now_ts, account_email="a@x.com", tier_id="g1-pro-tier", tier_name="Google AI Pro", scale_factor=1.0,
        buckets=[
            BucketReading("Gemini Models", "5h", 100.0, reset_ts=None),
            BucketReading("Gemini Models", "weekly", 90.0, reset_ts=now_ts + 86400),
            BucketReading("Claude and GPT models", "5h", 0.0, disabled=True),
            BucketReading("Claude and GPT models", "weekly", 0.0, reset_ts=now_ts + 86400),
        ],
    )
    msg_after = describe_warmup_preview(
        {"Gemini Models": True, "Claude and GPT models": True},
        models, False, True, 7, 23, snap_idle, now_ts,
    )
    assert "대기" in msg_after
    assert "비활성" in msg_after

    msg_idle = describe_warmup_preview(
        {"Gemini Models": True, "Claude and GPT models": False},
        models, True, True, 7, 23, snap_idle, now_ts,
    )
    assert "다음 폴링 발송" in msg_idle
    assert "gemini-4-hydrogen / low" in msg_idle

    # Quiet hours + scheduled reset
    night_ts = datetime(2026, 12, 27, 2, 0).timestamp()
    snap_rst = UsageSnapshot(
        ts=night_ts, account_email="a@x.com", tier_id="g1-pro-tier", tier_name="Google AI Pro", scale_factor=1.0,
        buckets=[
            BucketReading("Gemini Models", "5h", 50.0, reset_ts=night_ts + 3600),
            BucketReading("Gemini Models", "weekly", 80.0, reset_ts=night_ts + 86400),
        ],
    )
    msg_night = describe_warmup_preview(
        {"Gemini Models": True}, models, False, True, 7, 23, snap_rst, night_ts,
    )
    assert "대기" in msg_night
    assert "리셋 후 발송" in msg_night


def test_i18n_and_settings_always_on_top(tmp_path):
    assert resolve_language("en") == "en"
    assert resolve_language("ko") == "ko"
    assert resolve_language("system") in ("en", "ko")

    set_language("en")
    assert tr("chart_quota") == "Quota"
    now_dt = datetime(2026, 12, 27, 13, 0)
    txt_en, _ = format_reset_label((now_dt + timedelta(hours=3)).timestamp(), now_dt.timestamp(), fmt="absolute", compact=True)
    assert txt_en == "16:00"

    set_language("ko")
    assert tr("chart_quota") == "잔여량"
    txt_ko, _ = format_reset_label((now_dt + timedelta(hours=3)).timestamp(), now_dt.timestamp(), fmt="absolute")
    assert txt_ko == "오늘 16:00"

    # SettingsDialog must inherit WindowStaysOnTopHint when always_on_top is True
    import os
    os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QApplication
    from agy_meter.storage.db import UsageDatabase
    from agy_meter.ui.settings_dialog import SettingsDialog

    app = QApplication.instance() or QApplication([])
    _ = app
    db = UsageDatabase(tmp_path / "dlg.db")
    try:
        cfg = AppConfig(always_on_top=True, language="en")
        set_language("en")
        dlg = SettingsDialog(cfg, db)
        assert bool(dlg.windowFlags() & Qt.WindowStaysOnTopHint) is True
        dlg.close()

        cfg2 = AppConfig(always_on_top=False, language="en")
        dlg2 = SettingsDialog(cfg2, db)
        assert bool(dlg2.windowFlags() & Qt.WindowStaysOnTopHint) is False
        dlg2.close()
    finally:
        db.close()


def test_title_minibar_toggle_and_graph_only_resize():
    import os
    os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
    from PySide6.QtCore import QPointF, Qt
    from PySide6.QtGui import QMouseEvent
    from PySide6.QtWidgets import QApplication
    from agy_meter.i18n import set_language
    from agy_meter.ui.widget_window import MeterWidgetWindow

    app = QApplication.instance() or QApplication([])
    set_language("en")
    cfg = AppConfig(always_on_top=False, compact_mode=False, language="en")
    win = MeterWidgetWindow(cfg)
    win.show()
    app.processEvents()

    # View toggle buttons removed
    assert not hasattr(win, "btn_compact")
    assert not hasattr(win, "btn_expand")

    def _mouse(ev_type, local_pt, global_pt, buttons):
        return QMouseEvent(ev_type, QPointF(local_pt), QPointF(global_pt), Qt.LeftButton, buttons, Qt.NoModifier)

    # 1. Click on title_area -> collapses to compact mini-bar
    title_center = win.title_area.mapTo(win, win.title_area.rect().center())
    g0 = win.mapToGlobal(title_center)
    win.mousePressEvent(_mouse(QMouseEvent.MouseButtonPress, title_center, g0, Qt.LeftButton))
    win.mouseReleaseEvent(_mouse(QMouseEvent.MouseButtonRelease, title_center, g0, Qt.NoButton))
    app.processEvents()
    assert win._compact is True

    # 2. Click on compact_container -> expands back
    cmp_center = win.compact_container.rect().center()
    g1 = win.mapToGlobal(cmp_center)
    win.mousePressEvent(_mouse(QMouseEvent.MouseButtonPress, cmp_center, g1, Qt.LeftButton))
    win.mouseReleaseEvent(_mouse(QMouseEvent.MouseButtonRelease, cmp_center, g1, Qt.NoButton))
    app.processEvents()
    assert win._compact is False

    # 3. Drag on title_area (> 4px) -> moves window, does NOT collapse
    start_pos = win.pos()
    t_center = win.title_area.mapTo(win, win.title_area.rect().center())
    gs = win.mapToGlobal(t_center)
    gd = gs + (t_center - t_center.__class__(t_center.x() - 20, t_center.y() - 15))
    win.mousePressEvent(_mouse(QMouseEvent.MouseButtonPress, t_center, gs, Qt.LeftButton))
    win.mouseMoveEvent(_mouse(QMouseEvent.MouseMove, t_center, gd, Qt.LeftButton))
    win.mouseReleaseEvent(_mouse(QMouseEvent.MouseButtonRelease, t_center, gd, Qt.NoButton))
    app.processEvents()
    assert win._compact is False
    assert win.pos() != start_pos

    # 4. Resize taller -> ONLY chart canvas grows; quota_cards height stays constant
    cards_h_before = win.quota_cards.height()
    chart_h_before = win.chart_panel.canvas.height()
    edge = win._hit_test_edges(win.rect().bottomRight())
    assert bool(edge & Qt.RightEdge) and bool(edge & Qt.BottomEdge)
    win.resize(win.width(), win.height() + 140)
    app.processEvents()
    assert win.quota_cards.height() == cards_h_before
    assert win.chart_panel.canvas.height() >= chart_h_before + 130

    win.close()
