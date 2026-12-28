//! Minimalist interactive chart: Weekly total axis (100/500/2000%) + 5h highlight band.

use std::collections::HashSet;

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

use crate::i18n::{format_duration_loc, local_datetime, tr, tr_fmt};
use crate::storage::models::{
    short_account_label, AccountSeries, FiveHourBandSegment, ResetEvent, SeriesPoint,
};
use crate::ui::theme::{
    draw_dashed_line, format_scaled_pct, series_color_for_theme, with_alpha, ThemePalette,
};

pub struct ChartActions {
    pub new_mode: Option<String>,
    pub new_range: Option<String>,
}

fn nice_max(value: f64, minimum: f64) -> f64 {
    if value <= minimum {
        return minimum;
    }
    let exp = value.log10().floor();
    let base = 10.0_f64.powf(exp);
    let frac = value / base;
    let nice = if frac <= 1.2 {
        1.2 * base
    } else if frac <= 2.0 {
        2.0 * base
    } else if frac <= 2.5 {
        2.5 * base
    } else if frac <= 5.0 {
        5.0 * base
    } else {
        10.0 * base
    };
    nice.max(minimum)
}

#[allow(clippy::too_many_arguments)]
pub fn show_burn_chart(
    ui: &mut Ui,
    series: &[AccountSeries],
    five_hour_bands: &[FiveHourBandSegment],
    reset_events: &[ResetEvent],
    mode: &str,
    range_key: &str,
    active_scale: f64,
    t_min: f64,
    t_max: f64,
    hidden_accounts: &mut HashSet<String>,
    pal: &ThemePalette,
    fs: f32,
) -> ChartActions {
    let mut actions = ChartActions {
        new_mode: None,
        new_range: None,
    };

    // Control pills row
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if pill_button(ui, tr("chart_quota"), mode == "remaining", pal, fs) && mode != "remaining" {
            actions.new_mode = Some("remaining".to_string());
        }
        if pill_button(ui, tr("chart_rate"), mode == "burn_rate", pal, fs) && mode != "burn_rate" {
            actions.new_mode = Some("burn_rate".to_string());
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (key, lbl) in [
                ("all", "ALL"),
                ("7d", "7D"),
                ("24h", "24H"),
                ("5h", "5H"),
                ("1h", "1H"),
            ] {
                if pill_button(ui, lbl, range_key == key, pal, fs) && range_key != key {
                    actions.new_range = Some(key.to_string());
                }
            }
        });
    });

    // Optional legend row (only when >1 account or early resets exist)
    let has_early = reset_events.iter().any(|e| e.kind == "early_reset");
    if series.len() > 1 || has_early {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5.0, 2.0);
            for s in series {
                let hidden = hidden_accounts.contains(&s.account_email);
                let mut tag = short_account_label(&s.account_email);
                if s.scale_factor > 1.01 {
                    let sf = if (s.scale_factor - s.scale_factor.round()).abs() < 0.05 {
                        format!("{}x", s.scale_factor.round() as i64)
                    } else {
                        format!("{}x", s.scale_factor)
                    };
                    tag.push(' ');
                    tag.push_str(&sf);
                }
                let col = if hidden {
                    pal.text_muted
                } else {
                    series_color_for_theme(&s.color_hex, pal.is_light)
                };
                let label_txt = format!("● {tag}");
                let btn = egui::Button::new(
                    egui::RichText::new(label_txt)
                        .size(10.5 * fs)
                        .color(col),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0, pal.border_subtle))
                .corner_radius(8.0);
                if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    if hidden {
                        hidden_accounts.remove(&s.account_email);
                    } else {
                        hidden_accounts.insert(s.account_email.clone());
                    }
                }
            }
            if has_early {
                ui.label(
                    egui::RichText::new(format!("◆ {}", tr("legend_early_reset")))
                        .size(10.5 * fs)
                        .color(pal.color_gold)
                        .strong(),
                );
            }
        });
    }

    // Canvas fills remaining height
    let avail = ui.available_size();
    let canvas_h = (avail.y - 2.0).max(95.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail.x.max(120.0), canvas_h), Sense::hover());
    let p = ui.painter();

    p.rect(
        rect,
        8.0,
        pal.bg_card,
        Stroke::new(1.0, with_alpha(pal.border_window, if pal.is_light { 90 } else { 65 })),
        StrokeKind::Inside,
    );

    let t_max = t_max.max(t_min + 60.0);
    let pad_l = 48.0 * fs.max(0.94);
    let pad_r = 12.0;
    let pad_t = 14.0;
    let pad_b = 24.0 * fs.max(0.92);
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_l, rect.top() + pad_t),
        Pos2::new(
            (rect.right() - pad_r).max(rect.left() + pad_l + 10.0),
            (rect.bottom() - pad_b).max(rect.top() + pad_t + 10.0),
        ),
    );

    let visible: Vec<&AccountSeries> = series
        .iter()
        .filter(|s| !hidden_accounts.contains(&s.account_email))
        .collect();
    let has_points = visible
        .iter()
        .any(|s| s.segments.iter().any(|seg| !seg.is_empty()));

    let (y_max, steps) = if mode == "remaining" {
        let max_scale = visible
            .iter()
            .map(|s| s.scale_factor)
            .fold(active_scale, f64::max);
        let data_max = visible
            .iter()
            .flat_map(|s| s.segments.iter())
            .flat_map(|seg| seg.iter())
            .map(|pt| pt.value)
            .fold(100.0_f64, f64::max);
        let band_max = five_hour_bands
            .iter()
            .map(|b| b.ceil_scaled_pct)
            .fold(0.0_f64, f64::max);
        let peak = data_max.max(band_max);
        if max_scale >= 19.5 || peak > 505.0 {
            (2000.0, 4)
        } else if max_scale >= 4.5 || peak > 105.0 {
            (500.0, 5)
        } else {
            (100.0, 4)
        }
    } else {
        let max_val = visible
            .iter()
            .flat_map(|s| s.segments.iter())
            .flat_map(|seg| seg.iter())
            .map(|pt| pt.value)
            .fold(0.0_f64, f64::max);
        (nice_max(max_val * 1.2, 10.0), 4)
    };

    let x_of = |ts: f64| -> f32 {
        let ratio = ((ts - t_min) / (t_max - t_min).max(1.0)) as f32;
        plot.left() + ratio * plot.width()
    };
    let y_of = |val: f64| -> f32 {
        let ratio = (val / y_max.max(1e-6)).clamp(0.0, 1.0) as f32;
        plot.bottom() - ratio * plot.height()
    };

    // Gridlines + Y-axis labels
    let grid_stroke = Stroke::new(1.0, pal.grid_color);
    for i in 0..=steps {
        let val = (y_max / steps as f64) * (i as f64);
        let yy = y_of(val);
        p.line_segment([Pos2::new(plot.left(), yy), Pos2::new(plot.right(), yy)], grid_stroke);
        let txt = if mode == "remaining" {
            format!("{val:.0}%")
        } else {
            format!("{val:.0}")
        };
        p.text(
            Pos2::new(plot.left() - 6.0, yy),
            Align2::RIGHT_CENTER,
            txt,
            FontId::proportional(10.5 * fs),
            pal.text_muted,
        );
    }

    // Reference tier line on 500% / 2000% charts
    if mode == "remaining" && y_max > 150.0 {
        let (ref_val, ref_label) = if y_max >= 1500.0 {
            (500.0, "500%")
        } else {
            (100.0, "100%")
        };
        let yr = y_of(ref_val);
        draw_dashed_line(
            p,
            Pos2::new(plot.left(), yr),
            Pos2::new(plot.right(), yr),
            Stroke::new(1.0, with_alpha(pal.text_muted, 95)),
            2.0,
            3.0,
        );
        p.text(
            Pos2::new(plot.left() + 4.0, yr - 2.0),
            Align2::LEFT_BOTTOM,
            ref_label,
            FontId::proportional(9.5 * fs),
            with_alpha(pal.text_muted, 175),
        );
    }

    // X-axis timestamps
    let x_ticks = 4usize;
    let span_sec = t_max - t_min;
    let time_fmt = if span_sec > 36.0 * 3600.0 {
        "%m/%d %H:%M"
    } else {
        "%H:%M"
    };
    for i in 0..=x_ticks {
        let ts = t_min + (span_sec / x_ticks as f64) * (i as f64);
        let xx = x_of(ts).clamp(rect.left() + 26.0, rect.right() - 26.0);
        let txt = local_datetime(ts).format(time_fmt).to_string();
        p.text(
            Pos2::new(xx, plot.bottom() + 6.0),
            Align2::CENTER_TOP,
            txt,
            FontId::proportional(10.0 * fs),
            pal.text_muted,
        );
    }

    // 5-hour highlight band behind weekly curve
    let clip = p.with_clip_rect(plot);
    if mode == "remaining" && !five_hour_bands.is_empty() {
        for band in five_hour_bands {
            if !band.account_email.is_empty() && hidden_accounts.contains(&band.account_email) {
                continue;
            }
            let bx1 = x_of(band.t_start);
            let bx2 = x_of(band.t_end);
            if bx2 <= bx1 {
                continue;
            }
            let by_top = y_of(band.ceil_scaled_pct);
            let by_bot = y_of(band.floor_scaled_pct).max(by_top + 2.0);
            let band_rect = Rect::from_min_max(Pos2::new(bx1, by_top), Pos2::new(bx2, by_bot));
            let fill_alpha = if band.is_current {
                if pal.is_light { 26 } else { 24 }
            } else {
                12
            };
            clip.rect_filled(band_rect, 0.0, with_alpha(pal.band_5h_fill, fill_alpha));
            clip.line_segment(
                [Pos2::new(bx1, by_top), Pos2::new(bx2, by_top)],
                Stroke::new(1.0, with_alpha(pal.band_5h_line, if band.is_current { 65 } else { 35 })),
            );
            draw_dashed_line(
                &clip,
                Pos2::new(bx1, by_bot),
                Pos2::new(bx2, by_bot),
                Stroke::new(1.3, with_alpha(pal.band_5h_line, if band.is_current { 190 } else { 95 })),
                5.0,
                3.0,
            );

            if band.is_current && (bx2 - bx1) > 70.0 {
                let floor_s = format!("{:.0}%", band.floor_scaled_pct);
                let lbl = tr_fmt("band_5h_label", &[("pct", &floor_s)]);
                let (ly, align) = if by_bot + 14.0 <= plot.bottom() {
                    (by_bot + 2.0, Align2::RIGHT_TOP)
                } else {
                    (by_bot - 2.0, Align2::RIGHT_BOTTOM)
                };
                clip.text(
                    Pos2::new(plot.right() - 4.0, ly),
                    align,
                    lbl,
                    FontId::proportional(9.5 * fs),
                    with_alpha(pal.band_5h_line, 225),
                );
            }
        }
    }

    // Reset event vertical markers
    let visible_events: Vec<&ResetEvent> = reset_events
        .iter()
        .filter(|e| !hidden_accounts.contains(&e.account_email) && e.ts >= t_min && e.ts <= t_max)
        .collect();
    for ev in &visible_events {
        let xx = x_of(ev.ts);
        if ev.kind == "early_reset" {
            draw_dashed_line(
                p,
                Pos2::new(xx, plot.top()),
                Pos2::new(xx, plot.bottom()),
                Stroke::new(1.3, with_alpha(pal.color_gold, 210)),
                4.0,
                3.0,
            );
            let cy = plot.top() + 1.0;
            let r = 4.5;
            let diamond = vec![
                Pos2::new(xx, cy - r),
                Pos2::new(xx + r, cy),
                Pos2::new(xx, cy + r),
                Pos2::new(xx - r, cy),
            ];
            p.add(Shape::convex_polygon(diamond, pal.color_gold, Stroke::NONE));
        } else {
            draw_dashed_line(
                p,
                Pos2::new(xx, plot.top()),
                Pos2::new(xx, plot.bottom()),
                Stroke::new(1.0, with_alpha(pal.text_muted, 80)),
                2.0,
                3.0,
            );
        }
    }

    if !has_points {
        p.text(
            plot.center(),
            Align2::CENTER_CENTER,
            tr("chart_empty"),
            FontId::proportional(11.5 * fs),
            with_alpha(pal.text_muted, 215),
        );
        return actions;
    }

    // Draw series curves
    let curve_clip = p.with_clip_rect(plot.expand2(Vec2::new(3.0, 6.0)));
    for s in &visible {
        let base_col = series_color_for_theme(&s.color_hex, pal.is_light);
        for seg in &s.segments {
            if seg.is_empty() {
                continue;
            }
            if seg.len() == 1 {
                let pt = &seg[0];
                curve_clip.circle_filled(Pos2::new(x_of(pt.ts), y_of(pt.value)), 3.0, base_col);
                continue;
            }
            let pts: Vec<Pos2> = seg.iter().map(|pt| Pos2::new(x_of(pt.ts), y_of(pt.value))).collect();
            if mode == "burn_rate" {
                let fill_col = with_alpha(base_col, 24);
                for win in pts.windows(2) {
                    let quad = vec![
                        win[0],
                        win[1],
                        Pos2::new(win[1].x, plot.bottom()),
                        Pos2::new(win[0].x, plot.bottom()),
                    ];
                    curve_clip.add(Shape::convex_polygon(quad, fill_col, Stroke::NONE));
                }
            }
            curve_clip.add(Shape::line(pts.clone(), Stroke::new(2.0, base_col)));
            if let Some(last) = pts.last() {
                curve_clip.circle_filled(*last, 2.8, base_col);
            }
        }
        if mode == "remaining" && s.projection.len() == 2 {
            let (t0, v0) = s.projection[0];
            let (t1, v1) = s.projection[1];
            draw_dashed_line(
                &curve_clip,
                Pos2::new(x_of(t0), y_of(v0)),
                Pos2::new(x_of(t1), y_of(v1)),
                Stroke::new(1.5, with_alpha(base_col, 155)),
                5.0,
                3.0,
            );
        }
    }

    // Hover crosshair & floating tooltip card
    if let Some(hover_pos) = resp.hover_pos() {
        if plot.contains(hover_pos) {
            draw_hover(
                p,
                plot,
                rect,
                hover_pos,
                &visible,
                &visible_events,
                five_hour_bands,
                mode,
                pal,
                fs,
                &x_of,
                &y_of,
            );
        }
    }

    actions
}

#[allow(clippy::too_many_arguments)]
fn draw_hover(
    p: &egui::Painter,
    plot: Rect,
    rect: Rect,
    hover_pos: Pos2,
    visible: &[&AccountSeries],
    visible_events: &[&ResetEvent],
    five_hour_bands: &[FiveHourBandSegment],
    mode: &str,
    pal: &ThemePalette,
    fs: f32,
    x_of: &impl Fn(f64) -> f32,
    y_of: &impl Fn(f64) -> f32,
) {
    let hx = hover_pos.x;
    let mut near_early: Option<&ResetEvent> = None;
    let mut best_ev_dist = 14.0_f32;
    for ev in visible_events {
        if ev.kind != "early_reset" {
            continue;
        }
        let d = (x_of(ev.ts) - hx).abs();
        if d < best_ev_dist {
            best_ev_dist = d;
            near_early = Some(*ev);
        }
    }

    let mut best_pt: Option<(&AccountSeries, &SeriesPoint)> = None;
    let mut best_dist = 28.0_f32;
    for s in visible {
        for seg in &s.segments {
            for pt in seg {
                let d = (x_of(pt.ts) - hx).abs();
                if d < best_dist {
                    best_dist = d;
                    best_pt = Some((*s, pt));
                }
            }
        }
    }

    if near_early.is_none() && best_pt.is_none() {
        return;
    }

    let anchor_x = if let Some(ev) = near_early {
        x_of(ev.ts)
    } else {
        x_of(best_pt.unwrap().1.ts)
    };
    draw_dashed_line(
        p,
        Pos2::new(anchor_x, plot.top()),
        Pos2::new(anchor_x, plot.bottom()),
        Stroke::new(1.0, pal.crosshair_color),
        3.0,
        3.0,
    );

    let mut lines: Vec<(String, Color32)> = Vec::new();
    if let Some(ev) = near_early {
        let dt_s = local_datetime(ev.ts).format("%m/%d %H:%M").to_string();
        let prev_s = format_scaled_pct(ev.prev_raw_pct, ev.scale_factor);
        let curr_s = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor);
        lines.push((tr("tooltip_early_reset").to_string(), pal.color_gold));
        lines.push((
            format!("{} · {dt_s}", short_account_label(&ev.account_email)),
            pal.text_primary,
        ));
        let mut change = format!("{prev_s} → {curr_s}");
        if ev.scale_factor > 1.01 {
            let raw_s = format!("{:.0}→{:.0}%", ev.prev_raw_pct, ev.curr_raw_pct);
            change.push_str(&format!(" ({})", tr_fmt("tooltip_raw", &[("pct", &raw_s)])));
        }
        lines.push((change, pal.text_secondary));
        let delta_s = format_duration_loc(ev.early_by_sec, None);
        lines.push((
            tr_fmt("tooltip_earlier_by", &[("delta", &delta_s)]),
            pal.color_gold,
        ));
    }

    if let Some((s, pt)) = best_pt {
        let sc = series_color_for_theme(&s.color_hex, pal.is_light);
        let ring = if pal.is_light {
            Color32::from_rgb(0x14, 0x17, 0x1C)
        } else {
            Color32::WHITE
        };
        p.circle(Pos2::new(x_of(pt.ts), y_of(pt.value)), 4.0, sc, Stroke::new(1.5, ring));
        if near_early.is_some() {
            lines.push(("─────────".to_string(), pal.text_muted));
        }
        let dt_s = local_datetime(pt.ts).format("%m/%d %H:%M").to_string();
        lines.push((format!("{} · {dt_s}", short_account_label(&s.account_email)), sc));
        let pct_s = format_scaled_pct(pt.raw_pct, pt.scale_factor);
        let mut rem_line = tr_fmt("tooltip_remaining", &[("pct", &pct_s)]);
        if pt.scale_factor > 1.01 {
            let raw_s = format!("{:.0}%", pt.raw_pct);
            rem_line.push_str(&format!(" ({})", tr_fmt("tooltip_raw", &[("pct", &raw_s)])));
        }
        lines.push((rem_line, pal.text_primary));
        if mode == "remaining" {
            for b in five_hour_bands {
                if pt.ts >= b.t_start
                    && pt.ts <= b.t_end
                    && (b.account_email.is_empty() || b.account_email == s.account_email)
                {
                    let fl = format!("{:.0}%", b.floor_scaled_pct);
                    lines.push((tr_fmt("tooltip_5h_floor", &[("pct", &fl)]), pal.band_5h_line));
                    break;
                }
            }
        }
        let rate_s = format!("{:.1}%", pt.burn_rate_per_hour.unwrap_or(0.0));
        lines.push((tr_fmt("tooltip_rate", &[("rate", &rate_s)]), pal.text_secondary));
    }

    let font = FontId::proportional(10.5 * fs);
    let mut galleys = Vec::with_capacity(lines.len());
    let mut max_w = 0.0_f32;
    let mut total_h = 0.0_f32;
    for (text, col) in lines {
        let g = p.layout_no_wrap(text, font.clone(), col);
        max_w = max_w.max(g.size().x);
        total_h += g.size().y + 2.0;
        galleys.push((g, col));
    }
    let box_w = max_w + 18.0;
    let box_h = total_h + 10.0;
    let mut tx = anchor_x + 10.0;
    if tx + box_w > rect.right() - 4.0 {
        tx = anchor_x - box_w - 10.0;
    }
    tx = tx.max(rect.left() + 4.0);
    let mut ty = plot.top() + 4.0;
    if ty + box_h > plot.bottom() {
        ty = (plot.bottom() - box_h).max(rect.top() + 2.0);
    }

    let tip_rect = Rect::from_min_size(Pos2::new(tx, ty), Vec2::new(box_w, box_h));
    let border_c = with_alpha(
        if near_early.is_some() {
            pal.color_gold
        } else {
            pal.border_window
        },
        190,
    );
    p.rect(
        tip_rect,
        6.0,
        pal.bg_tooltip,
        Stroke::new(1.0, border_c),
        StrokeKind::Inside,
    );

    let mut cy = ty + 6.0;
    for (g, col) in galleys {
        let h = g.size().y + 2.0;
        p.galley(Pos2::new(tx + 9.0, cy), g, col);
        cy += h;
    }
}

fn pill_button(ui: &mut Ui, label: &str, active: bool, pal: &ThemePalette, fs: f32) -> bool {
    let text_col = if active {
        pal.color_accent
    } else {
        pal.text_muted
    };
    let fill = if active {
        pal.active_pill_bg
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0, pal.active_pill_border)
    } else {
        Stroke::NONE
    };
    let mut rt = egui::RichText::new(label).size(10.5 * fs).color(text_col);
    if active {
        rt = rt.strong();
    }
    let btn = egui::Button::new(rt)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(5.0)
        .min_size(Vec2::new(0.0, 20.0));
    ui.add(btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}
