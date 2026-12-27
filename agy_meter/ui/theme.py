"""Restrained editorial theme palettes (Dark & Light), monochrome vector icons, and typography."""

from __future__ import annotations

import math
from dataclasses import dataclass

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QFont, QIcon, QPainter, QPainterPath, QPen, QPixmap


@dataclass(frozen=True)
class ThemePalette:
    name: str
    is_light: bool
    bg_dark: str
    bg_dark_alpha: int
    bg_card: str
    bg_card_alpha: int
    bg_card_alt: str
    bg_hover: str
    bg_tooltip: str
    border_window: str
    border_subtle: str
    border_strong: str
    track_bg: str
    grid_color: str
    table_alt: str
    header_bg: str
    text_primary: str
    text_secondary: str
    text_muted: str
    color_ok: str
    color_ok_bg: str
    color_ok_border: str
    color_warn: str
    color_danger: str
    color_accent: str
    color_gold: str
    color_gold_bg: str
    color_gold_border: str
    ultra_badge_bg: str
    ultra_badge_text: str
    ultra_badge_border: str
    pro_badge_bg: str
    pro_badge_text: str
    pro_badge_border: str
    active_pill_bg: str
    active_pill_border: str
    login_bg: str
    login_border: str
    login_btn_bg: str
    crosshair_color: str
    band_5h_fill: str
    band_5h_line: str


DARK_PALETTE = ThemePalette(
    name="dark",
    is_light=False,
    bg_dark="#111317",
    bg_dark_alpha=246,
    bg_card="#181B20",
    bg_card_alpha=245,
    bg_card_alt="#20242B",
    bg_hover="#272C35",
    bg_tooltip="#1B1F26",
    border_window="#3A404B",
    border_subtle="rgba(255, 255, 255, 20)",
    border_strong="rgba(255, 255, 255, 42)",
    track_bg="#262B34",
    grid_color="#FFFFFF",
    table_alt="#15181D",
    header_bg="#1E2229",
    text_primary="#ECEEF2",
    text_secondary="#9AA1AD",
    text_muted="#68707D",
    color_ok="#4E9F78",
    color_ok_bg="rgba(78, 159, 120, 26)",
    color_ok_border="rgba(78, 159, 120, 95)",
    color_warn="#C9923B",
    color_danger="#D15B5B",
    color_accent="#5B8DEF",
    color_gold="#C9923B",
    color_gold_bg="rgba(201, 146, 59, 24)",
    color_gold_border="rgba(201, 146, 59, 90)",
    ultra_badge_bg="rgba(139, 126, 216, 28)",
    ultra_badge_text="#C4BCEF",
    ultra_badge_border="rgba(139, 126, 216, 85)",
    pro_badge_bg="rgba(91, 141, 239, 24)",
    pro_badge_text="#A8C3F5",
    pro_badge_border="rgba(91, 141, 239, 75)",
    active_pill_bg="rgba(91, 141, 239, 28)",
    active_pill_border="rgba(91, 141, 239, 95)",
    login_bg="rgba(209, 91, 91, 24)",
    login_border="rgba(209, 91, 91, 90)",
    login_btn_bg="rgba(209, 91, 91, 48)",
    crosshair_color="#9AA1AD",
    band_5h_fill="#5B8DEF",
    band_5h_line="#5B8DEF",
)

LIGHT_PALETTE = ThemePalette(
    name="light",
    is_light=True,
    bg_dark="#F7F8FA",
    bg_dark_alpha=250,
    bg_card="#FFFFFF",
    bg_card_alpha=255,
    bg_card_alt="#EFF1F5",
    bg_hover="#E5E8EF",
    bg_tooltip="#FFFFFF",
    border_window="#CBD0DA",
    border_subtle="rgba(20, 23, 28, 22)",
    border_strong="rgba(20, 23, 28, 48)",
    track_bg="#E6E9EF",
    grid_color="#14171C",
    table_alt="#F8F9FB",
    header_bg="#F1F3F6",
    text_primary="#14171C",
    text_secondary="#4B5262",
    text_muted="#7B8394",
    color_ok="#2C7A5B",
    color_ok_bg="rgba(44, 122, 91, 20)",
    color_ok_border="rgba(44, 122, 91, 80)",
    color_warn="#B4761A",
    color_danger="#C43E3E",
    color_accent="#2F66D0",
    color_gold="#B4761A",
    color_gold_bg="rgba(180, 118, 26, 20)",
    color_gold_border="rgba(180, 118, 26, 85)",
    ultra_badge_bg="rgba(98, 86, 178, 20)",
    ultra_badge_text="#54489E",
    ultra_badge_border="rgba(98, 86, 178, 70)",
    pro_badge_bg="rgba(47, 102, 208, 18)",
    pro_badge_text="#2552AA",
    pro_badge_border="rgba(47, 102, 208, 65)",
    active_pill_bg="rgba(47, 102, 208, 20)",
    active_pill_border="rgba(47, 102, 208, 85)",
    login_bg="rgba(196, 62, 62, 16)",
    login_border="rgba(196, 62, 62, 80)",
    login_btn_bg="rgba(196, 62, 62, 32)",
    crosshair_color="#4B5262",
    band_5h_fill="#2F66D0",
    band_5h_line="#2F66D0",
)

# Backwards-compatible constants
BG_DARK = DARK_PALETTE.bg_dark
BG_CARD = DARK_PALETTE.bg_card
BG_CARD_ALT = DARK_PALETTE.bg_card_alt
BG_HOVER = DARK_PALETTE.bg_hover
BORDER_SUBTLE = DARK_PALETTE.border_subtle
BORDER_STRONG = DARK_PALETTE.border_strong
TEXT_PRIMARY = DARK_PALETTE.text_primary
TEXT_SECONDARY = DARK_PALETTE.text_secondary
TEXT_MUTED = DARK_PALETTE.text_muted
COLOR_OK = DARK_PALETTE.color_ok
COLOR_WARN = DARK_PALETTE.color_warn
COLOR_DANGER = DARK_PALETTE.color_danger
COLOR_ACCENT = DARK_PALETTE.color_accent
COLOR_GOLD = DARK_PALETTE.color_gold


def get_palette(theme_name: str | None) -> ThemePalette:
    if (theme_name or "").lower() == "light":
        return LIGHT_PALETTE
    return DARK_PALETTE


def series_color_for_theme(hex_color: str, is_light: bool) -> QColor:
    c = QColor(hex_color)
    if is_light:
        return c.darker(122)
    return c


def quota_color(
    raw_pct: float,
    disabled: bool = False,
    palette: ThemePalette | None = None,
) -> str:
    pal = palette or DARK_PALETTE
    if disabled:
        return pal.text_muted
    if raw_pct <= 10.0:
        return pal.color_danger
    if raw_pct <= 30.0:
        return pal.color_warn
    return pal.color_ok


def format_scaled_pct(raw_pct: float, scale_factor: float) -> str:
    val = raw_pct * scale_factor
    if abs(val - round(val)) < 0.05:
        return f"{int(round(val))}%"
    return f"{val:.1f}%"


def format_max_pct(scale_factor: float) -> str:
    val = 100.0 * scale_factor
    if abs(val - round(val)) < 0.05:
        return f"{int(round(val))}%"
    return f"{val:.0f}%"


def scaled_pt(size_pt: float, scale: float = 1.0) -> int:
    return max(7, int(round(size_pt * scale)))


def make_font(size_pt: float = 10, bold: bool = False, scale: float = 1.0) -> QFont:
    font = QFont("Segoe UI")
    font.setFamilies(["Segoe UI", "Malgun Gothic", "Noto Sans KR"])
    font.setPointSize(scaled_pt(size_pt, scale))
    font.setBold(bold)
    return font


def qcolor(hex_str: str, alpha: int = 255) -> QColor:
    c = QColor(hex_str)
    c.setAlpha(alpha)
    return c


def make_mono_icon(name: str, color_hex: str, size: int = 16) -> QIcon:
    """Render crisp monochrome vector icons via QPainter (no color emoji glyphs)."""
    dpr = 2
    px = size * dpr
    pm = QPixmap(px, px)
    pm.fill(Qt.transparent)
    pm.setDevicePixelRatio(dpr)

    p = QPainter(pm)
    p.setRenderHint(QPainter.Antialiasing)
    pen = QPen(QColor(color_hex), 1.4, Qt.SolidLine, Qt.RoundCap, Qt.RoundJoin)
    p.setPen(pen)
    p.setBrush(Qt.NoBrush)

    c = size / 2.0
    if name == "theme_light":
        # Sun icon
        p.drawEllipse(QPointF(c, c), 3.0, 3.0)
        for deg in range(0, 360, 45):
            rad = math.radians(deg)
            p.drawLine(
                QPointF(c + math.cos(rad) * 4.8, c + math.sin(rad) * 4.8),
                QPointF(c + math.cos(rad) * 6.4, c + math.sin(rad) * 6.4),
            )
    elif name == "theme_dark":
        # Crescent moon
        outer = QPainterPath()
        outer.addEllipse(QPointF(c, c), 5.6, 5.6)
        cut = QPainterPath()
        cut.addEllipse(QPointF(c + 2.4, c - 1.8), 4.6, 4.6)
        crescent = outer.subtracted(cut)
        p.setBrush(QColor(color_hex))
        p.setPen(Qt.NoPen)
        p.drawPath(crescent)
    elif name == "refresh":
        rect = QRectF(3.2, 3.2, size - 6.4, size - 6.4)
        p.drawArc(rect, 35 * 16, 285 * 16)
        # Arrowhead at ~35 deg (top right)
        ax = c + (size / 2.0 - 3.2) * math.cos(math.radians(-35))
        ay = c + (size / 2.0 - 3.2) * math.sin(math.radians(-35))
        p.drawLine(QPointF(ax, ay), QPointF(ax - 3.0, ay + 0.1))
        p.drawLine(QPointF(ax, ay), QPointF(ax - 0.3, ay - 3.0))
    elif name == "switch":
        # Two opposing horizontal arrows
        p.drawLine(QPointF(3.0, 5.8), QPointF(13.0, 5.8))
        p.drawLine(QPointF(10.5, 3.4), QPointF(13.0, 5.8))
        p.drawLine(QPointF(10.5, 8.2), QPointF(13.0, 5.8))
        p.drawLine(QPointF(13.0, 10.6), QPointF(3.0, 10.6))
        p.drawLine(QPointF(5.5, 8.2), QPointF(3.0, 10.6))
        p.drawLine(QPointF(5.5, 13.0), QPointF(3.0, 10.6))
    elif name == "pin":
        # Minimal diagonal pushpin
        p.drawLine(QPointF(6.0, 10.0), QPointF(3.0, 13.0))
        head = QPainterPath()
        head.moveTo(6.0, 7.2)
        head.lineTo(8.8, 10.0)
        head.lineTo(10.8, 7.8)
        head.lineTo(12.8, 6.2)
        head.lineTo(9.8, 3.2)
        head.lineTo(8.2, 5.2)
        head.closeSubpath()
        p.drawPath(head)
    elif name == "compact":
        p.drawRoundedRect(QRectF(2.8, 5.5, size - 5.6, 5.0), 1.5, 1.5)
    elif name == "expand":
        p.drawRoundedRect(QRectF(3.0, 3.0, size - 6.0, size - 6.0), 1.8, 1.8)
        p.drawLine(QPointF(3.0, 7.0), QPointF(size - 3.0, 7.0))
    elif name == "settings":
        # Minimal gear
        p.drawEllipse(QPointF(c, c), 2.3, 2.3)
        p.drawEllipse(QPointF(c, c), 4.6, 4.6)
        for deg in range(0, 360, 45):
            rad = math.radians(deg)
            p.drawLine(
                QPointF(c + math.cos(rad) * 4.8, c + math.sin(rad) * 4.8),
                QPointF(c + math.cos(rad) * 6.3, c + math.sin(rad) * 6.3),
            )
    elif name == "hide":
        p.drawLine(QPointF(3.5, c + 1.0), QPointF(size - 3.5, c + 1.0))
    elif name == "close":
        p.drawLine(QPointF(4.2, 4.2), QPointF(size - 4.2, size - 4.2))
        p.drawLine(QPointF(size - 4.2, 4.2), QPointF(4.2, size - 4.2))

    p.end()
    return QIcon(pm)


def build_dialog_qss(palette: ThemePalette, font_scale: float = 1.0) -> str:
    base_pt = scaled_pt(9.5, font_scale)
    return f"""
QDialog {{
    background-color: {palette.bg_dark};
    color: {palette.text_primary};
    font-family: "Segoe UI", "Malgun Gothic", sans-serif;
    font-size: {base_pt}pt;
}}
QTabWidget::pane {{
    border: 1px solid {palette.border_subtle};
    border-radius: 6px;
    background-color: {palette.bg_card};
    padding: 8px;
}}
QTabBar::tab {{
    background-color: transparent;
    color: {palette.text_secondary};
    padding: 6px 14px;
    font-size: {base_pt}pt;
    border-top-left-radius: 5px;
    border-top-right-radius: 5px;
    margin-right: 2px;
}}
QTabBar::tab:selected {{
    background-color: {palette.bg_card};
    color: {palette.text_primary};
    font-weight: 600;
}}
QTabBar::tab:hover:!selected {{
    background-color: {palette.bg_card_alt};
    color: {palette.text_primary};
}}
QGroupBox {{
    color: {palette.text_primary};
    font-weight: 600;
    border: 1px solid {palette.border_subtle};
    border-radius: 6px;
    margin-top: 10px;
    padding-top: 12px;
}}
QGroupBox::title {{
    subcontrol-origin: margin;
    left: 10px;
    padding: 0 4px;
}}
QLabel {{
    color: {palette.text_primary};
    font-size: {base_pt}pt;
}}
QCheckBox, QRadioButton {{
    color: {palette.text_primary};
    font-size: {base_pt}pt;
    spacing: 8px;
}}
QRadioButton::indicator {{
    width: 14px;
    height: 14px;
    border-radius: 8px;
    border: 1.5px solid {palette.border_strong};
    background-color: {palette.bg_card};
}}
QRadioButton::indicator:hover {{
    border-color: {palette.color_accent};
}}
QRadioButton::indicator:checked {{
    width: 8px;
    height: 8px;
    border-radius: 8px;
    border: 4.5px solid {palette.color_accent};
    background-color: #FFFFFF;
}}
QSpinBox, QDoubleSpinBox, QComboBox, QLineEdit {{
    background-color: {palette.bg_card_alt};
    color: {palette.text_primary};
    border: 1px solid {palette.border_strong};
    border-radius: 5px;
    padding: 3px 8px;
    min-height: 26px;
    font-size: {base_pt}pt;
}}
QComboBox QAbstractItemView {{
    background-color: {palette.bg_card};
    color: {palette.text_primary};
    selection-background-color: {palette.bg_hover};
    selection-color: {palette.text_primary};
    border: 1px solid {palette.border_strong};
}}
QTableWidget {{
    background-color: {palette.bg_card};
    alternate-background-color: {palette.table_alt};
    color: {palette.text_primary};
    border: 1px solid {palette.border_subtle};
    border-radius: 5px;
    gridline-color: {palette.border_subtle};
    font-size: {base_pt}pt;
}}
QHeaderView::section {{
    background-color: {palette.header_bg};
    color: {palette.text_secondary};
    border: none;
    border-bottom: 1px solid {palette.border_subtle};
    padding: 6px 8px;
    font-weight: 600;
    font-size: {base_pt}pt;
}}
QPushButton {{
    background-color: {palette.bg_card_alt};
    color: {palette.text_primary};
    border: 1px solid {palette.border_strong};
    border-radius: 5px;
    padding: 5px 12px;
    font-size: {base_pt}pt;
}}
QPushButton:hover {{
    background-color: {palette.bg_hover};
}}
QPushButton#primaryBtn {{
    background-color: {palette.color_accent};
    color: #FFFFFF;
    border-color: {palette.color_accent};
    font-weight: 600;
}}
QPushButton#primaryBtn:hover {{
    background-color: #2552AA;
}}
QScrollBar:horizontal, QScrollBar:vertical {{
    background-color: transparent;
    height: 7px;
    width: 7px;
}}
QScrollBar::handle:horizontal, QScrollBar::handle:vertical {{
    background-color: {palette.border_strong};
    border-radius: 3px;
    min-width: 20px;
    min-height: 20px;
}}
QScrollBar::add-line, QScrollBar::sub-line {{
    width: 0px;
    height: 0px;
}}
"""


GLOBAL_DIALOG_QSS = build_dialog_qss(DARK_PALETTE, 1.0)
