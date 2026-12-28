//! Minimalist side-by-side 5-Hour & Weekly quota cards with click-to-toggle reset format.

use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::i18n::{format_absolute_time, format_duration_loc, format_reset_label, tr, tr_fmt};
use crate::storage::models::{BucketReading, BurnRateEstimate};
use crate::ui::theme::{format_max_pct, format_scaled_pct, quota_color, ThemePalette};

pub fn show_quota_cards(
    ui: &mut Ui,
    bucket_5h: Option<&BucketReading>,
    bucket_weekly: Option<&BucketReading>,
    scale_factor: f64,
    est_5h: Option<&BurnRateEstimate>,
    est_weekly: Option<&BurnRateEstimate>,
    now_ts: f64,
    reset_time_format: &str,
    pal: &ThemePalette,
    fs: f32,
) -> bool {
    let gap = 8.0_f32;
    let total_w = ui.available_width();
    let card_w = ((total_w - gap) * 0.5).max(120.0);
    let card_h = (82.0 * fs.max(0.95)).round();
    let mut toggled = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if draw_single_card(
            ui,
            "5h",
            bucket_5h,
            scale_factor,
            est_5h,
            now_ts,
            reset_time_format,
            pal,
            fs,
            Vec2::new(card_w, card_h),
        ) {
            toggled = true;
        }
        if draw_single_card(
            ui,
            "weekly",
            bucket_weekly,
            scale_factor,
            est_weekly,
            now_ts,
            reset_time_format,
            pal,
            fs,
            Vec2::new(card_w, card_h),
        ) {
            toggled = true;
        }
    });

    toggled
}

#[allow(clippy::too_many_arguments)]
fn draw_single_card(
    ui: &mut Ui,
    window_key: &str,
    bucket: Option<&BucketReading>,
    scale_factor: f64,
    estimate: Option<&BurnRateEstimate>,
    now_ts: f64,
    reset_time_format: &str,
    pal: &ThemePalette,
    fs: f32,
    size: Vec2,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();

    let border = if resp.hovered() {
        pal.border_strong
    } else {
        pal.border_subtle
    };
    p.rect(
        rect,
        8.0,
        pal.bg_card,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(11.0, 9.0));
    let title = if window_key == "5h" {
        tr("window_5h_long")
    } else {
        tr("window_weekly_long")
    };

    // Row 1: Title | Reset time
    p.text(
        Pos2::new(inner.left(), inner.top()),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(11.0 * fs),
        pal.text_secondary,
    );

    let mut tooltip = tr("card_toggle_tip").to_string();

    match bucket {
        None => {
            p.text(
                Pos2::new(inner.right(), inner.top()),
                Align2::RIGHT_TOP,
                "—",
                FontId::proportional(11.0 * fs),
                pal.text_secondary,
            );
            p.text(
                Pos2::new(inner.left(), inner.top() + 18.0 * fs),
                Align2::LEFT_TOP,
                "—",
                FontId::proportional(22.0 * fs),
                pal.text_muted,
            );
            draw_bar(p, inner.left(), inner.bottom() - 18.0 * fs, inner.width(), 0.0, pal.track_bg, pal.text_muted);
            p.text(
                Pos2::new(inner.left(), inner.bottom()),
                Align2::LEFT_BOTTOM,
                tr("no_data"),
                FontId::proportional(10.5 * fs),
                pal.text_muted,
            );
        }
        Some(b) if b.disabled => {
            p.text(
                Pos2::new(inner.right(), inner.top()),
                Align2::RIGHT_TOP,
                tr("weekly_exhausted"),
                FontId::proportional(10.5 * fs),
                pal.color_danger,
            );
            p.text(
                Pos2::new(inner.left(), inner.top() + 20.0 * fs),
                Align2::LEFT_TOP,
                tr("disabled"),
                FontId::proportional(18.0 * fs),
                pal.text_muted,
            );
            draw_bar(p, inner.left(), inner.bottom() - 18.0 * fs, inner.width(), 0.0, pal.track_bg, pal.text_muted);
            p.text(
                Pos2::new(inner.left(), inner.bottom()),
                Align2::LEFT_BOTTOM,
                tr("weekly_exhausted_sub"),
                FontId::proportional(10.0 * fs),
                pal.text_muted,
            );
            tooltip = tr("weekly_exhausted_sub").to_string();
        }
        Some(b) => {
            let (reset_txt, reset_tip) =
                format_reset_label(b.reset_ts, now_ts, reset_time_format, true, None);
            let reset_col = match b.reset_ts {
                None => pal.text_muted,
                Some(rt) if rt <= now_ts => pal.color_warn,
                _ => pal.text_secondary,
            };
            p.text(
                Pos2::new(inner.right(), inner.top()),
                Align2::RIGHT_TOP,
                &reset_txt,
                FontId::proportional(11.0 * fs),
                reset_col,
            );

            let pct_txt = format_scaled_pct(b.raw_remaining_pct, scale_factor);
            let pct_col = quota_color(b.raw_remaining_pct, false, pal);
            let pct_galley = p.layout_no_wrap(pct_txt, FontId::proportional(23.0 * fs), pct_col);
            let pct_pos = Pos2::new(inner.left(), inner.top() + 16.0 * fs);
            let pct_w = pct_galley.size().x;
            p.galley(pct_pos, pct_galley, pct_col);

            let max_txt = format!("/ {}", format_max_pct(scale_factor));
            p.text(
                Pos2::new(inner.left() + pct_w + 5.0, inner.top() + 38.0 * fs),
                Align2::LEFT_BOTTOM,
                &max_txt,
                FontId::proportional(11.0 * fs),
                pal.text_muted,
            );

            let (rate_txt, eta_txt, eta_col) = match estimate {
                None => (String::new(), tr("pending_trend").to_string(), pal.text_muted),
                Some(e) if e.status == "insufficient_data" => {
                    (String::new(), tr("pending_trend").to_string(), pal.text_muted)
                }
                Some(e) if e.status == "depleted" => {
                    (String::new(), tr("depleted").to_string(), pal.color_danger)
                }
                Some(e) if e.status == "idle" => (
                    "0%/h".to_string(),
                    tr("idle_no_burn").to_string(),
                    pal.text_muted,
                ),
                Some(e) if e.status == "burning" => {
                    if let Some(eta_ts) = e.eta_ts {
                        let r_str = format!("-{:.1}%/h", e.burn_rate_per_hour);
                        let eta_clock = format_absolute_time(eta_ts, now_ts, true, None);
                        if e.will_exhaust_before_reset == Some(true) {
                            if let Some(rts) = b.reset_ts {
                                let delta = format_duration_loc((rts - eta_ts).max(0.0), None);
                                let col = if (eta_ts - now_ts) < 3600.0 {
                                    pal.color_danger
                                } else {
                                    pal.color_warn
                                };
                                (
                                    r_str,
                                    tr_fmt(
                                        "eta_before_reset",
                                        &[("clock", &eta_clock), ("delta", &delta)],
                                    ),
                                    col,
                                )
                            } else {
                                (r_str, tr("eta_safe").to_string(), pal.color_ok)
                            }
                        } else {
                            (r_str, tr("eta_safe").to_string(), pal.color_ok)
                        }
                    } else {
                        (String::new(), "—".to_string(), pal.text_muted)
                    }
                }
                _ => (String::new(), "—".to_string(), pal.text_muted),
            };

            if !rate_txt.is_empty() {
                p.text(
                    Pos2::new(inner.right(), inner.top() + 38.0 * fs),
                    Align2::RIGHT_BOTTOM,
                    &rate_txt,
                    FontId::proportional(10.5 * fs),
                    pal.text_muted,
                );
            }

            draw_bar(
                p,
                inner.left(),
                inner.bottom() - 18.0 * fs,
                inner.width(),
                (b.raw_remaining_pct / 100.0).clamp(0.0, 1.0) as f32,
                pal.track_bg,
                pct_col,
            );

            p.text(
                Pos2::new(inner.left(), inner.bottom()),
                Align2::LEFT_BOTTOM,
                &eta_txt,
                FontId::proportional(10.5 * fs),
                eta_col,
            );

            let mut parts = vec![reset_tip];
            if scale_factor > 1.01 {
                let raw_s = format!("{:.0}%", b.raw_remaining_pct);
                parts.push(tr_fmt("tooltip_raw", &[("pct", &raw_s)]));
            }
            parts.push(tr("card_toggle_tip").to_string());
            tooltip = parts.join("\n");
        }
    }

    resp.on_hover_text(tooltip).clicked()
}

fn draw_bar(
    painter: &egui::Painter,
    x: f32,
    y: f32,
    w: f32,
    ratio: f32,
    track: egui::Color32,
    fill: egui::Color32,
) {
    let h = 5.0_f32;
    let r = h * 0.5;
    painter.rect_filled(Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h)), r, track);
    if ratio > 0.005 {
        let fw = (w * ratio).max(h).min(w);
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(x, y), Vec2::new(fw, h)),
            r,
            fill,
        );
    }
}
