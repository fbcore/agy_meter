"""System tray icon with dynamic remaining-quota ring and localized menu."""

from __future__ import annotations

from PySide6.QtCore import QRectF, Qt, Signal
from PySide6.QtGui import QAction, QColor, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QMenu, QSystemTrayIcon

from agy_meter.i18n import tr
from agy_meter.ui.theme import quota_color


def build_tray_icon(raw_pct: float | None, account_color: str = "#5B8DEF", disabled: bool = False) -> QIcon:
    size = 64
    pm = QPixmap(size, size)
    pm.fill(Qt.transparent)
    p = QPainter(pm)
    p.setRenderHint(QPainter.Antialiasing)

    p.setPen(Qt.NoPen)
    p.setBrush(QColor("#181B20"))
    p.drawEllipse(QRectF(4, 4, size - 8, size - 8))

    ring_rect = QRectF(9, 9, size - 18, size - 18)
    p.setPen(QPen(QColor("#2E3440"), 7.0))
    p.drawEllipse(ring_rect)

    if raw_pct is not None and not disabled:
        ratio = max(0.0, min(1.0, raw_pct / 100.0))
        arc_pen = QPen(QColor(quota_color(raw_pct, False)), 7.0)
        arc_pen.setCapStyle(Qt.RoundCap)
        p.setPen(arc_pen)
        p.drawArc(ring_rect, 90 * 16, int(-ratio * 360 * 16))

    p.setPen(Qt.NoPen)
    p.setBrush(QColor(account_color))
    p.drawEllipse(QRectF(23, 23, 18, 18))

    p.end()
    return QIcon(pm)


class MeterTrayIcon(QSystemTrayIcon):
    toggle_window_requested = Signal()
    toggle_compact_requested = Signal()
    toggle_theme_requested = Signal()
    refresh_requested = Signal()
    precision_refresh_requested = Signal()
    switch_account_requested = Signal()
    open_settings_requested = Signal(int)  # tab index
    quit_requested = Signal()

    def __init__(self, parent=None) -> None:
        super().__init__(parent)
        self.setIcon(build_tray_icon(None))
        self.setToolTip(tr("tray_starting"))

        menu = QMenu()
        self.act_toggle = QAction(menu)
        self.act_toggle.triggered.connect(self.toggle_window_requested.emit)
        menu.addAction(self.act_toggle)

        self.act_compact = QAction(menu)
        self.act_compact.triggered.connect(self.toggle_compact_requested.emit)
        menu.addAction(self.act_compact)

        self.act_theme = QAction(menu)
        self.act_theme.triggered.connect(self.toggle_theme_requested.emit)
        menu.addAction(self.act_theme)

        menu.addSeparator()

        self.act_refresh = QAction(menu)
        self.act_refresh.triggered.connect(self.refresh_requested.emit)
        menu.addAction(self.act_refresh)

        self.act_prec = QAction(menu)
        self.act_prec.triggered.connect(self.precision_refresh_requested.emit)
        menu.addAction(self.act_prec)

        self.act_switch = QAction(menu)
        self.act_switch.triggered.connect(self.switch_account_requested.emit)
        menu.addAction(self.act_switch)

        menu.addSeparator()

        self.act_resets = QAction(menu)
        self.act_resets.triggered.connect(lambda: self.open_settings_requested.emit(3))
        menu.addAction(self.act_resets)

        self.act_settings = QAction(menu)
        self.act_settings.triggered.connect(lambda: self.open_settings_requested.emit(0))
        menu.addAction(self.act_settings)

        menu.addSeparator()

        self.act_quit = QAction(menu)
        self.act_quit.triggered.connect(self.quit_requested.emit)
        menu.addAction(self.act_quit)

        self.setContextMenu(menu)
        self.activated.connect(self._on_activated)
        self.retranslate_ui()

    def retranslate_ui(self) -> None:
        self.act_toggle.setText(tr("tray_toggle"))
        self.act_compact.setText(tr("tray_compact"))
        self.act_theme.setText(tr("tray_theme"))
        self.act_refresh.setText(tr("tray_refresh"))
        self.act_prec.setText(tr("tray_precision"))
        self.act_switch.setText(tr("tray_switch"))
        self.act_resets.setText(tr("tray_resets"))
        self.act_settings.setText(tr("tray_settings"))
        self.act_quit.setText(tr("tray_quit"))

    def _on_activated(self, reason: QSystemTrayIcon.ActivationReason) -> None:
        if reason in (QSystemTrayIcon.Trigger, QSystemTrayIcon.DoubleClick):
            self.toggle_window_requested.emit()

    def update_status(
        self,
        raw_pct: float | None,
        account_color: str,
        tooltip: str,
        disabled: bool = False,
    ) -> None:
        self.setIcon(build_tray_icon(raw_pct, account_color, disabled))
        self.setToolTip(tooltip)
