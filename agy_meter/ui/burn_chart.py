"""Minimalist interactive chart: Weekly total axis (100/500/2000%) + 5h highlight band."""

from __future__ import annotations

import math
from datetime import datetime

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QColor, QMouseEvent, QPainter, QPainterPath, QPen
from PySide6.QtWidgets import (
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from agy_meter.i18n import format_duration_loc, tr
from agy_meter.storage.models import (
    AccountSeries,
    FiveHourBandSegment,
    ResetEvent,
    SeriesPoint,
    short_account_label,
)
from agy_meter.ui.theme import (
    DARK_PALETTE,
    ThemePalette,
    format_scaled_pct,
    make_font,
    qcolor,
    series_color_for_theme,
)


def _nice_max(value: float, minimum: float = 10.0) -> float:
    if value <= minimum:
        return minimum
    exp = math.floor(math.log10(value))
    base = 10 ** exp
    frac = value / base
    if frac <= 1.2:
        nice = 1.2 * base
    elif frac <= 2.0:
        nice = 2.0 * base
    elif frac <= 2.5:
        nice = 2.5 * base
    elif frac <= 5.0:
        nice = 5.0 * base
    else:
        nice = 10.0 * base
    return max(minimum, nice)


class _ChartCanvas(QWidget):
    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setMouseTracking(True)
        self.setMinimumHeight(95)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding)
        self._palette = DARK_PALETTE
        self._font_scale = 1.0
        self._series: list[AccountSeries] = []
        self._five_hour_bands: list[FiveHourBandSegment] = []
        self._hidden_accounts: set[str] = set()
        self._reset_events: list[ResetEvent] = []
        self._mode = "remaining"
        self._active_scale = 1.0
        self._t_min = 0.0
        self._t_max = 1.0
        self._hover_pos: QPointF | None = None

    def apply_theme(self, palette: ThemePalette, font_scale: float = 1.0) -> None:
        self._palette = palette
        self._font_scale = font_scale
        self.update()

    def set_data(
        self,
        series: list[AccountSeries],
        five_hour_bands: list[FiveHourBandSegment],
        reset_events: list[ResetEvent],
        mode: str,
        active_scale: float,
        t_min: float,
        t_max: float,
        hidden_accounts: set[str],
    ) -> None:
        self._series = series
        self._five_hour_bands = five_hour_bands
        self._reset_events = reset_events
        self._mode = mode
        self._active_scale = active_scale
        self._t_min = t_min
        self._t_max = max(t_min + 60.0, t_max)
        self._hidden_accounts = hidden_accounts
        self.update()

    def mouseMoveEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        self._hover_pos = event.position()
        self.update()

    def leaveEvent(self, event) -> None:  # noqa: N802
        self._hover_pos = None
        self.update()

    def _visible_series(self) -> list[AccountSeries]:
        return [s for s in self._series if s.account_email not in self._hidden_accounts]

    def _compute_y_max(self, visible: list[AccountSeries]) -> tuple[float, int]:
        if self._mode == "remaining":
            max_scale = max(
                [s.scale_factor for s in visible] + [self._active_scale],
                default=1.0,
            )
            data_max = max(
                (pt.value for s in visible for seg in s.segments for pt in seg),
                default=100.0,
            )
            band_max = max((b.ceil_scaled_pct for b in self._five_hour_bands), default=0.0)
            peak = max(data_max, band_max)
            if max_scale >= 19.5 or peak > 505.0:
                return 2000.0, 4
            if max_scale >= 4.5 or peak > 105.0:
                return 500.0, 5
            return 100.0, 4

        vals = [pt.value for s in visible for seg in s.segments for pt in seg]
        max_val = max(vals, default=0.0)
        return _nice_max(max_val * 1.2, minimum=10.0), 4

    def paintEvent(self, event) -> None:  # noqa: N802
        pal = self._palette
        fs = self._font_scale
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)

        rect = QRectF(self.rect())
        p.setPen(QPen(qcolor(pal.border_window, 75 if pal.is_light else 55), 1.0))
        p.setBrush(qcolor(pal.bg_card, pal.bg_card_alpha))
        p.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), 8, 8)

        pad_l = 48.0 * max(1.0, fs * 0.94)
        pad_r = 12.0
        pad_t = 14.0
        pad_b = 24.0 * max(1.0, fs * 0.92)
        plot = QRectF(
            pad_l,
            pad_t,
            max(10.0, rect.width() - pad_l - pad_r),
            max(10.0, rect.height() - pad_t - pad_b),
        )

        visible = self._visible_series()
        has_points = any(seg for s in visible for seg in s.segments)
        y_max, steps = self._compute_y_max(visible)

        def x_of(ts: float) -> float:
            ratio = (ts - self._t_min) / max(1.0, self._t_max - self._t_min)
            return plot.left() + ratio * plot.width()

        def y_of(val: float) -> float:
            ratio = max(0.0, min(1.0, val / max(1e-6, y_max)))
            return plot.bottom() - ratio * plot.height()

        # Subtle horizontal grid lines & Y-axis labels
        grid_alpha = 18 if pal.is_light else 16
        grid_pen = QPen(qcolor(pal.grid_color, grid_alpha), 1.0)
        p.setFont(make_font(8.5, scale=fs))
        for i in range(steps + 1):
            val = (y_max / steps) * i
            yy = y_of(val)
            p.setPen(grid_pen)
            p.drawLine(QPointF(plot.left(), yy), QPointF(plot.right(), yy))
            p.setPen(qcolor(pal.text_muted, 240))
            txt = f"{val:.0f}%" if self._mode == "remaining" else f"{val:.0f}"
            p.drawText(
                QRectF(2.0, yy - 9.0, pad_l - 8.0, 18.0),
                Qt.AlignRight | Qt.AlignVCenter,
                txt,
            )

        # Reference tier line (Pro 100% on 500% chart, Ultra 5x 500% on 2000% chart)
        if self._mode == "remaining" and y_max > 150.0:
            ref_val = 500.0 if y_max >= 1500.0 else 100.0
            ref_label = "500%" if y_max >= 1500.0 else "100%"
            yr = y_of(ref_val)
            p.setPen(QPen(qcolor(pal.text_muted, 95), 1.0, Qt.DotLine))
            p.drawLine(QPointF(plot.left(), yr), QPointF(plot.right(), yr))
            p.setPen(qcolor(pal.text_muted, 175))
            p.drawText(QRectF(plot.left() + 4, yr - 14, 48, 12), Qt.AlignLeft | Qt.AlignBottom, ref_label)

        # X-axis timestamps
        p.setPen(qcolor(pal.text_muted, 230))
        x_ticks = 4
        span_sec = self._t_max - self._t_min
        time_fmt = "%m/%d %H:%M" if span_sec > 36 * 3600 else "%H:%M"
        for i in range(x_ticks + 1):
            ts = self._t_min + (span_sec / x_ticks) * i
            xx = x_of(ts)
            txt = datetime.fromtimestamp(ts).strftime(time_fmt)
            tw = 80.0
            tx = max(2.0, min(rect.width() - tw - 2.0, xx - tw / 2.0))
            p.drawText(QRectF(tx, plot.bottom() + 5.0, tw, 18.0), Qt.AlignHCenter | Qt.AlignTop, txt)

        # 5-hour horizontal highlight band (behind curve, remaining mode)
        if self._mode == "remaining" and self._five_hour_bands:
            p.save()
            p.setClipRect(plot)
            for band in self._five_hour_bands:
                if band.account_email and band.account_email in self._hidden_accounts:
                    continue
                bx1 = x_of(band.t_start)
                bx2 = x_of(band.t_end)
                if bx2 <= bx1:
                    continue
                by_top = y_of(band.ceil_scaled_pct)
                by_bot = y_of(band.floor_scaled_pct)
                bh = max(2.0, by_bot - by_top)
                band_rect = QRectF(bx1, by_top, bx2 - bx1, bh)

                fill_alpha = 24 if band.is_current else 12
                if pal.is_light:
                    fill_alpha = 26 if band.is_current else 12
                p.setPen(Qt.NoPen)
                p.setBrush(qcolor(pal.band_5h_fill, fill_alpha))
                p.drawRect(band_rect)

                # Thin top edge
                p.setPen(QPen(qcolor(pal.band_5h_line, 65 if band.is_current else 35), 1.0))
                p.drawLine(QPointF(bx1, by_top), QPointF(bx2, by_top))

                # Crisp dashed bottom floor line (touching this line = 5h exhausted!)
                floor_alpha = 190 if band.is_current else 95
                p.setPen(QPen(qcolor(pal.band_5h_line, floor_alpha), 1.3, Qt.DashLine))
                p.drawLine(QPointF(bx1, by_bot), QPointF(bx2, by_bot))

                if band.is_current and (bx2 - bx1) > 70:
                    lbl = tr("band_5h_label", pct=f"{band.floor_scaled_pct:.0f}%")
                    p.setFont(make_font(8, scale=fs))
                    p.setPen(qcolor(pal.band_5h_line, 225))
                    ly = by_bot + 2.0 if by_bot + 14.0 <= plot.bottom() else by_bot - 14.0
                    p.drawText(
                        QRectF(plot.left(), ly, plot.width() - 4.0, 12.0),
                        Qt.AlignRight | Qt.AlignVCenter,
                        lbl,
                    )
            p.restore()

        # Reset event markers
        visible_events = [
            e
            for e in self._reset_events
            if e.account_email not in self._hidden_accounts and self._t_min <= e.ts <= self._t_max
        ]
        for ev in visible_events:
            xx = x_of(ev.ts)
            if ev.kind == "early_reset":
                p.setPen(QPen(qcolor(pal.color_gold, 210), 1.3, Qt.DashLine))
                p.drawLine(QPointF(xx, plot.top()), QPointF(xx, plot.bottom()))
                diamond = QPainterPath()
                cy = plot.top() + 1.0
                r = 4.5
                diamond.moveTo(xx, cy - r)
                diamond.lineTo(xx + r, cy)
                diamond.lineTo(xx, cy + r)
                diamond.lineTo(xx - r, cy)
                diamond.closeSubpath()
                p.fillPath(diamond, qcolor(pal.color_gold, 255))
            else:
                p.setPen(QPen(qcolor(pal.text_muted, 80), 1.0, Qt.DotLine))
                p.drawLine(QPointF(xx, plot.top()), QPointF(xx, plot.bottom()))

        if not has_points:
            p.setFont(make_font(9.5, scale=fs))
            p.setPen(qcolor(pal.text_muted, 215))
            p.drawText(plot, Qt.AlignCenter, tr("chart_empty"))
            return

        # Clip to plot region for series curves
        p.save()
        p.setClipRect(plot.adjusted(-3, -6, 3, 6))

        for s in visible:
            base_color = series_color_for_theme(s.color_hex, pal.is_light)
            line_pen = QPen(base_color, 2.0)
            line_pen.setJoinStyle(Qt.RoundJoin)
            line_pen.setCapStyle(Qt.RoundCap)

            for seg in s.segments:
                if not seg:
                    continue
                if len(seg) == 1:
                    pt = seg[0]
                    p.setPen(Qt.NoPen)
                    p.setBrush(base_color)
                    p.drawEllipse(QPointF(x_of(pt.ts), y_of(pt.value)), 3.0, 3.0)
                    continue

                path = QPainterPath()
                path.moveTo(x_of(seg[0].ts), y_of(seg[0].value))
                for pt in seg[1:]:
                    path.lineTo(x_of(pt.ts), y_of(pt.value))

                if self._mode == "burn_rate":
                    fill_path = QPainterPath(path)
                    fill_path.lineTo(x_of(seg[-1].ts), plot.bottom())
                    fill_path.lineTo(x_of(seg[0].ts), plot.bottom())
                    fill_path.closeSubpath()
                    fill_c = QColor(base_color)
                    fill_c.setAlpha(20)
                    p.fillPath(fill_path, fill_c)

                p.setPen(line_pen)
                p.setBrush(Qt.NoBrush)
                p.drawPath(path)

                last = seg[-1]
                p.setPen(Qt.NoPen)
                p.setBrush(base_color)
                p.drawEllipse(QPointF(x_of(last.ts), y_of(last.value)), 2.8, 2.8)

            if self._mode == "remaining" and len(s.projection) == 2:
                (t0, v0), (t1, v1) = s.projection
                proj_c = QColor(base_color)
                proj_c.setAlpha(155)
                p.setPen(QPen(proj_c, 1.5, Qt.DashLine))
                p.drawLine(QPointF(x_of(t0), y_of(v0)), QPointF(x_of(t1), y_of(v1)))

        p.restore()

        if self._hover_pos is not None and plot.contains(self._hover_pos):
            self._draw_hover(p, plot, rect, visible, visible_events, x_of, y_of)

    def _draw_hover(
        self,
        p: QPainter,
        plot: QRectF,
        rect: QRectF,
        visible: list[AccountSeries],
        visible_events: list[ResetEvent],
        x_of,
        y_of,
    ) -> None:
        pal = self._palette
        hx = self._hover_pos.x()

        near_early: ResetEvent | None = None
        best_ev_dist = 14.0
        for ev in visible_events:
            if ev.kind != "early_reset":
                continue
            d = abs(x_of(ev.ts) - hx)
            if d < best_ev_dist:
                best_ev_dist = d
                near_early = ev

        best_pt: tuple[AccountSeries, SeriesPoint] | None = None
        best_dist = 28.0
        for s in visible:
            for seg in s.segments:
                for pt in seg:
                    d = abs(x_of(pt.ts) - hx)
                    if d < best_dist:
                        best_dist = d
                        best_pt = (s, pt)

        if near_early is None and best_pt is None:
            return

        anchor_x = x_of(near_early.ts) if near_early is not None else x_of(best_pt[1].ts)
        p.setPen(QPen(qcolor(pal.crosshair_color, 95), 1.0, Qt.DashLine))
        p.drawLine(QPointF(anchor_x, plot.top()), QPointF(anchor_x, plot.bottom()))

        lines: list[tuple[str, QColor]] = []
        if near_early is not None:
            dt_s = datetime.fromtimestamp(near_early.ts).strftime("%m/%d %H:%M")
            prev_s = format_scaled_pct(near_early.prev_raw_pct, near_early.scale_factor)
            curr_s = format_scaled_pct(near_early.curr_raw_pct, near_early.scale_factor)
            lines.append((tr("tooltip_early_reset"), QColor(pal.color_gold)))
            lines.append((f"{short_account_label(near_early.account_email)} · {dt_s}", QColor(pal.text_primary)))
            change_line = f"{prev_s} → {curr_s}"
            if near_early.scale_factor > 1.01:
                change_line += f" ({tr('tooltip_raw', pct=f'{near_early.prev_raw_pct:.0f}→{near_early.curr_raw_pct:.0f}%')})"
            lines.append((change_line, QColor(pal.text_secondary)))
            lines.append(
                (tr("tooltip_earlier_by", delta=format_duration_loc(near_early.early_by_sec)), QColor(pal.color_gold))
            )

        if best_pt is not None:
            s, pt = best_pt
            sc = series_color_for_theme(s.color_hex, pal.is_light)
            p.setPen(QPen(qcolor("#FFFFFF" if not pal.is_light else "#14171C", 220), 1.5))
            p.setBrush(sc)
            p.drawEllipse(QPointF(x_of(pt.ts), y_of(pt.value)), 4.0, 4.0)
            dt_s = datetime.fromtimestamp(pt.ts).strftime("%m/%d %H:%M")
            if near_early is not None:
                lines.append(("─────────", QColor(pal.text_muted)))
            lines.append((f"{short_account_label(s.account_email)} · {dt_s}", sc))
            rem_line = tr("tooltip_remaining", pct=format_scaled_pct(pt.raw_pct, pt.scale_factor))
            if pt.scale_factor > 1.01:
                rem_line += f" ({tr('tooltip_raw', pct=f'{pt.raw_pct:.0f}%')})"
            lines.append((rem_line, QColor(pal.text_primary)))
            if self._mode == "remaining":
                for b in self._five_hour_bands:
                    if b.t_start <= pt.ts <= b.t_end and (not b.account_email or b.account_email == s.account_email):
                        lines.append((tr("tooltip_5h_floor", pct=f"{b.floor_scaled_pct:.0f}%"), QColor(pal.band_5h_line)))
                        break
            rate_val = pt.burn_rate_per_hour or 0.0
            lines.append((tr("tooltip_rate", rate=f"{rate_val:.1f}%"), QColor(pal.text_secondary)))

        p.setFont(make_font(8.5, scale=self._font_scale))
        fm = p.fontMetrics()
        line_h = fm.height() + 2
        box_w = max(fm.horizontalAdvance(t) for t, _ in lines) + 18
        box_h = len(lines) * line_h + 12

        tx = anchor_x + 10
        if tx + box_w > rect.right() - 4:
            tx = anchor_x - box_w - 10
        tx = max(rect.left() + 4, tx)
        ty = plot.top() + 4
        if ty + box_h > plot.bottom():
            ty = plot.bottom() - box_h

        tip_rect = QRectF(tx, ty, box_w, box_h)
        border_c = qcolor(pal.color_gold if near_early else pal.border_window, 180)
        p.setPen(QPen(border_c, 1.0))
        p.setBrush(qcolor(pal.bg_tooltip, 248))
        p.drawRoundedRect(tip_rect, 6, 6)

        y_cur = ty + 6
        for text, col in lines:
            p.setPen(col)
            p.drawText(QRectF(tx + 9, y_cur, box_w - 18, line_h), Qt.AlignLeft | Qt.AlignVCenter, text)
            y_cur += line_h


class BurnChartPanel(QWidget):
    mode_changed = Signal(str)
    range_changed = Signal(str)

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._palette = DARK_PALETTE
        self._font_scale = 1.0
        self._hidden_accounts: set[str] = set()
        self._last_args: tuple | None = None
        self._mode = "remaining"
        self._range_key = "5h"

        root = QVBoxLayout(self)
        root.setContentsMargins(0, 0, 0, 0)
        root.setSpacing(5)

        ctrl = QHBoxLayout()
        ctrl.setContentsMargins(0, 0, 0, 0)
        ctrl.setSpacing(3)

        self.btn_mode_rem = self._make_pill("", lambda: self._on_mode("remaining"))
        self.btn_mode_rate = self._make_pill("", lambda: self._on_mode("burn_rate"))
        ctrl.addWidget(self.btn_mode_rem)
        ctrl.addWidget(self.btn_mode_rate)
        ctrl.addStretch()

        self._range_buttons: dict[str, QPushButton] = {}
        for key, label in (("1h", "1H"), ("5h", "5H"), ("24h", "24H"), ("7d", "7D"), ("all", "ALL")):
            btn = self._make_pill(label, lambda k=key: self._on_range(k))
            self._range_buttons[key] = btn
            ctrl.addWidget(btn)
        root.addLayout(ctrl)

        self.legend_layout = QHBoxLayout()
        self.legend_layout.setContentsMargins(2, 0, 2, 0)
        self.legend_layout.setSpacing(5)
        self.legend_widget = QWidget()
        self.legend_widget.setLayout(self.legend_layout)
        self.legend_widget.setVisible(False)
        root.addWidget(self.legend_widget)

        self.canvas = _ChartCanvas()
        root.addWidget(self.canvas, 1)

        self.retranslate_ui()
        self._refresh_button_styles()

    def retranslate_ui(self) -> None:
        self.btn_mode_rem.setText(tr("chart_quota"))
        self.btn_mode_rate.setText(tr("chart_rate"))

    def apply_theme(self, palette: ThemePalette, font_scale: float = 1.0) -> None:
        self._palette = palette
        self._font_scale = font_scale
        self.retranslate_ui()
        self._refresh_button_styles()
        self.canvas.apply_theme(palette, font_scale)
        if self._last_args is not None:
            self.update_chart(*self._last_args)

    def _make_pill(self, text: str, cb) -> QPushButton:
        btn = QPushButton(text)
        btn.setCursor(Qt.PointingHandCursor)
        btn.setFont(make_font(8.5, scale=self._font_scale))
        btn.clicked.connect(cb)
        return btn

    def _style_pill(self, btn: QPushButton, active: bool) -> None:
        pal = self._palette
        btn.setFont(make_font(8.5, bold=active, scale=self._font_scale))
        if active:
            btn.setStyleSheet(
                f"""
                QPushButton {{
                    background-color: {pal.active_pill_bg};
                    color: {pal.color_accent};
                    border: 1px solid {pal.active_pill_border};
                    border-radius: 5px;
                    padding: 2px 7px;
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
                    border-radius: 5px;
                    padding: 2px 7px;
                }}
                QPushButton:hover {{
                    color: {pal.text_primary};
                    background-color: {pal.bg_hover};
                }}
                """
            )

    def _refresh_button_styles(self) -> None:
        self._style_pill(self.btn_mode_rem, self._mode == "remaining")
        self._style_pill(self.btn_mode_rate, self._mode == "burn_rate")
        for key, btn in self._range_buttons.items():
            self._style_pill(btn, self._range_key == key)

    def set_state(self, mode: str, range_key: str) -> None:
        self._mode = mode
        self._range_key = range_key
        self._refresh_button_styles()

    def _on_mode(self, mode: str) -> None:
        if mode != self._mode:
            self._mode = mode
            self._refresh_button_styles()
            self.mode_changed.emit(mode)

    def _on_range(self, range_key: str) -> None:
        if range_key != self._range_key:
            self._range_key = range_key
            self._refresh_button_styles()
            self.range_changed.emit(range_key)

    def _toggle_account(self, email: str) -> None:
        if email in self._hidden_accounts:
            self._hidden_accounts.remove(email)
        else:
            self._hidden_accounts.add(email)
        if self._last_args is not None:
            self.update_chart(*self._last_args)

    def _rebuild_legend(self, series: list[AccountSeries], has_early_resets: bool) -> None:
        pal = self._palette
        while self.legend_layout.count():
            item = self.legend_layout.takeAt(0)
            w = item.widget()
            if w is not None:
                w.hide()
                w.setParent(None)
                w.deleteLater()

        # Minimalist: show legend only when multiple accounts exist or early resets exist
        if len(series) <= 1 and not has_early_resets:
            self.legend_widget.setVisible(False)
            return

        for s in series:
            hidden = s.account_email in self._hidden_accounts
            tag = short_account_label(s.account_email)
            if s.scale_factor > 1.01:
                scale_i = int(s.scale_factor) if float(s.scale_factor).is_integer() else s.scale_factor
                tag += f" {scale_i}x"
            btn = QPushButton(f"● {tag}")
            btn.setCursor(Qt.PointingHandCursor)
            btn.setFont(make_font(8, bold=not hidden, scale=self._font_scale))
            adapted = series_color_for_theme(s.color_hex, pal.is_light).name()
            col = pal.text_muted if hidden else adapted
            btn.setStyleSheet(
                f"""
                QPushButton {{
                    background-color: transparent;
                    color: {col};
                    border: 1px solid {pal.border_subtle};
                    border-radius: 8px;
                    padding: 1px 6px;
                }}
                QPushButton:hover {{
                    border-color: {pal.border_strong};
                }}
                """
            )
            btn.clicked.connect(lambda _=False, e=s.account_email: self._toggle_account(e))
            self.legend_layout.addWidget(btn)

        if has_early_resets:
            badge = QLabel(f"◆ {tr('legend_early_reset')}")
            badge.setFont(make_font(8, bold=True, scale=self._font_scale))
            badge.setStyleSheet(f"color: {pal.color_gold}; padding-left: 4px;")
            self.legend_layout.addWidget(badge)

        self.legend_layout.addStretch()
        self.legend_widget.setVisible(True)

    def update_chart(
        self,
        series: list[AccountSeries],
        five_hour_bands: list[FiveHourBandSegment],
        reset_events: list[ResetEvent],
        mode: str,
        active_scale: float,
        t_min: float,
        t_max: float,
    ) -> None:
        self._last_args = (series, five_hour_bands, reset_events, mode, active_scale, t_min, t_max)
        self._mode = mode
        self.retranslate_ui()
        self._refresh_button_styles()
        has_early = any(e.kind == "early_reset" for e in reset_events)
        self._rebuild_legend(series, has_early)
        self.canvas.set_data(
            series,
            five_hour_bands,
            reset_events,
            mode,
            active_scale,
            t_min,
            t_max,
            self._hidden_accounts,
        )
