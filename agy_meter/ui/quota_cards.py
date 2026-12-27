"""Minimalist quota cards with click-to-toggle absolute/remaining reset time."""

from __future__ import annotations

import time

from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QPainter, QPainterPath
from PySide6.QtWidgets import (
    QFrame,
    QHBoxLayout,
    QLabel,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from agy_meter.i18n import (
    format_absolute_time,
    format_duration_loc,
    format_reset_label,
    tr,
)
from agy_meter.storage.models import BucketReading, BurnRateEstimate
from agy_meter.ui.theme import (
    DARK_PALETTE,
    ThemePalette,
    format_max_pct,
    format_scaled_pct,
    make_font,
    qcolor,
    quota_color,
)


class _QuotaProgressBar(QWidget):
    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._palette = DARK_PALETTE
        self._ratio = 0.0
        self._color = DARK_PALETTE.color_ok
        self._disabled = False
        self.setFixedHeight(5)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)

    def apply_theme(self, palette: ThemePalette) -> None:
        self._palette = palette
        self.update()

    def set_value(self, raw_pct: float, disabled: bool = False) -> None:
        self._ratio = 0.0 if disabled else max(0.0, min(1.0, raw_pct / 100.0))
        self._color = quota_color(raw_pct, disabled, self._palette)
        self._disabled = disabled
        self.update()

    def paintEvent(self, event) -> None:  # noqa: N802
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        w = float(self.width())
        h = float(self.height())
        r = h / 2.0

        track = QPainterPath()
        track.addRoundedRect(0, 0, w, h, r, r)
        p.fillPath(track, qcolor(self._palette.track_bg, 255))

        if not self._disabled and self._ratio > 0.0:
            fw = max(h, w * self._ratio) if self._ratio > 0.005 else 0.0
            fill = QPainterPath()
            fill.addRoundedRect(0, 0, min(w, fw), h, r, r)
            p.fillPath(fill, qcolor(self._color, 235))


class SingleQuotaCard(QFrame):
    clicked = Signal(str)  # bucket_window

    def __init__(self, bucket_window: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.bucket_window = bucket_window
        self._palette = DARK_PALETTE
        self._font_scale = 1.0
        self.setCursor(Qt.PointingHandCursor)
        self.setObjectName("quotaCard")

        layout = QVBoxLayout(self)
        layout.setContentsMargins(11, 9, 11, 9)
        layout.setSpacing(4)

        # Row 1: Title | Reset time
        top_row = QHBoxLayout()
        top_row.setContentsMargins(0, 0, 0, 0)
        top_row.setSpacing(4)
        self.title_label = QLabel()
        self.reset_badge = QLabel("—")
        self.reset_badge.setAlignment(Qt.AlignRight | Qt.AlignVCenter)
        top_row.addWidget(self.title_label)
        top_row.addStretch()
        top_row.addWidget(self.reset_badge)
        layout.addLayout(top_row)

        # Row 2: Main percentage + "/ max" | Burn rate
        mid_row = QHBoxLayout()
        mid_row.setContentsMargins(0, 0, 0, 0)
        mid_row.setSpacing(4)
        self.pct_label = QLabel("—")
        self.max_label = QLabel("")
        self.max_label.setAlignment(Qt.AlignBottom | Qt.AlignLeft)
        self.rate_label = QLabel("")
        self.rate_label.setAlignment(Qt.AlignBottom | Qt.AlignRight)
        mid_row.addWidget(self.pct_label)
        mid_row.addWidget(self.max_label)
        mid_row.addStretch()
        mid_row.addWidget(self.rate_label)
        layout.addLayout(mid_row)

        # Row 3: Slim bar
        self.bar = _QuotaProgressBar()
        layout.addWidget(self.bar)

        # Row 4: Minimal ETA line
        self.eta_label = QLabel()
        self.eta_label.setWordWrap(False)
        layout.addWidget(self.eta_label)

        self.retranslate_ui()
        self.apply_theme(self._palette, self._font_scale)

    def retranslate_ui(self) -> None:
        key = "window_5h_long" if self.bucket_window == "5h" else "window_weekly_long"
        self.title_label.setText(tr(key))
        self.setToolTip(tr("card_toggle_tip"))

    def apply_theme(self, palette: ThemePalette, font_scale: float = 1.0) -> None:
        self._palette = palette
        self._font_scale = font_scale
        self.title_label.setFont(make_font(9, bold=True, scale=font_scale))
        self.reset_badge.setFont(make_font(9, scale=font_scale))
        self.pct_label.setFont(make_font(19, bold=True, scale=font_scale))
        self.max_label.setFont(make_font(9, scale=font_scale))
        self.rate_label.setFont(make_font(8.5, scale=font_scale))
        self.eta_label.setFont(make_font(8.5, scale=font_scale))
        self.title_label.setStyleSheet(f"color: {palette.text_secondary}; border: none; background: transparent;")
        self.max_label.setStyleSheet(f"color: {palette.text_muted}; padding-bottom: 2px; border: none; background: transparent;")
        self.rate_label.setStyleSheet(f"color: {palette.text_muted}; padding-bottom: 2px; border: none; background: transparent;")
        self.reset_badge.setStyleSheet(f"color: {palette.text_secondary}; border: none; background: transparent;")
        self.eta_label.setStyleSheet(f"color: {palette.text_muted}; border: none; background: transparent;")
        self.bar.apply_theme(palette)
        self.setStyleSheet(
            f"""
            QFrame#quotaCard {{
                background-color: {palette.bg_card};
                border: 1px solid {palette.border_subtle};
                border-radius: 8px;
            }}
            QFrame#quotaCard:hover {{
                border: 1px solid {palette.border_strong};
            }}
            """
        )

    def mousePressEvent(self, event) -> None:  # noqa: N802
        if event.button() == Qt.LeftButton:
            self.clicked.emit(self.bucket_window)
        super().mousePressEvent(event)

    def update_data(
        self,
        bucket: BucketReading | None,
        scale_factor: float,
        estimate: BurnRateEstimate | None,
        now_ts: float | None = None,
        reset_time_format: str = "absolute",
    ) -> None:
        now = now_ts if now_ts is not None else time.time()
        pal = self._palette
        self.retranslate_ui()

        if bucket is None:
            self.pct_label.setText("—")
            self.pct_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
            self.max_label.setText("")
            self.rate_label.setText("")
            self.reset_badge.setText("—")
            self.eta_label.setText(tr("no_data"))
            self.eta_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
            self.bar.set_value(0.0, disabled=True)
            return

        if bucket.disabled:
            self.pct_label.setText(tr("disabled"))
            self.pct_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
            self.max_label.setText("")
            self.rate_label.setText("")
            self.reset_badge.setText(tr("weekly_exhausted"))
            self.reset_badge.setStyleSheet(f"color: {pal.color_danger}; border: none; background: transparent;")
            self.eta_label.setText(tr("weekly_exhausted_sub"))
            self.eta_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
            self.bar.set_value(0.0, disabled=True)
            self.setToolTip(tr("weekly_exhausted_sub"))
            return

        color = quota_color(bucket.raw_remaining_pct, False, pal)
        self.pct_label.setText(format_scaled_pct(bucket.raw_remaining_pct, scale_factor))
        self.pct_label.setStyleSheet(f"color: {color}; border: none; background: transparent;")
        self.max_label.setText(f"/ {format_max_pct(scale_factor)}")
        self.bar.set_value(bucket.raw_remaining_pct, disabled=False)

        reset_txt, reset_tip = format_reset_label(
            bucket.reset_ts, now, fmt=reset_time_format, compact=True
        )
        self.reset_badge.setText(reset_txt)
        if bucket.reset_ts is None:
            self.reset_badge.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
        elif bucket.reset_ts <= now:
            self.reset_badge.setStyleSheet(f"color: {pal.color_warn}; border: none; background: transparent;")
        else:
            self.reset_badge.setStyleSheet(f"color: {pal.text_secondary}; border: none; background: transparent;")

        tip_parts = [reset_tip]
        if scale_factor > 1.01:
            tip_parts.append(tr("tooltip_raw", pct=f"{bucket.raw_remaining_pct:.0f}%"))
        tip_parts.append(tr("card_toggle_tip"))
        self.setToolTip("\n".join(tip_parts))

        if estimate is None or estimate.status == "insufficient_data":
            self.rate_label.setText("")
            self.eta_label.setText(tr("pending_trend"))
            self.eta_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
        elif estimate.status == "depleted":
            self.rate_label.setText("")
            self.eta_label.setText(tr("depleted"))
            self.eta_label.setStyleSheet(f"color: {pal.color_danger}; border: none; background: transparent;")
        elif estimate.status == "idle":
            self.rate_label.setText("0%/h")
            self.eta_label.setText(tr("idle_no_burn"))
            self.eta_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")
        elif estimate.status == "burning" and estimate.eta_ts is not None:
            self.rate_label.setText(f"-{estimate.burn_rate_per_hour:.1f}%/h")
            eta_clock = format_absolute_time(estimate.eta_ts, now, compact=True)
            if estimate.will_exhaust_before_reset and bucket.reset_ts is not None:
                before_sec = max(0.0, bucket.reset_ts - estimate.eta_ts)
                self.eta_label.setText(
                    tr("eta_before_reset", clock=eta_clock, delta=format_duration_loc(before_sec))
                )
                eta_col = pal.color_danger if (estimate.eta_ts - now) < 3600 else pal.color_warn
                self.eta_label.setStyleSheet(f"color: {eta_col}; border: none; background: transparent;")
            else:
                self.eta_label.setText(tr("eta_safe"))
                self.eta_label.setStyleSheet(f"color: {pal.color_ok}; border: none; background: transparent;")
        else:
            self.rate_label.setText("")
            self.eta_label.setText("—")
            self.eta_label.setStyleSheet(f"color: {pal.text_muted}; border: none; background: transparent;")


class QuotaCardsPanel(QWidget):
    reset_format_toggle_requested = Signal()

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        layout = QHBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(8)

        self.card_5h = SingleQuotaCard("5h")
        self.card_weekly = SingleQuotaCard("weekly")
        self.card_5h.clicked.connect(lambda _w: self.reset_format_toggle_requested.emit())
        self.card_weekly.clicked.connect(lambda _w: self.reset_format_toggle_requested.emit())

        layout.addWidget(self.card_5h, 1)
        layout.addWidget(self.card_weekly, 1)

    def apply_theme(self, palette: ThemePalette, font_scale: float = 1.0) -> None:
        self.card_5h.apply_theme(palette, font_scale)
        self.card_weekly.apply_theme(palette, font_scale)

    def retranslate_ui(self) -> None:
        self.card_5h.retranslate_ui()
        self.card_weekly.retranslate_ui()

    def update_cards(
        self,
        bucket_5h: BucketReading | None,
        bucket_weekly: BucketReading | None,
        scale_factor: float,
        est_5h: BurnRateEstimate | None,
        est_weekly: BurnRateEstimate | None,
        now_ts: float | None = None,
        reset_time_format: str = "absolute",
    ) -> None:
        self.card_5h.update_data(bucket_5h, scale_factor, est_5h, now_ts, reset_time_format)
        self.card_weekly.update_data(bucket_weekly, scale_factor, est_weekly, now_ts, reset_time_format)
