//! Restrained editorial Dark & Light palettes, monochrome vector icons, and Windows font setup.

use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, Painter, Pos2, Rect, Stroke, StrokeKind};
use std::f32::consts::TAU;
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_light: bool,
    pub bg_dark: Color32,
    pub bg_card: Color32,
    pub bg_card_alt: Color32,
    pub bg_hover: Color32,
    pub bg_tooltip: Color32,
    pub border_window: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub track_bg: Color32,
    pub grid_color: Color32,
    pub table_alt: Color32,
    pub header_bg: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub color_ok: Color32,
    pub color_ok_bg: Color32,
    pub color_ok_border: Color32,
    pub color_warn: Color32,
    pub color_danger: Color32,
    pub color_accent: Color32,
    pub color_gold: Color32,
    pub color_gold_bg: Color32,
    pub color_gold_border: Color32,
    pub ultra_badge_bg: Color32,
    pub ultra_badge_text: Color32,
    pub ultra_badge_border: Color32,
    pub pro_badge_bg: Color32,
    pub pro_badge_text: Color32,
    pub pro_badge_border: Color32,
    pub active_pill_bg: Color32,
    pub active_pill_border: Color32,
    pub login_bg: Color32,
    pub login_border: Color32,
    pub login_btn_bg: Color32,
    pub crosshair_color: Color32,
    pub band_5h_fill: Color32,
    pub band_5h_line: Color32,
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let pr = ((r as u16 * a as u16 + 127) / 255) as u8;
    let pg = ((g as u16 * a as u16 + 127) / 255) as u8;
    let pb = ((b as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(pr, pg, pb, a)
}

pub const DARK_PALETTE: ThemePalette = ThemePalette {
    is_light: false,
    bg_dark: rgba(0x11, 0x13, 0x17, 246),
    bg_card: rgba(0x18, 0x1B, 0x20, 245),
    bg_card_alt: Color32::from_rgb(0x20, 0x24, 0x2B),
    bg_hover: Color32::from_rgb(0x27, 0x2C, 0x35),
    bg_tooltip: rgba(0x1B, 0x1F, 0x26, 248),
    border_window: rgba(0x3A, 0x40, 0x4B, 140),
    border_subtle: rgba(255, 255, 255, 20),
    border_strong: rgba(255, 255, 255, 42),
    track_bg: Color32::from_rgb(0x26, 0x2B, 0x34),
    grid_color: rgba(255, 255, 255, 16),
    table_alt: Color32::from_rgb(0x15, 0x18, 0x1D),
    header_bg: Color32::from_rgb(0x1E, 0x22, 0x29),
    text_primary: Color32::from_rgb(0xEC, 0xEE, 0xF2),
    text_secondary: Color32::from_rgb(0x9A, 0xA1, 0xAD),
    text_muted: Color32::from_rgb(0x68, 0x70, 0x7D),
    color_ok: Color32::from_rgb(0x4E, 0x9F, 0x78),
    color_ok_bg: rgba(0x4E, 0x9F, 0x78, 26),
    color_ok_border: rgba(0x4E, 0x9F, 0x78, 95),
    color_warn: Color32::from_rgb(0xC9, 0x92, 0x3B),
    color_danger: Color32::from_rgb(0xD1, 0x5B, 0x5B),
    color_accent: Color32::from_rgb(0x5B, 0x8D, 0xEF),
    color_gold: Color32::from_rgb(0xC9, 0x92, 0x3B),
    color_gold_bg: rgba(0xC9, 0x92, 0x3B, 24),
    color_gold_border: rgba(0xC9, 0x92, 0x3B, 90),
    ultra_badge_bg: rgba(0x8B, 0x7E, 0xD8, 28),
    ultra_badge_text: Color32::from_rgb(0xC4, 0xBC, 0xEF),
    ultra_badge_border: rgba(0x8B, 0x7E, 0xD8, 85),
    pro_badge_bg: rgba(0x5B, 0x8D, 0xEF, 24),
    pro_badge_text: Color32::from_rgb(0xA8, 0xC3, 0xF5),
    pro_badge_border: rgba(0x5B, 0x8D, 0xEF, 75),
    active_pill_bg: rgba(0x5B, 0x8D, 0xEF, 28),
    active_pill_border: rgba(0x5B, 0x8D, 0xEF, 95),
    login_bg: rgba(0xD1, 0x5B, 0x5B, 24),
    login_border: rgba(0xD1, 0x5B, 0x5B, 90),
    login_btn_bg: rgba(0xD1, 0x5B, 0x5B, 48),
    crosshair_color: rgba(0x9A, 0xA1, 0xAD, 95),
    band_5h_fill: Color32::from_rgb(0x5B, 0x8D, 0xEF),
    band_5h_line: Color32::from_rgb(0x5B, 0x8D, 0xEF),
};

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    is_light: true,
    bg_dark: rgba(0xF7, 0xF8, 0xFA, 250),
    bg_card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    bg_card_alt: Color32::from_rgb(0xEF, 0xF1, 0xF5),
    bg_hover: Color32::from_rgb(0xE5, 0xE8, 0xEF),
    bg_tooltip: rgba(0xFF, 0xFF, 0xFF, 250),
    border_window: rgba(0xCB, 0xD0, 0xDA, 190),
    border_subtle: rgba(0x14, 0x17, 0x1C, 22),
    border_strong: rgba(0x14, 0x17, 0x1C, 48),
    track_bg: Color32::from_rgb(0xE6, 0xE9, 0xEF),
    grid_color: rgba(0x14, 0x17, 0x1C, 18),
    table_alt: Color32::from_rgb(0xF8, 0xF9, 0xFB),
    header_bg: Color32::from_rgb(0xF1, 0xF3, 0xF6),
    text_primary: Color32::from_rgb(0x14, 0x17, 0x1C),
    text_secondary: Color32::from_rgb(0x4B, 0x52, 0x62),
    text_muted: Color32::from_rgb(0x7B, 0x83, 0x94),
    color_ok: Color32::from_rgb(0x2C, 0x7A, 0x5B),
    color_ok_bg: rgba(0x2C, 0x7A, 0x5B, 20),
    color_ok_border: rgba(0x2C, 0x7A, 0x5B, 80),
    color_warn: Color32::from_rgb(0xB4, 0x76, 0x1A),
    color_danger: Color32::from_rgb(0xC4, 0x3E, 0x3E),
    color_accent: Color32::from_rgb(0x2F, 0x66, 0xD0),
    color_gold: Color32::from_rgb(0xB4, 0x76, 0x1A),
    color_gold_bg: rgba(0xB4, 0x76, 0x1A, 20),
    color_gold_border: rgba(0xB4, 0x76, 0x1A, 85),
    ultra_badge_bg: rgba(0x62, 0x56, 0xB2, 20),
    ultra_badge_text: Color32::from_rgb(0x54, 0x48, 0x9E),
    ultra_badge_border: rgba(0x62, 0x56, 0xB2, 70),
    pro_badge_bg: rgba(0x2F, 0x66, 0xD0, 18),
    pro_badge_text: Color32::from_rgb(0x25, 0x52, 0xAA),
    pro_badge_border: rgba(0x2F, 0x66, 0xD0, 65),
    active_pill_bg: rgba(0x2F, 0x66, 0xD0, 20),
    active_pill_border: rgba(0x2F, 0x66, 0xD0, 85),
    login_bg: rgba(0xC4, 0x3E, 0x3E, 16),
    login_border: rgba(0xC4, 0x3E, 0x3E, 80),
    login_btn_bg: rgba(0xC4, 0x3E, 0x3E, 32),
    crosshair_color: rgba(0x4B, 0x52, 0x62, 95),
    band_5h_fill: Color32::from_rgb(0x2F, 0x66, 0xD0),
    band_5h_line: Color32::from_rgb(0x2F, 0x66, 0xD0),
};

pub fn get_palette(theme_name: &str) -> ThemePalette {
    if theme_name.eq_ignore_ascii_case("light") {
        LIGHT_PALETTE
    } else {
        DARK_PALETTE
    }
}

pub fn parse_hex_color(hex: &str) -> Color32 {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0x5B);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0x8D);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0xEF);
        return Color32::from_rgb(r, g, b);
    }
    Color32::from_rgb(0x5B, 0x8D, 0xEF)
}

pub fn series_color_for_theme(hex: &str, is_light: bool) -> Color32 {
    let c = parse_hex_color(hex);
    if is_light {
        let factor = 1.0 / 1.22_f32;
        Color32::from_rgb(
            (c.r() as f32 * factor).round().clamp(0.0, 255.0) as u8,
            (c.g() as f32 * factor).round().clamp(0.0, 255.0) as u8,
            (c.b() as f32 * factor).round().clamp(0.0, 255.0) as u8,
        )
    } else {
        c
    }
}

pub fn with_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

pub fn quota_color(raw_pct: f64, disabled: bool, pal: &ThemePalette) -> Color32 {
    if disabled {
        pal.text_muted
    } else if raw_pct <= 10.0 {
        pal.color_danger
    } else if raw_pct <= 30.0 {
        pal.color_warn
    } else {
        pal.color_ok
    }
}

pub fn format_scaled_pct(raw_pct: f64, scale_factor: f64) -> String {
    let val = raw_pct * scale_factor;
    if (val - val.round()).abs() < 0.05 {
        format!("{}%", val.round() as i64)
    } else {
        format!("{val:.1}%")
    }
}

pub fn format_max_pct(scale_factor: f64) -> String {
    let val = 100.0 * scale_factor;
    if (val - val.round()).abs() < 0.05 {
        format!("{}%", val.round() as i64)
    } else {
        format!("{val:.0}%")
    }
}

pub fn apply_opacity(c: Color32, opacity: f64) -> Color32 {
    let a = ((c.a() as f64) * opacity.clamp(0.55, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn install_windows_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let candidates = [
        ("segoe_ui", r"C:\Windows\Fonts\segoeui.ttf"),
        ("malgun", r"C:\Windows\Fonts\malgun.ttf"),
    ];
    let mut loaded_any = false;
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
            loaded_any = true;
        }
    }
    if loaded_any {
        let mut prop_order = Vec::new();
        if fonts.font_data.contains_key("segoe_ui") {
            prop_order.push("segoe_ui".to_string());
        }
        if fonts.font_data.contains_key("malgun") {
            prop_order.push("malgun".to_string());
        }
        if let Some(existing) = fonts.families.get_mut(&FontFamily::Proportional) {
            for name in prop_order.into_iter().rev() {
                existing.insert(0, name);
            }
        }
        if fonts.font_data.contains_key("malgun") {
            if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
                mono.push("malgun".to_string());
            }
        }
    }
    ctx.set_fonts(fonts);
}

pub fn apply_egui_visuals(ctx: &Context, pal: &ThemePalette) {
    let mut visuals = if pal.is_light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.window_fill = Color32::TRANSPARENT;
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.extreme_bg_color = pal.bg_card_alt;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.inactive.bg_fill = pal.bg_card_alt;
    visuals.widgets.inactive.weak_bg_fill = pal.bg_card_alt;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.hovered.bg_fill = pal.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.active.bg_fill = pal.active_pill_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.color_accent);
    visuals.selection.bg_fill = pal.active_pill_bg;
    visuals.selection.stroke = Stroke::new(1.0, pal.color_accent);
    ctx.set_visuals(visuals);
}

#[derive(Debug, Clone, Copy)]
pub enum IconKind {
    ThemeLight,
    ThemeDark,
    Refresh,
    Switch,
    Pin,
    Settings,
    Hide,
    Close,
}

pub fn paint_icon(painter: &Painter, rect: Rect, kind: IconKind, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) / 16.0;
    let stroke = Stroke::new((1.4 * s).max(1.1), color);
    let pt = |x: f32, y: f32| Pos2::new(c.x + (x - 8.0) * s, c.y + (y - 8.0) * s);

    match kind {
        IconKind::ThemeLight => {
            painter.circle_stroke(c, 3.0 * s, stroke);
            for i in 0..8 {
                let rad = (i as f32) * TAU / 8.0;
                let p0 = Pos2::new(c.x + rad.cos() * 4.8 * s, c.y + rad.sin() * 4.8 * s);
                let p1 = Pos2::new(c.x + rad.cos() * 6.4 * s, c.y + rad.sin() * 6.4 * s);
                painter.line_segment([p0, p1], stroke);
            }
        }
        IconKind::ThemeDark => {
            // Crescent moon drawn as thick open arc
            let segs = 16;
            let start = -0.3_f32;
            let end = 4.2_f32;
            let pts: Vec<Pos2> = (0..=segs)
                .map(|i| {
                    let a = start + (end - start) * (i as f32 / segs as f32);
                    Pos2::new(c.x + a.cos() * 4.5 * s, c.y + a.sin() * 4.5 * s)
                })
                .collect();
            painter.add(egui::Shape::line(pts, Stroke::new((1.7 * s).max(1.4), color)));
        }
        IconKind::Refresh => {
            let segs = 18;
            let start = -0.6_f32;
            let end = 4.4_f32;
            let r = 4.8 * s;
            let pts: Vec<Pos2> = (0..=segs)
                .map(|i| {
                    let a = start + (end - start) * (i as f32 / segs as f32);
                    Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            painter.add(egui::Shape::line(pts, stroke));
            let ax = c.x + start.cos() * r;
            let ay = c.y + start.sin() * r;
            painter.line_segment([Pos2::new(ax, ay), Pos2::new(ax - 3.1 * s, ay - 0.1 * s)], stroke);
            painter.line_segment([Pos2::new(ax, ay), Pos2::new(ax - 0.2 * s, ay - 3.0 * s)], stroke);
        }
        IconKind::Switch => {
            painter.line_segment([pt(3.0, 5.8), pt(13.0, 5.8)], stroke);
            painter.line_segment([pt(10.5, 3.4), pt(13.0, 5.8)], stroke);
            painter.line_segment([pt(10.5, 8.2), pt(13.0, 5.8)], stroke);
            painter.line_segment([pt(13.0, 10.6), pt(3.0, 10.6)], stroke);
            painter.line_segment([pt(5.5, 8.2), pt(3.0, 10.6)], stroke);
            painter.line_segment([pt(5.5, 13.0), pt(3.0, 10.6)], stroke);
        }
        IconKind::Pin => {
            painter.line_segment([pt(6.0, 10.0), pt(3.0, 13.0)], stroke);
            let head = vec![
                pt(6.0, 7.2),
                pt(8.8, 10.0),
                pt(10.8, 7.8),
                pt(12.8, 6.2),
                pt(9.8, 3.2),
                pt(8.2, 5.2),
            ];
            painter.add(egui::Shape::closed_line(head, stroke));
        }
        IconKind::Settings => {
            painter.circle_stroke(c, 2.2 * s, stroke);
            painter.circle_stroke(c, 4.6 * s, stroke);
            for i in 0..8 {
                let rad = (i as f32) * TAU / 8.0;
                let p0 = Pos2::new(c.x + rad.cos() * 4.7 * s, c.y + rad.sin() * 4.7 * s);
                let p1 = Pos2::new(c.x + rad.cos() * 6.3 * s, c.y + rad.sin() * 6.3 * s);
                painter.line_segment([p0, p1], stroke);
            }
        }
        IconKind::Hide => {
            painter.line_segment([pt(3.5, 9.0), pt(12.5, 9.0)], stroke);
        }
        IconKind::Close => {
            painter.line_segment([pt(4.2, 4.2), pt(11.8, 11.8)], stroke);
            painter.line_segment([pt(11.8, 4.2), pt(4.2, 11.8)], stroke);
        }
    }
}

pub fn draw_dashed_line(
    painter: &Painter,
    p0: Pos2,
    p1: Pos2,
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    let diff = p1 - p0;
    let total = diff.length();
    if total < 0.5 {
        return;
    }
    let dir = diff / total;
    let mut dist = 0.0_f32;
    while dist < total {
        let end = (dist + dash_len).min(total);
        painter.line_segment([p0 + dir * dist, p0 + dir * end], stroke);
        dist += dash_len + gap_len;
    }
}

pub fn icon_button(
    ui: &mut egui::Ui,
    kind: IconKind,
    color: Color32,
    pal: &ThemePalette,
    size: f32,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 5.0, pal.bg_hover);
    }
    let icon_rect = Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0));
    paint_icon(ui.painter(), icon_rect, kind, color);
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

pub fn pill_rect_stroke(painter: &Painter, rect: Rect, rounding: f32, fill: Color32, border: Color32) {
    painter.rect(rect, rounding, fill, Stroke::new(1.0, border), StrokeKind::Inside);
}
