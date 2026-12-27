"""Minimalist frameless desktop widget with monochrome vector icons and i18n."""

from __future__ import annotations

import time
from datetime import datetime

from PySide6.QtCore import QEvent, QPoint, QPointF, QRect, QSize, Qt, Signal
from PySide6.QtGui import QMouseEvent, QPainter, QPainterPath, QPen
from PySide6.QtWidgets import (
    QApplication,
    QFrame,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from agy_meter.cli.warmup_manager import describe_warmup_preview
from agy_meter.config import AppConfig
from agy_meter.i18n import format_duration_loc, format_reset_label, tr
from agy_meter.storage.models import (
    AccountInfo,
    AccountSeries,
    BurnRateEstimate,
    FiveHourBandSegment,
    ResetEvent,
    UsageSnapshot,
    WarmupRecord,
    format_duration_compact,
    short_account_label,
)
from agy_meter.ui.burn_chart import BurnChartPanel
from agy_meter.ui.quota_cards import QuotaCardsPanel
from agy_meter.ui.theme import (
    ThemePalette,
    format_scaled_pct,
    get_palette,
    make_font,
    make_mono_icon,
    qcolor,
    quota_color,
    series_color_for_theme,
)

EXPANDED_DEFAULT_W = 460
EXPANDED_DEFAULT_H = 475
COMPACT_W = 365
COMPACT_H = 42
EDGE_MARGIN = 7
DRAG_THRESHOLD_PX = 4


class MeterWidgetWindow(QWidget):
    refresh_requested = Signal(bool)  # shift_precision
    switch_account_requested = Signal()
    open_settings_requested = Signal(int, bool)  # tab_index, early_only
    group_changed = Signal(str)
    reset_format_toggle_requested = Signal()
    chart_mode_changed = Signal(str)
    chart_range_changed = Signal(str)
    compact_toggled = Signal(bool)
    pin_toggled = Signal(bool)
    theme_toggled = Signal(str)  # "dark" or "light"
    geometry_changed = Signal(dict)

    def __init__(self, config: AppConfig, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.config = config
        self._palette: ThemePalette = get_palette(config.theme)
        self._font_scale: float = float(config.font_scale)
        self._drag_pos: QPoint | None = None
        self._press_global_pos: QPoint | None = None
        self._press_on_title = False
        self._press_on_compact = False
        self._did_drag = False
        self._resize_edges: Qt.Edges = Qt.Edges()
        self._resize_start_geo: QRect | None = None
        self._resize_start_global: QPoint | None = None
        self._compact = bool(config.compact_mode)
        self._always_on_top = bool(config.always_on_top)
        self._expanded_size = (EXPANDED_DEFAULT_W, EXPANDED_DEFAULT_H)
        if config.window_geometry:
            w = int(config.window_geometry.get("w", EXPANDED_DEFAULT_W))
            h = int(config.window_geometry.get("h", EXPANDED_DEFAULT_H))
            if w >= 360 and h >= 320:
                self._expanded_size = (w, h)

        self.setAttribute(Qt.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WA_Hover, True)
        self.setMouseTracking(True)
        self.setWindowOpacity(config.opacity)
        self.setWindowTitle("agy_meter")
        self._apply_window_flags(show=False)

        self._build_ui()
        self.apply_theme(self._palette, self._font_scale)
        self._restore_geometry()
        self._apply_compact_state(save=False)

    def _apply_window_flags(self, show: bool = True) -> None:
        flags = Qt.FramelessWindowHint | Qt.Tool
        if self._always_on_top:
            flags |= Qt.WindowStaysOnTopHint
        self.setWindowFlags(flags)
        if show:
            self.show()

    def _build_ui(self) -> None:
        outer = QVBoxLayout(self)
        outer.setContentsMargins(0, 0, 0, 0)
        outer.setSpacing(0)

        # ---- Expanded body ----
        self.expanded_container = QWidget()
        exp = QVBoxLayout(self.expanded_container)
        exp.setContentsMargins(13, 10, 13, 8)
        exp.setSpacing(8)

        # Header (clickable title area collapses to mini-bar)
        hdr = QHBoxLayout()
        hdr.setContentsMargins(0, 0, 0, 0)
        hdr.setSpacing(6)

        self.title_area = QWidget()
        self.title_area.setCursor(Qt.PointingHandCursor)
        self.title_area.setStyleSheet("background: transparent;")
        title_lay = QHBoxLayout(self.title_area)
        title_lay.setContentsMargins(2, 2, 6, 2)
        title_lay.setSpacing(6)

        self.lbl_acct_dot = QLabel("●")
        self.lbl_acct_email = QLabel()
        self.lbl_tier_badge = QLabel("—")
        self.lbl_conn_dot = QLabel("●")

        title_lay.addWidget(self.lbl_acct_dot)
        title_lay.addWidget(self.lbl_acct_email)
        title_lay.addWidget(self.lbl_tier_badge)
        title_lay.addWidget(self.lbl_conn_dot)

        hdr.addWidget(self.title_area)
        hdr.addStretch()

        self.btn_theme = self._icon_btn("theme_light", "hdr_tip_theme")
        self.btn_refresh = self._icon_btn("refresh", "hdr_tip_refresh")
        self.btn_switch = self._icon_btn("switch", "hdr_tip_switch")
        self.btn_pin = self._icon_btn("pin", "hdr_tip_pin")
        self.btn_settings = self._icon_btn("settings", "hdr_tip_settings")
        self.btn_hide = self._icon_btn("hide", "hdr_tip_hide")

        self.btn_theme.clicked.connect(self._on_theme_clicked)
        self.btn_refresh.clicked.connect(self._on_refresh_clicked)
        self.btn_switch.clicked.connect(self.switch_account_requested.emit)
        self.btn_pin.clicked.connect(self._on_pin_clicked)
        self.btn_settings.clicked.connect(lambda: self.open_settings_requested.emit(0, False))
        self.btn_hide.clicked.connect(self.hide)

        self._header_btns = [
            self.btn_theme,
            self.btn_refresh,
            self.btn_switch,
            self.btn_pin,
            self.btn_settings,
            self.btn_hide,
        ]
        for b in self._header_btns:
            hdr.addWidget(b)
        exp.addLayout(hdr)

        # Minimal segmented group switcher
        grp_row = QHBoxLayout()
        grp_row.setContentsMargins(0, 0, 0, 0)
        grp_row.setSpacing(4)
        self._group_buttons: dict[str, QPushButton] = {}
        for g_name in ("Gemini Models", "Claude and GPT models"):
            btn = QPushButton()
            btn.setCursor(Qt.PointingHandCursor)
            btn.clicked.connect(lambda _=False, g=g_name: self._on_group_clicked(g))
            self._group_buttons[g_name] = btn
            grp_row.addWidget(btn)
        grp_row.addStretch()
        exp.addLayout(grp_row)

        # Login required banner
        self.login_banner = QFrame()
        self.login_banner.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        self.login_banner.setVisible(False)
        lb_lay = QHBoxLayout(self.login_banner)
        lb_lay.setContentsMargins(10, 5, 10, 5)
        self.lbl_login_msg = QLabel()
        self.btn_do_login = QPushButton()
        self.btn_do_login.setCursor(Qt.PointingHandCursor)
        self.btn_do_login.clicked.connect(self.switch_account_requested.emit)
        lb_lay.addWidget(self.lbl_login_msg, 1)
        lb_lay.addWidget(self.btn_do_login)
        exp.addWidget(self.login_banner)

        # Usable recovery banner (minimal, dismissible)
        self.usable_banner = QFrame()
        self.usable_banner.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        self.usable_banner.setVisible(False)
        ub_lay = QHBoxLayout(self.usable_banner)
        ub_lay.setContentsMargins(10, 4, 6, 4)
        self.lbl_usable_msg = QLabel("")
        self.btn_usable_close = QPushButton()
        self.btn_usable_close.setCursor(Qt.PointingHandCursor)
        self.btn_usable_close.setFixedSize(20, 20)
        self.btn_usable_close.clicked.connect(lambda: self.usable_banner.setVisible(False))
        ub_lay.addWidget(self.lbl_usable_msg, 1)
        ub_lay.addWidget(self.btn_usable_close)
        exp.addWidget(self.usable_banner)

        # Quota Cards (click toggles absolute <-> remaining reset time)
        self.quota_cards = QuotaCardsPanel()
        self.quota_cards.reset_format_toggle_requested.connect(self.reset_format_toggle_requested.emit)
        exp.addWidget(self.quota_cards)

        # Early reset banner (compact, shown only when records exist)
        self.early_reset_btn = QPushButton("")
        self.early_reset_btn.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        self.early_reset_btn.setCursor(Qt.PointingHandCursor)
        self.early_reset_btn.setVisible(False)
        self.early_reset_btn.clicked.connect(lambda: self.open_settings_requested.emit(3, True))
        exp.addWidget(self.early_reset_btn)

        # Unified Weekly + 5h Band Chart (ONLY area that stretches on resize)
        self.chart_panel = BurnChartPanel()
        self.chart_panel.set_state(self.config.chart_mode, self.config.chart_range)
        self.chart_panel.mode_changed.connect(self.chart_mode_changed.emit)
        self.chart_panel.range_changed.connect(self.chart_range_changed.emit)
        exp.addWidget(self.chart_panel, 1)

        # Minimal footer (right padding leaves space for bottom-right resize grip ticks)
        ftr = QHBoxLayout()
        ftr.setContentsMargins(2, 0, 12, 0)
        ftr.setSpacing(8)
        self.lbl_updated = QLabel("—")
        self.btn_warmup = QPushButton("—")
        self.btn_warmup.setCursor(Qt.PointingHandCursor)
        self.btn_warmup.clicked.connect(lambda: self.open_settings_requested.emit(2, False))

        ftr.addWidget(self.lbl_updated)
        ftr.addStretch()
        ftr.addWidget(self.btn_warmup)
        exp.addLayout(ftr)

        outer.addWidget(self.expanded_container, 1)

        # ---- Compact Mini-Bar (clicking body expands back to full widget) ----
        self.compact_container = QWidget()
        self.compact_container.setCursor(Qt.PointingHandCursor)
        cmp_lay = QHBoxLayout(self.compact_container)
        cmp_lay.setContentsMargins(12, 5, 8, 5)
        cmp_lay.setSpacing(8)

        self.cmp_dot = QLabel("●")
        self.cmp_acct = QLabel("—")
        self.cmp_5h = QLabel("5h —")
        self.cmp_weekly = QLabel("W —")
        self.cmp_eta = QLabel("")
        self.cmp_early = QLabel("◆")
        self.cmp_early.setVisible(False)

        self.btn_cmp_theme = self._icon_btn("theme_light", "hdr_tip_theme")
        self.btn_cmp_theme.clicked.connect(self._on_theme_clicked)
        self.btn_cmp_ref = self._icon_btn("refresh", "hdr_tip_refresh")
        self.btn_cmp_ref.clicked.connect(lambda: self.refresh_requested.emit(False))

        cmp_lay.addWidget(self.cmp_dot)
        cmp_lay.addWidget(self.cmp_acct)
        cmp_lay.addWidget(self.cmp_5h)
        cmp_lay.addWidget(self.cmp_weekly)
        cmp_lay.addWidget(self.cmp_eta)
        cmp_lay.addWidget(self.cmp_early)
        cmp_lay.addStretch()
        cmp_lay.addWidget(self.btn_cmp_theme)
        cmp_lay.addWidget(self.btn_cmp_ref)
        self.compact_container.setVisible(False)
        outer.addWidget(self.compact_container)

        self.retranslate_ui()

    def _icon_btn(self, icon_name: str, tip_key: str) -> QPushButton:
        btn = QPushButton()
        btn.setProperty("iconName", icon_name)
        btn.setProperty("tipKey", tip_key)
        btn.setCursor(Qt.PointingHandCursor)
        btn.setFixedSize(25, 25)
        btn.setIconSize(QSize(14, 14))
        return btn

    def retranslate_ui(self) -> None:
        for b in self._header_btns + [self.btn_cmp_theme, self.btn_cmp_ref]:
            tip_key = b.property("tipKey")
            if tip_key:
                b.setToolTip(tr(tip_key))
        self.title_area.setToolTip(tr("title_compact_tip"))
        self.compact_container.setToolTip(tr("compact_expand_tip"))
        self._group_buttons["Gemini Models"].setText(tr("group_gemini"))
        self._group_buttons["Claude and GPT models"].setText(tr("group_claude"))
        self.lbl_login_msg.setText(tr("login_required"))
        self.btn_do_login.setText(tr("btn_login"))
        self.quota_cards.retranslate_ui()
        self.chart_panel.retranslate_ui()

    def _refresh_icons(self) -> None:
        pal = self._palette
        theme_icon_name = "theme_dark" if pal.is_light else "theme_light"
        self.btn_theme.setProperty("iconName", theme_icon_name)
        self.btn_cmp_theme.setProperty("iconName", theme_icon_name)
        for b in self._header_btns + [self.btn_cmp_theme, self.btn_cmp_ref]:
            name = b.property("iconName")
            if not name:
                continue
            color = pal.color_accent if (b is self.btn_pin and self._always_on_top) else pal.text_secondary
            b.setIcon(make_mono_icon(name, color, 16))
        self.btn_usable_close.setIcon(make_mono_icon("close", pal.color_ok, 12))
        self.btn_usable_close.setIconSize(QSize(10, 10))

    def apply_theme(self, palette: ThemePalette, font_scale: float = 1.0) -> None:
        self._palette = palette
        self._font_scale = font_scale
        fs = font_scale

        btn_qss = f"""
            QPushButton {{
                background-color: transparent;
                border: none;
                border-radius: 5px;
                padding: 0px;
            }}
            QPushButton:hover {{
                background-color: {palette.bg_hover};
            }}
        """
        for b in self._header_btns + [self.btn_cmp_theme, self.btn_cmp_ref]:
            b.setStyleSheet(btn_qss)
        self._update_pin_style()
        self._refresh_icons()

        self.lbl_acct_dot.setFont(make_font(10, bold=True, scale=fs))
        self.lbl_acct_email.setFont(make_font(10.5, bold=True, scale=fs))
        self.lbl_acct_email.setStyleSheet(f"color: {palette.text_primary};")
        self.lbl_tier_badge.setFont(make_font(8, bold=True, scale=fs))
        self.lbl_conn_dot.setFont(make_font(8, scale=fs))

        self.login_banner.setStyleSheet(
            f"QFrame {{ background-color: {palette.login_bg}; border: 1px solid {palette.login_border}; border-radius: 6px; }}"
        )
        self.lbl_login_msg.setFont(make_font(9, bold=True, scale=fs))
        self.lbl_login_msg.setStyleSheet(f"color: {palette.color_danger}; border: none; background: transparent;")
        self.btn_do_login.setFont(make_font(8.5, bold=True, scale=fs))
        self.btn_do_login.setStyleSheet(
            f"background-color: {palette.login_btn_bg}; color: {palette.text_primary}; border: none; border-radius: 4px; padding: 3px 10px;"
        )

        self.usable_banner.setStyleSheet(
            f"QFrame {{ background-color: {palette.color_ok_bg}; border: 1px solid {palette.color_ok_border}; border-radius: 6px; }}"
        )
        self.lbl_usable_msg.setFont(make_font(8.5, bold=True, scale=fs))
        self.lbl_usable_msg.setStyleSheet(f"color: {palette.color_ok}; border: none; background: transparent;")
        self.btn_usable_close.setStyleSheet("background: transparent; border: none; border-radius: 3px;")

        self.early_reset_btn.setFont(make_font(8.5, bold=True, scale=fs))
        self.early_reset_btn.setStyleSheet(
            f"""
            QPushButton {{
                background-color: {palette.color_gold_bg};
                color: {palette.color_gold};
                border: 1px solid {palette.color_gold_border};
                border-radius: 6px;
                padding: 4px 10px;
                text-align: left;
            }}
            QPushButton:hover {{
                background-color: {palette.color_gold_border};
                color: #FFFFFF;
            }}
            """
        )

        self.lbl_updated.setFont(make_font(8, scale=fs))
        self.lbl_updated.setStyleSheet(f"color: {palette.text_muted};")
        self.btn_warmup.setFont(make_font(8, scale=fs))
        self.btn_warmup.setStyleSheet(
            f"""
            QPushButton {{
                background: transparent;
                color: {palette.text_muted};
                border: none;
                border-radius: 4px;
                padding: 1px 4px;
            }}
            QPushButton:hover {{
                color: {palette.color_accent};
                background-color: {palette.bg_hover};
            }}
            """
        )

        self.cmp_dot.setFont(make_font(10, bold=True, scale=fs))
        self.cmp_acct.setFont(make_font(9.5, bold=True, scale=fs))
        self.cmp_acct.setStyleSheet(f"color: {palette.text_primary};")
        self.cmp_5h.setFont(make_font(10, bold=True, scale=fs))
        self.cmp_weekly.setFont(make_font(9.5, scale=fs))
        self.cmp_weekly.setStyleSheet(f"color: {palette.text_secondary};")
        self.cmp_eta.setFont(make_font(9, scale=fs))
        self.cmp_early.setFont(make_font(9.5, bold=True, scale=fs))
        self.cmp_early.setStyleSheet(f"color: {palette.color_gold};")

        self.retranslate_ui()
        self._refresh_group_buttons()
        self.quota_cards.apply_theme(palette, fs)
        self.chart_panel.apply_theme(palette, fs)
        self.update()

    def show_usable_recovery_banner(self, message: str) -> None:
        self.lbl_usable_msg.setText(message)
        self.usable_banner.setVisible(True)

    def _update_pin_style(self) -> None:
        pal = self._palette
        bg = pal.active_pill_bg if self._always_on_top else "transparent"
        self.btn_pin.setStyleSheet(
            f"""
            QPushButton {{
                background-color: {bg};
                border: none;
                border-radius: 5px;
            }}
            QPushButton:hover {{ background-color: {pal.bg_hover}; }}
            """
        )

    def _refresh_group_buttons(self) -> None:
        pal = self._palette
        for g_name, btn in self._group_buttons.items():
            active = g_name == self.config.selected_group
            btn.setFont(make_font(9, bold=active, scale=self._font_scale))
            if active:
                btn.setStyleSheet(
                    f"""
                    QPushButton {{
                        background-color: {pal.bg_card};
                        color: {pal.text_primary};
                        border: 1px solid {pal.border_strong};
                        border-radius: 6px;
                        padding: 3px 10px;
                    }}
                    """
                )
            else:
                btn.setStyleSheet(
                    f"""
                    QPushButton {{
                        background-color: transparent;
                        color: {pal.text_muted};
                        border: 1px solid transparent;
                        border-radius: 6px;
                        padding: 3px 10px;
                    }}
                    QPushButton:hover {{ color: {pal.text_secondary}; background-color: {pal.bg_hover}; }}
                    """
                )

    def _restore_geometry(self) -> None:
        geo = self.config.window_geometry
        if geo and all(k in geo for k in ("x", "y")):
            self.move(int(geo["x"]), int(geo["y"]))
        else:
            screen = QApplication.primaryScreen()
            if screen:
                avail = screen.availableGeometry()
                self.move(avail.right() - self._expanded_size[0] - 24, avail.top() + 28)
        self.resize(*self._expanded_size)

    def _save_current_geometry(self) -> None:
        if not self._compact:
            self._expanded_size = (self.width(), self.height())
        self.geometry_changed.emit(
            {
                "x": self.x(),
                "y": self.y(),
                "w": self._expanded_size[0],
                "h": self._expanded_size[1],
            }
        )

    def set_compact_mode(self, compact: bool) -> None:
        if not self._compact and compact:
            self._expanded_size = (self.width(), self.height())
        self._compact = compact
        self._apply_compact_state(save=True)

    def _apply_compact_state(self, save: bool = True) -> None:
        self.expanded_container.setVisible(not self._compact)
        self.compact_container.setVisible(self._compact)
        if self._compact:
            self.setMinimumSize(310, COMPACT_H)
            self.setMaximumSize(720, COMPACT_H + 10)
            self.resize(COMPACT_W, COMPACT_H)
            self.unsetCursor()
        else:
            self.setMinimumSize(360, 320)
            self.setMaximumSize(1400, 1100)
            self.resize(*self._expanded_size)
        if save:
            self.compact_toggled.emit(self._compact)
            self._save_current_geometry()
        self.update()

    def set_always_on_top(self, on_top: bool) -> None:
        self._always_on_top = on_top
        self._update_pin_style()
        self._refresh_icons()
        was_visible = self.isVisible()
        self._apply_window_flags(show=was_visible)

    def apply_opacity(self, opacity: float) -> None:
        self.setWindowOpacity(opacity)

    def _on_theme_clicked(self) -> None:
        new_theme = "dark" if self._palette.is_light else "light"
        self.theme_toggled.emit(new_theme)

    def _on_pin_clicked(self) -> None:
        self.set_always_on_top(not self._always_on_top)
        self.pin_toggled.emit(self._always_on_top)

    def _on_refresh_clicked(self) -> None:
        mods = QApplication.keyboardModifiers()
        shift_held = bool(mods & Qt.ShiftModifier)
        self.refresh_requested.emit(shift_held)

    def _on_group_clicked(self, group_name: str) -> None:
        if group_name != self.config.selected_group:
            self.config.selected_group = group_name
            self._refresh_group_buttons()
            self.group_changed.emit(group_name)

    def _hit_test_edges(self, pos: QPoint) -> Qt.Edges:
        if self._compact:
            return Qt.Edges()
        edges = Qt.Edges()
        w, h = self.width(), self.height()
        m = EDGE_MARGIN
        if pos.x() <= m:
            edges |= Qt.LeftEdge
        elif pos.x() >= w - m:
            edges |= Qt.RightEdge
        if pos.y() <= m:
            edges |= Qt.TopEdge
        elif pos.y() >= h - m:
            edges |= Qt.BottomEdge
        # Slightly wider hit area for the bottom-right corner grip
        if pos.x() >= w - 16 and pos.y() >= h - 16:
            edges = Qt.RightEdge | Qt.BottomEdge
        return edges

    def _cursor_for_edges(self, edges: Qt.Edges):
        left = bool(edges & Qt.LeftEdge)
        right = bool(edges & Qt.RightEdge)
        top = bool(edges & Qt.TopEdge)
        bottom = bool(edges & Qt.BottomEdge)
        if (left and top) or (right and bottom):
            return Qt.SizeFDiagCursor
        if (right and top) or (left and bottom):
            return Qt.SizeBDiagCursor
        if left or right:
            return Qt.SizeHorCursor
        if top or bottom:
            return Qt.SizeVerCursor
        return Qt.ArrowCursor

    def event(self, ev: QEvent) -> bool:  # noqa: N802
        if ev.type() == QEvent.HoverMove and not self._resize_edges and self._drag_pos is None:
            if self._compact:
                self.unsetCursor()
            else:
                edges = self._hit_test_edges(ev.position().toPoint())
                if edges:
                    self.setCursor(self._cursor_for_edges(edges))
                else:
                    self.unsetCursor()
        return super().event(ev)

    def paintEvent(self, event) -> None:  # noqa: N802
        pal = self._palette
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        r = self.rect().adjusted(1, 1, -1, -1)
        path = QPainterPath()
        path.addRoundedRect(r, 12, 12)
        p.fillPath(path, qcolor(pal.bg_dark, pal.bg_dark_alpha))
        p.setPen(QPen(qcolor(pal.border_window, 140 if pal.is_light else 120), 1.0))
        p.drawPath(path)

        # Subtle bottom-right diagonal resize grip ticks (expanded mode only)
        if not self._compact:
            grip_pen = QPen(qcolor(pal.text_muted, 130), 1.2, Qt.SolidLine, Qt.RoundCap)
            p.setPen(grip_pen)
            w, h = self.width(), self.height()
            p.drawLine(QPointF(w - 11, h - 5), QPointF(w - 5, h - 11))
            p.drawLine(QPointF(w - 7, h - 5), QPointF(w - 5, h - 7))

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if event.button() == Qt.LeftButton:
            local_pos = event.position().toPoint()
            global_pos = event.globalPosition().toPoint()
            edges = self._hit_test_edges(local_pos)
            if edges:
                self._resize_edges = edges
                self._resize_start_geo = QRect(self.geometry())
                self._resize_start_global = global_pos
                event.accept()
                return

            self._press_global_pos = global_pos
            self._drag_pos = global_pos - self.frameGeometry().topLeft()
            self._did_drag = False
            self._press_on_compact = self._compact
            self._press_on_title = (
                (not self._compact)
                and self.title_area.rect().contains(self.title_area.mapFrom(self, local_pos))
            )
            event.accept()

    def mouseMoveEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        global_pos = event.globalPosition().toPoint()
        if self._resize_edges and self._resize_start_geo is not None and self._resize_start_global is not None:
            delta = global_pos - self._resize_start_global
            geo = QRect(self._resize_start_geo)
            min_w, max_w = self.minimumWidth(), self.maximumWidth()
            min_h, max_h = self.minimumHeight(), self.maximumHeight()

            if self._resize_edges & Qt.RightEdge:
                geo.setWidth(max(min_w, min(max_w, geo.width() + delta.x())))
            elif self._resize_edges & Qt.LeftEdge:
                new_w = max(min_w, min(max_w, geo.width() - delta.x()))
                geo.setLeft(geo.right() - new_w + 1)

            if self._resize_edges & Qt.BottomEdge:
                geo.setHeight(max(min_h, min(max_h, geo.height() + delta.y())))
            elif self._resize_edges & Qt.TopEdge:
                new_h = max(min_h, min(max_h, geo.height() - delta.y()))
                geo.setTop(geo.bottom() - new_h + 1)

            self.setGeometry(geo)
            event.accept()
            return

        if self._drag_pos is not None and (event.buttons() & Qt.LeftButton):
            if not self._did_drag and self._press_global_pos is not None:
                if (global_pos - self._press_global_pos).manhattanLength() <= DRAG_THRESHOLD_PX:
                    event.accept()
                    return
                self._did_drag = True
            self.move(global_pos - self._drag_pos)
            event.accept()

    def mouseReleaseEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if self._resize_edges:
            self._resize_edges = Qt.Edges()
            self._resize_start_geo = None
            self._resize_start_global = None
            self._save_current_geometry()
            event.accept()
            return

        if self._drag_pos is not None:
            was_drag = self._did_drag
            on_title = self._press_on_title
            on_compact = self._press_on_compact
            self._drag_pos = None
            self._press_global_pos = None
            self._press_on_title = False
            self._press_on_compact = False
            self._did_drag = False
            if was_drag:
                self._save_current_geometry()
            elif on_title and not self._compact:
                self.set_compact_mode(True)
            elif on_compact and self._compact:
                self.set_compact_mode(False)
            event.accept()

    def resizeEvent(self, event) -> None:  # noqa: N802
        super().resizeEvent(event)
        if not self._compact and self.isVisible():
            self._expanded_size = (self.width(), self.height())

    # ---- Data binding ----
    def set_status_message(self, connected: bool, acp_pid: int | None, text: str) -> None:
        pal = self._palette
        self.lbl_conn_dot.setStyleSheet(f"color: {pal.color_ok if connected else pal.color_warn};")
        self.lbl_conn_dot.setToolTip(text)

    def set_logged_out(self, message: str | None = None) -> None:
        self.lbl_acct_email.setText(tr("not_signed_in"))
        self.lbl_tier_badge.setText("—")
        self.lbl_login_msg.setText(message or tr("login_required"))
        self.login_banner.setVisible(True)
        self.cmp_acct.setText(tr("not_signed_in"))
        self.cmp_5h.setText("—")
        self.cmp_weekly.setText("")
        self.cmp_eta.setText("")

    def update_view(
        self,
        account: AccountInfo,
        snapshot: UsageSnapshot | None,
        est_5h: BurnRateEstimate | None,
        est_weekly: BurnRateEstimate | None,
        series: list[AccountSeries],
        five_hour_bands: list[FiveHourBandSegment],
        reset_events: list[ResetEvent],
        early_reset_total: int,
        latest_early_reset: ResetEvent | None,
        last_warmup: WarmupRecord | None,
        t_min: float,
        t_max: float,
        acp_pid: int | None,
        connected: bool,
        status_text: str,
        now_ts: float | None = None,
    ) -> None:
        now = now_ts if now_ts is not None else time.time()
        pal = self._palette
        self.login_banner.setVisible(False)
        self._refresh_group_buttons()

        acct_col = series_color_for_theme(account.color_hex, pal.is_light).name()
        self.lbl_acct_dot.setStyleSheet(f"color: {acct_col};")
        self.lbl_acct_email.setText(short_account_label(account.email))
        self.lbl_acct_email.setToolTip(account.email)
        self.lbl_tier_badge.setText(account.tier_display)
        if account.effective_scale >= 4.5:
            self.lbl_tier_badge.setStyleSheet(
                f"""
                QLabel {{
                    background-color: {pal.ultra_badge_bg};
                    color: {pal.ultra_badge_text};
                    border: 1px solid {pal.ultra_badge_border};
                    border-radius: 5px;
                    padding: 1px 6px;
                }}
                """
            )
        else:
            self.lbl_tier_badge.setStyleSheet(
                f"""
                QLabel {{
                    background-color: {pal.pro_badge_bg};
                    color: {pal.pro_badge_text};
                    border: 1px solid {pal.pro_badge_border};
                    border-radius: 5px;
                    padding: 1px 6px;
                }}
                """
            )

        self.set_status_message(connected, acp_pid, status_text)

        scale = account.effective_scale
        sel_group = self.config.selected_group
        other_group = "Claude and GPT models" if sel_group == "Gemini Models" else "Gemini Models"
        b5 = snapshot.find_bucket(sel_group, "5h") if snapshot else None
        bw = snapshot.find_bucket(sel_group, "weekly") if snapshot else None

        # Set other group's status as tooltip on its inactive tab button
        ob5 = snapshot.find_bucket(other_group, "5h") if snapshot else None
        obw = snapshot.find_bucket(other_group, "weekly") if snapshot else None
        if obw is not None:
            if obw.disabled:
                self._group_buttons[other_group].setToolTip(tr("disabled"))
            else:
                o5_txt = (
                    tr("disabled")
                    if (ob5 and ob5.disabled)
                    else (format_scaled_pct(ob5.raw_remaining_pct, scale) if ob5 else "—")
                )
                self._group_buttons[other_group].setToolTip(
                    f"{tr('window_5h')} {o5_txt} · {tr('window_weekly')} {format_scaled_pct(obw.raw_remaining_pct, scale)}"
                )

        self.quota_cards.update_cards(
            b5,
            bw,
            scale,
            est_5h,
            est_weekly,
            now_ts=now,
            reset_time_format=self.config.reset_time_format,
        )

        # Early reset banner
        if early_reset_total > 0 and latest_early_reset is not None:
            win_lbl = tr("window_weekly") if latest_early_reset.bucket_window == "weekly" else tr("window_5h")
            g_short = tr("group_gemini") if latest_early_reset.model_group.startswith("Gemini") else tr("group_claude")
            p_s = format_scaled_pct(latest_early_reset.prev_raw_pct, latest_early_reset.scale_factor)
            c_s = format_scaled_pct(latest_early_reset.curr_raw_pct, latest_early_reset.scale_factor)
            early_s = format_duration_loc(latest_early_reset.early_by_sec)
            self.early_reset_btn.setText(
                f"◆  {tr('early_banner', count=early_reset_total, group=g_short, win=win_lbl, prev=p_s, curr=c_s, delta=early_s)}"
            )
            self.early_reset_btn.setVisible(True)
            self.cmp_early.setVisible(True)
            self.cmp_early.setToolTip(self.early_reset_btn.text())
        else:
            self.early_reset_btn.setVisible(False)
            self.cmp_early.setVisible(False)

        self.chart_panel.update_chart(
            series=series,
            five_hour_bands=five_hour_bands,
            reset_events=reset_events,
            mode=self.config.chart_mode,
            active_scale=scale,
            t_min=t_min,
            t_max=t_max,
        )

        # Minimal footer
        if snapshot is not None:
            upd = datetime.fromtimestamp(snapshot.ts).strftime("%H:%M")
            src = "JSON" if snapshot.source == "json" else "ACP"
            self.lbl_updated.setText(f"{upd} · {src}")
            self.lbl_updated.setToolTip(status_text)
        else:
            self.lbl_updated.setText("—")

        enabled_groups = [k for k, v in self.config.warmup_enabled_groups.items() if v]
        if enabled_groups:
            hrs = (
                f"{self.config.warmup_start_hour:02d}-{self.config.warmup_end_hour:02d}"
                if self.config.warmup_active_hours_enabled
                else tr("auto_24h")
            )
            self.btn_warmup.setText(tr("auto_on", hrs=hrs))
        else:
            self.btn_warmup.setText(tr("auto_off"))

        model_pairs = {
            g: self.config.get_warmup_model(g)
            for g in ("Gemini Models", "Claude and GPT models")
        }
        preview_tip = describe_warmup_preview(
            enabled_groups=self.config.warmup_enabled_groups,
            warmup_models=model_pairs,
            warmup_on_idle_100=self.config.warmup_on_idle_100,
            active_hours_enabled=self.config.warmup_active_hours_enabled,
            start_hour=self.config.warmup_start_hour,
            end_hour=self.config.warmup_end_hour,
            latest_snapshot=snapshot,
            now_ts=now,
        )
        self.btn_warmup.setToolTip(f"{preview_tip}\n({tr('auto_tip_suffix')})")

        # Compact mini-bar update
        self.cmp_dot.setStyleSheet(f"color: {acct_col};")
        self.cmp_acct.setText(short_account_label(account.email)[:10])
        if b5 and not b5.disabled:
            self.cmp_5h.setText(f"5h {format_scaled_pct(b5.raw_remaining_pct, scale)}")
            self.cmp_5h.setStyleSheet(f"color: {quota_color(b5.raw_remaining_pct, False, pal)};")
        elif b5 and b5.disabled:
            self.cmp_5h.setText(f"5h {tr('disabled')}")
            self.cmp_5h.setStyleSheet(f"color: {pal.text_muted};")
        else:
            self.cmp_5h.setText("5h —")

        if bw and not bw.disabled:
            w_prefix = "주" if tr("window_weekly") == "주간" else "W"
            self.cmp_weekly.setText(f"{w_prefix} {format_scaled_pct(bw.raw_remaining_pct, scale)}")
        else:
            self.cmp_weekly.setText("W —")

        if est_5h and est_5h.status == "burning" and est_5h.seconds_until_empty is not None:
            self.cmp_eta.setText(format_duration_compact(est_5h.seconds_until_empty))
            col = pal.color_danger if est_5h.will_exhaust_before_reset else pal.text_muted
            self.cmp_eta.setStyleSheet(f"color: {col};")
        elif b5 and b5.reset_ts is not None and b5.reset_ts > now:
            r_txt, r_tip = format_reset_label(b5.reset_ts, now, fmt=self.config.reset_time_format, compact=True)
            self.cmp_eta.setText(r_txt)
            self.cmp_eta.setToolTip(r_tip)
            self.cmp_eta.setStyleSheet(f"color: {pal.text_muted};")
        else:
            self.cmp_eta.setText("")
