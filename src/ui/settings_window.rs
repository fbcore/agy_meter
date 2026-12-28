//! Native secondary egui viewport for Settings & History (4 tabs, always-on-top synced).

use std::collections::BTreeMap;

use egui::{Color32, Context, RichText, ScrollArea, Stroke, Ui, Vec2, ViewportBuilder, ViewportId};

use crate::analytics::burn_rate::ActiveBurnStats;
use crate::autostart::set_windows_autostart;
use crate::cli::warmup_manager::{compute_reset_optimization_plan, describe_warmup_preview};
use crate::config::{AppConfig, GROUP_CLAUDE, GROUP_GEMINI};
use crate::i18n::{format_duration_loc, local_datetime, tr, tr_fmt};
use crate::storage::db::UsageDatabase;
use crate::storage::models::{now_unix_secs, short_account_label, UsageSnapshot};
use crate::ui::theme::{
    apply_egui_visuals, format_scaled_pct, get_palette, series_color_for_theme, ThemePalette,
};

#[derive(Debug, Clone)]
pub struct SettingsState {
    pub open: bool,
    pub tab: usize,
    pub draft: AppConfig,
    pub scale_overrides: BTreeMap<String, Option<f64>>,
    pub model_inputs: BTreeMap<String, (String, String)>,
    pub early_only: bool,
    pub confirm_warmup_group: Option<String>,
    pub last_snapshot: Option<UsageSnapshot>,
    pub burn_stats_by_group: BTreeMap<String, Option<ActiveBurnStats>>,
}

pub enum SettingsAction {
    None,
    Saved {
        new_config: AppConfig,
        scales_changed: bool,
    },
    SwitchAccount,
    TestWarmup(String),
}

impl SettingsState {
    pub fn closed(config: &AppConfig) -> Self {
        Self {
            open: false,
            tab: 0,
            draft: config.clone(),
            scale_overrides: BTreeMap::new(),
            model_inputs: BTreeMap::new(),
            early_only: false,
            confirm_warmup_group: None,
            last_snapshot: None,
            burn_stats_by_group: BTreeMap::new(),
        }
    }

    pub fn open_with(
        &mut self,
        config: &AppConfig,
        db: &UsageDatabase,
        tab: usize,
        early_only: bool,
        snapshot: Option<UsageSnapshot>,
        burn_stats_by_group: BTreeMap<String, Option<ActiveBurnStats>>,
    ) {
        self.open = true;
        self.tab = tab.min(3);
        self.draft = config.clone();
        self.early_only = early_only;
        self.confirm_warmup_group = None;
        self.last_snapshot = snapshot;
        self.burn_stats_by_group = burn_stats_by_group;

        self.scale_overrides.clear();
        for a in db.list_accounts() {
            self.scale_overrides.insert(a.email, a.scale_override);
        }
        self.model_inputs.clear();
        for g in [GROUP_GEMINI, GROUP_CLAUDE] {
            self.model_inputs
                .insert(g.to_string(), config.get_warmup_model(g));
        }
    }
}

pub fn show_settings_viewport(
    ctx: &Context,
    state: &mut SettingsState,
    db: &UsageDatabase,
    current_config: &AppConfig,
    parent_always_on_top: bool,
) -> SettingsAction {
    if !state.open {
        return SettingsAction::None;
    }

    let mut builder = ViewportBuilder::default()
        .with_title(tr("settings_title"))
        .with_inner_size([800.0, 650.0])
        .with_min_inner_size([680.0, 520.0])
        .with_resizable(true);
    if current_config.always_on_top || parent_always_on_top {
        builder = builder.with_always_on_top();
    }

    let pal = get_palette(&state.draft.theme);
    let fs = state.draft.font_scale as f32;
    let mut action = SettingsAction::None;
    let mut close_requested = false;

    ctx.show_viewport_immediate(
        ViewportId::from_hash_of("agy_meter_settings"),
        builder,
        |vp_ctx, _class| {
            apply_egui_visuals(vp_ctx, &pal);
            if vp_ctx.input(|i| i.viewport().close_requested()) {
                close_requested = true;
            }

            let bg_solid = Color32::from_rgb(pal.bg_dark.r(), pal.bg_dark.g(), pal.bg_dark.b());

            egui::TopBottomPanel::top("settings_tabs")
                .show_separator_line(false)
                .frame(
                    egui::Frame::NONE.fill(bg_solid).inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 14,
                        bottom: 8,
                    }),
                )
                .show(vp_ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().button_padding = Vec2::new(12.0, 5.0);
                        for (idx, key) in [
                            (0, "tab_general"),
                            (1, "tab_accounts"),
                            (2, "tab_warmup"),
                            (3, "tab_resets"),
                        ] {
                            let active = state.tab == idx;
                            let text = RichText::new(tr(key))
                                .size(12.5 * fs)
                                .color(if active {
                                    pal.text_primary
                                } else {
                                    pal.text_secondary
                                });
                            let btn = egui::Button::new(if active { text.strong() } else { text })
                                .fill(if active {
                                    pal.bg_card
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(if active {
                                    Stroke::new(1.0, pal.border_subtle)
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(6.0)
                                .min_size(Vec2::new(0.0, 30.0));
                            if ui.add(btn).clicked() {
                                state.tab = idx;
                            }
                        }
                    });
                });

            egui::TopBottomPanel::bottom("settings_footer")
                .show_separator_line(false)
                .frame(
                    egui::Frame::NONE.fill(bg_solid).inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 10,
                        bottom: 14,
                    }),
                )
                .show(vp_ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.spacing_mut().button_padding = Vec2::new(14.0, 5.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let save_btn = egui::Button::new(
                                RichText::new(tr("btn_save"))
                                    .size(12.0 * fs)
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(pal.color_accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(6.0)
                            .min_size(Vec2::new(86.0, 30.0));
                            if ui.add(save_btn).clicked() {
                                if state.draft.start_with_windows
                                    != current_config.start_with_windows
                                {
                                    set_windows_autostart(state.draft.start_with_windows);
                                }
                                for (g, (m, ef)) in &state.model_inputs {
                                    let m_trim = m.trim();
                                    if !m_trim.is_empty() {
                                        state
                                            .draft
                                            .warmup_models
                                            .insert(g.clone(), vec![m_trim.to_string(), ef.clone()]);
                                    }
                                }
                                let mut scales_changed = false;
                                for (email, new_ov) in &state.scale_overrides {
                                    if let Some(a) = db.get_account(email) {
                                        if a.scale_override != *new_ov {
                                            let _ = db.set_account_scale_override(email, *new_ov);
                                            scales_changed = true;
                                        }
                                    }
                                }
                                state.draft.clamp();
                                state.draft.save();
                                action = SettingsAction::Saved {
                                    new_config: state.draft.clone(),
                                    scales_changed,
                                };
                                close_requested = true;
                            }

                            let cancel_btn = egui::Button::new(
                                RichText::new(tr("btn_cancel"))
                                    .size(12.0 * fs)
                                    .color(pal.text_primary),
                            )
                            .corner_radius(6.0)
                            .min_size(Vec2::new(78.0, 30.0));
                            if ui.add(cancel_btn).clicked() {
                                close_requested = true;
                            }
                        });
                    });
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::NONE
                        .fill(bg_solid)
                        .inner_margin(egui::Margin::symmetric(16, 0)),
                )
                .show(vp_ctx, |ui| {
                    let avail = ui.available_size();
                    egui::Frame::NONE
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0, pal.border_subtle))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(
                                (avail.x - 32.0).max(200.0),
                                (avail.y - 32.0).max(160.0),
                            ));
                            ui.set_max_width((avail.x - 32.0).max(200.0));
                            ui.set_max_height((avail.y - 32.0).max(160.0));
                            match state.tab {
                                0 => draw_general_tab(ui, &mut state.draft, &pal, fs),
                                1 => {
                                    if draw_accounts_tab(
                                        ui,
                                        db,
                                        &mut state.scale_overrides,
                                        &pal,
                                        fs,
                                    ) {
                                        action = SettingsAction::SwitchAccount;
                                    }
                                }
                                2 => {
                                    draw_warmup_tab(ui, state, db, &pal, fs);
                                }
                                _ => {
                                    draw_resets_tab(ui, db, &mut state.early_only, &pal, fs);
                                }
                            }
                        });

                    // Optional warmup test confirmation modal
                    if let Some(group) = state.confirm_warmup_group.clone() {
                        let (m_id, effort) = state
                            .model_inputs
                            .get(&group)
                            .cloned()
                            .unwrap_or_else(|| state.draft.get_warmup_model(&group));
                        egui::Window::new(tr("warmup_confirm_title"))
                            .collapsible(false)
                            .resizable(false)
                            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                            .show(vp_ctx, |ui| {
                                ui.add_space(4.0);
                                ui.label(tr_fmt(
                                    "warmup_confirm_body",
                                    &[("group", &group), ("model", &m_id), ("effort", &effort)],
                                ));
                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if ui
                                        .add(
                                            egui::Button::new(tr("btn_yes"))
                                                .min_size(Vec2::new(72.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        action = SettingsAction::TestWarmup(group.clone());
                                        state.confirm_warmup_group = None;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(tr("btn_no"))
                                                .min_size(Vec2::new(72.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        state.confirm_warmup_group = None;
                                    }
                                });
                            });
                    }
                });
        },
    );

    if close_requested {
        state.open = false;
        state.confirm_warmup_group = None;
    }

    action
}

fn draw_general_tab(ui: &mut Ui, draft: &mut AppConfig, pal: &ThemePalette, fs: f32) {
    ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().slider_width = 210.0;
        egui::Grid::new("general_grid")
            .num_columns(2)
            .spacing([20.0, 12.0])
            .show(ui, |ui| {
                // Language
                ui.label(RichText::new(tr("lbl_language")).size(12.0 * fs));
                egui::ComboBox::from_id_salt("cfg_lang")
                    .selected_text(match draft.language.as_str() {
                        "en" => tr("lang_en"),
                        "ko" => tr("lang_ko"),
                        _ => tr("lang_system"),
                    })
                    .width(245.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut draft.language, "system".to_string(), tr("lang_system"));
                        ui.selectable_value(&mut draft.language, "en".to_string(), tr("lang_en"));
                        ui.selectable_value(&mut draft.language, "ko".to_string(), tr("lang_ko"));
                    });
                ui.end_row();

                // Theme
                ui.label(RichText::new(tr("lbl_theme")).size(12.0 * fs));
                egui::ComboBox::from_id_salt("cfg_theme")
                    .selected_text(if draft.theme == "light" {
                        tr("theme_light")
                    } else {
                        tr("theme_dark")
                    })
                    .width(245.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut draft.theme, "dark".to_string(), tr("theme_dark"));
                        ui.selectable_value(&mut draft.theme, "light".to_string(), tr("theme_light"));
                    });
                ui.end_row();

                // Text size
                ui.label(RichText::new(tr("lbl_font_scale")).size(12.0 * fs));
                let cur_fs_lbl = if draft.font_scale < 0.95 {
                    tr("font_small")
                } else if draft.font_scale < 1.08 {
                    tr("font_default")
                } else if draft.font_scale < 1.22 {
                    tr("font_large")
                } else {
                    tr("font_xlarge")
                };
                egui::ComboBox::from_id_salt("cfg_font_scale")
                    .selected_text(cur_fs_lbl)
                    .width(245.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut draft.font_scale, 0.90, tr("font_small"));
                        ui.selectable_value(&mut draft.font_scale, 1.00, tr("font_default"));
                        ui.selectable_value(&mut draft.font_scale, 1.15, tr("font_large"));
                        ui.selectable_value(&mut draft.font_scale, 1.30, tr("font_xlarge"));
                    });
                ui.end_row();

                // Reset time format
                ui.label(RichText::new(tr("lbl_reset_fmt")).size(12.0 * fs));
                egui::ComboBox::from_id_salt("cfg_reset_fmt")
                    .selected_text(match draft.reset_time_format.as_str() {
                        "relative" => tr("fmt_rel"),
                        "both" => tr("fmt_both"),
                        _ => tr("fmt_abs"),
                    })
                    .width(245.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.reset_time_format,
                            "absolute".to_string(),
                            tr("fmt_abs"),
                        );
                        ui.selectable_value(
                            &mut draft.reset_time_format,
                            "relative".to_string(),
                            tr("fmt_rel"),
                        );
                        ui.selectable_value(
                            &mut draft.reset_time_format,
                            "both".to_string(),
                            tr("fmt_both"),
                        );
                    });
                ui.end_row();

                // Poll interval
                ui.label(RichText::new(tr("lbl_poll")).size(12.0 * fs));
                ui.add(
                    egui::Slider::new(&mut draft.poll_interval_sec, 30..=600)
                        .suffix(tr("unit_sec"))
                        .step_by(15.0),
                );
                ui.end_row();

                // Opacity
                ui.label(RichText::new(tr("lbl_opacity")).size(12.0 * fs));
                ui.add(egui::Slider::new(&mut draft.opacity, 0.55..=1.0).step_by(0.05));
                ui.end_row();
            });

        ui.add_space(16.0);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.checkbox(&mut draft.always_on_top, RichText::new(tr("chk_top")).size(12.0 * fs));
            ui.checkbox(
                &mut draft.notify_on_usable_recovery,
                RichText::new(tr("chk_usable_notify")).size(12.0 * fs),
            );
            ui.checkbox(
                &mut draft.high_precision_on_manual_refresh,
                RichText::new(tr("chk_precision")).size(12.0 * fs),
            );
            ui.checkbox(
                &mut draft.start_with_windows,
                RichText::new(tr("chk_autostart")).size(12.0 * fs),
            );
        });

        ui.add_space(16.0);
        ui.label(
            RichText::new(tr("general_note"))
                .size(11.0 * fs)
                .color(pal.text_muted),
        );
    });
}

fn draw_accounts_tab(
    ui: &mut Ui,
    db: &UsageDatabase,
    overrides: &mut BTreeMap<String, Option<f64>>,
    pal: &ThemePalette,
    fs: f32,
) -> bool {
    let mut switch_clicked = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("accounts_note"))
                .size(11.5 * fs)
                .color(pal.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let btn = egui::Button::new(RichText::new(tr("btn_switch_account")).size(11.5 * fs))
                .corner_radius(6.0)
                .min_size(Vec2::new(108.0, 28.0));
            if ui.add(btn).clicked() {
                switch_clicked = true;
            }
        });
    });
    ui.add_space(10.0);

    let accounts = db.list_accounts();
    ScrollArea::both().id_salt("accounts_scroll").show(ui, |ui| {
        egui::Grid::new("accounts_grid")
            .striped(true)
            .num_columns(5)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new(tr("col_color")).strong());
                ui.label(RichText::new(tr("col_email")).strong());
                ui.label(RichText::new(tr("col_tier")).strong());
                ui.label(RichText::new(tr("col_detected")).strong());
                ui.label(RichText::new(tr("col_override")).strong());
                ui.end_row();

                for a in &accounts {
                    let dot_col = series_color_for_theme(&a.color_hex, pal.is_light);
                    ui.label(RichText::new("●").color(dot_col));
                    ui.label(RichText::new(&a.email).size(11.5 * fs));
                    ui.label(RichText::new(a.tier_name.as_deref().unwrap_or("—")).size(11.5 * fs));
                    let scale_str = if (a.detected_scale - a.detected_scale.round()).abs() < 0.05 {
                        format!("{:.0}", a.detected_scale)
                    } else {
                        format!("{:.1}", a.detected_scale)
                    };
                    let det = format!(
                        "{scale_str}x ({}%)",
                        (a.detected_scale * 100.0).round() as i64
                    );
                    ui.label(RichText::new(det).size(11.5 * fs));

                    let entry = overrides.entry(a.email.clone()).or_insert(a.scale_override);
                    let sel_lbl = match *entry {
                        None => tr("scale_auto"),
                        Some(v) if v >= 19.5 => tr("scale_20x"),
                        Some(v) if v >= 4.5 => tr("scale_5x"),
                        _ => tr("scale_1x"),
                    };
                    egui::ComboBox::from_id_salt(format!("scale_{}", a.email))
                        .selected_text(sel_lbl)
                        .width(175.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(entry, None, tr("scale_auto"));
                            ui.selectable_value(entry, Some(1.0), tr("scale_1x"));
                            ui.selectable_value(entry, Some(5.0), tr("scale_5x"));
                            ui.selectable_value(entry, Some(20.0), tr("scale_20x"));
                        });
                    ui.end_row();
                }
            });
    });

    switch_clicked
}

fn draw_warmup_tab(
    ui: &mut Ui,
    state: &mut SettingsState,
    db: &UsageDatabase,
    pal: &ThemePalette,
    fs: f32,
) {
    ScrollArea::vertical().id_salt("warmup_scroll").show(ui, |ui| {
        // Summary card
        egui::Frame::NONE
            .fill(pal.bg_card_alt)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr("warmup_summary_title")).strong().size(12.0 * fs));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(tr("warmup_summary_body"))
                        .color(pal.text_secondary)
                        .size(11.0 * fs),
                );
            });

        ui.add_space(10.0);
        // Trigger timing (3 options: optimize for work schedule / after reset / idle 100%)
        ui.label(RichText::new(tr("warmup_trigger_title")).strong().size(12.0 * fs));
        ui.add_space(4.0);
        let cur_mode = state.draft.effective_warmup_mode().to_string();
        if ui
            .radio(
                cur_mode == "target_reset",
                RichText::new(tr("warmup_rb_optimize")).strong().size(11.5 * fs),
            )
            .clicked()
        {
            state.draft.warmup_mode = "target_reset".to_string();
            state.draft.warmup_on_idle_100 = false;
        }
        ui.indent("ind_opt_desc", |ui| {
            ui.label(
                RichText::new(tr("warmup_rb_optimize_desc"))
                    .color(pal.text_secondary)
                    .size(11.0 * fs),
            );
        });

        if state.draft.effective_warmup_mode() == "target_reset" {
            let now_ts = now_unix_secs();
            let sel_group = state.draft.selected_group.clone();
            let stats = state
                .burn_stats_by_group
                .get(&sel_group)
                .cloned()
                .flatten();
            let cur_rst = state
                .last_snapshot
                .as_ref()
                .and_then(|s| s.find_bucket(&sel_group, "5h"))
                .and_then(|b| b.reset_ts);
            let plan = compute_reset_optimization_plan(&state.draft, now_ts, stats.clone(), cur_rst);

            ui.add_space(4.0);
            ui.indent("ind_opt_card", |ui| {
                egui::Frame::NONE
                    .fill(pal.bg_card_alt)
                    .stroke(Stroke::new(1.0, pal.border_subtle))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 4.0).max(260.0));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(RichText::new(tr("lbl_work_start")).size(11.0 * fs));
                            ui.add(
                                egui::DragValue::new(&mut state.draft.work_start_hour)
                                    .range(0..=23)
                                    .custom_formatter(|n, _| format!("{:02}", n as i32)),
                            );
                            ui.label(":");
                            ui.add(
                                egui::DragValue::new(&mut state.draft.work_start_minute)
                                    .range(0..=59)
                                    .custom_formatter(|n, _| format!("{:02}", n as i32)),
                            );
                            ui.add_space(12.0);
                            ui.label(RichText::new(tr("lbl_work_duration")).size(11.0 * fs));
                            ui.add(
                                egui::DragValue::new(&mut state.draft.work_duration_hours)
                                    .range(2.0..=12.0)
                                    .speed(0.5)
                                    .suffix(tr("unit_hrs")),
                            );
                        });
                        ui.add_space(6.0);
                        let margin_s = format!("{:.0}", state.draft.optimize_safety_margin_pct);
                        ui.checkbox(
                            &mut state.draft.optimize_use_burn_rate,
                            RichText::new(tr_fmt(
                                "chk_use_burn_rate",
                                &[("margin", &margin_s)],
                            ))
                            .size(11.0 * fs),
                        );
                        ui.add_space(2.0);
                        let stats_line = if let Some(ref st) = stats {
                            let rate_s = format!("{:.1}", st.avg_raw_pct_per_hour);
                            let sess_s = st.session_count.to_string();
                            let hrs_s = format!("{:.1}", 100.0 / st.avg_raw_pct_per_hour.max(2.0));
                            tr_fmt(
                                "lbl_burn_stats_found",
                                &[("rate", &rate_s), ("sessions", &sess_s), ("hours", &hrs_s)],
                            )
                        } else {
                            tr("lbl_burn_stats_none").to_string()
                        };
                        ui.label(
                            RichText::new(stats_line)
                                .color(pal.text_secondary)
                                .size(10.5 * fs),
                        );

                        let ws_s = local_datetime(plan.work_start_ts).format("%H:%M").to_string();
                        let we_s = local_datetime(plan.work_end_ts).format("%H:%M").to_string();
                        let tgt_s = local_datetime(plan.target_reset_ts).format("%H:%M").to_string();
                        let fire_s = local_datetime(plan.fire_ts).format("%H:%M").to_string();
                        ui.label(
                            RichText::new(tr_fmt(
                                "lbl_opt_target_line",
                                &[
                                    ("start", &ws_s),
                                    ("end", &we_s),
                                    ("target", &tgt_s),
                                    ("fire", &fire_s),
                                ],
                            ))
                            .color(pal.color_accent)
                            .strong()
                            .size(11.0 * fs),
                        );
                    });
            });
            ui.add_space(6.0);
        }

        if ui
            .radio(
                cur_mode == "after_reset",
                RichText::new(tr("warmup_rb_after")).strong().size(11.5 * fs),
            )
            .clicked()
        {
            state.draft.warmup_mode = "after_reset".to_string();
            state.draft.warmup_on_idle_100 = false;
        }
        ui.indent("ind_after_desc", |ui| {
            ui.label(
                RichText::new(tr("warmup_rb_after_desc"))
                    .color(pal.text_secondary)
                    .size(11.0 * fs),
            );
        });
        ui.add_space(2.0);
        if ui
            .radio(
                cur_mode == "idle_100",
                RichText::new(tr("warmup_rb_idle")).strong().size(11.5 * fs),
            )
            .clicked()
        {
            state.draft.warmup_mode = "idle_100".to_string();
            state.draft.warmup_on_idle_100 = true;
        }
        ui.indent("ind_idle_desc", |ui| {
            ui.label(
                RichText::new(tr("warmup_rb_idle_desc"))
                    .color(pal.text_secondary)
                    .size(11.0 * fs),
            );
        });

        ui.add_space(10.0);
        // Live preview card
        let preview_txt = describe_warmup_preview(
            &state.draft.warmup_enabled_groups,
            &state.model_inputs,
            &state.draft,
            state.last_snapshot.as_ref(),
            &state.burn_stats_by_group,
            now_unix_secs(),
        );
        egui::Frame::NONE
            .fill(pal.active_pill_bg)
            .stroke(Stroke::new(1.0, pal.active_pill_border))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(tr("warmup_preview_title"))
                        .color(pal.color_accent)
                        .strong()
                        .size(11.5 * fs),
                );
                ui.add_space(2.0);
                ui.label(RichText::new(preview_txt).size(11.0 * fs));
            });

        ui.add_space(10.0);
        ui.label(RichText::new(tr("warmup_groups_title")).strong().size(12.0 * fs));
        ui.add_space(4.0);
        egui::Grid::new("warmup_groups_grid")
            .num_columns(5)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                for g in [GROUP_GEMINI, GROUP_CLAUDE] {
                    let g_label = if g == GROUP_GEMINI {
                        tr("group_gemini")
                    } else {
                        tr("group_claude")
                    };
                    let on = state
                        .draft
                        .warmup_enabled_groups
                        .entry(g.to_string())
                        .or_insert(false);
                    ui.checkbox(on, RichText::new(g_label).size(11.5 * fs));
                    ui.label(RichText::new(tr("lbl_model")).size(11.5 * fs));
                    let (m_str, ef_str) = state
                        .model_inputs
                        .entry(g.to_string())
                        .or_insert_with(|| state.draft.get_warmup_model(g));
                    ui.add(egui::TextEdit::singleline(m_str).desired_width(185.0));
                    egui::ComboBox::from_id_salt(format!("ef_{g}"))
                        .selected_text(ef_str.as_str())
                        .width(76.0)
                        .show_ui(ui, |ui| {
                            for ef in ["low", "medium", "high"] {
                                ui.selectable_value(ef_str, ef.to_string(), ef);
                            }
                        });
                    if ui
                        .add(
                            egui::Button::new(RichText::new(tr("btn_test")).size(11.5 * fs))
                                .corner_radius(6.0)
                                .min_size(Vec2::new(72.0, 26.0)),
                        )
                        .clicked()
                    {
                        state.confirm_warmup_group = Some(g.to_string());
                    }
                    ui.end_row();
                }
            });

        ui.add_space(8.0);
        let is_opt_mode = state.draft.effective_warmup_mode() == "target_reset";
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_enabled_ui(!is_opt_mode, |ui| {
                ui.checkbox(
                    &mut state.draft.warmup_active_hours_enabled,
                    RichText::new(tr("chk_active_hours")).size(11.5 * fs),
                );
                ui.add(
                    egui::DragValue::new(&mut state.draft.warmup_start_hour)
                        .range(0..=23)
                        .suffix(tr("unit_hr")),
                );
                ui.label("~");
                ui.add(
                    egui::DragValue::new(&mut state.draft.warmup_end_hour)
                        .range(1..=24)
                        .suffix(tr("unit_hr")),
                );
            });
            if is_opt_mode {
                ui.label(
                    RichText::new(tr("active_hours_ignored_note"))
                        .color(pal.text_muted)
                        .size(10.5 * fs),
                );
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("lbl_cooldown")).size(11.5 * fs));
            ui.add(
                egui::DragValue::new(&mut state.draft.warmup_cooldown_min)
                    .range(5..=240)
                    .suffix(tr("unit_min")),
            );
        });

        ui.add_space(12.0);
        ui.label(
            RichText::new(tr("warmup_history_title"))
                .color(pal.text_secondary)
                .strong()
                .size(11.5 * fs),
        );
        ui.add_space(4.0);
        let records = db.list_recent_warmups(30);
        ScrollArea::horizontal()
            .id_salt("warmup_hist_hscroll")
            .show(ui, |ui| {
                egui::Grid::new("warmup_hist_grid")
                    .striped(true)
                    .num_columns(5)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new(tr("col_time")).strong());
                        ui.label(RichText::new(tr("col_email")).strong());
                        ui.label(RichText::new(tr("col_group")).strong());
                        ui.label(RichText::new(tr("lbl_model").trim_end_matches(':')).strong());
                        ui.label(RichText::new(tr("col_status")).strong());
                        ui.end_row();
                        for rec in records {
                            let dt = local_datetime(rec.ts).format("%m/%d %H:%M:%S").to_string();
                            let col = if rec.status == "success" {
                                pal.color_ok
                            } else if rec.status == "error" {
                                pal.color_danger
                            } else {
                                pal.text_secondary
                            };
                            let st = if rec.detail.is_empty() {
                                rec.status.clone()
                            } else {
                                format!("{} — {}", rec.status, rec.detail)
                            };
                            ui.label(dt);
                            ui.label(short_account_label(&rec.account_email));
                            ui.label(rec.model_group);
                            ui.label(rec.model_used);
                            ui.label(RichText::new(st).color(col));
                            ui.end_row();
                        }
                    });
            });
    });
}

fn draw_resets_tab(
    ui: &mut Ui,
    db: &UsageDatabase,
    early_only: &mut bool,
    pal: &ThemePalette,
    fs: f32,
) {
    let early_total = db.count_early_resets(None, None);
    ui.horizontal(|ui| {
        ui.checkbox(early_only, RichText::new(tr("chk_early_only")).size(11.5 * fs));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let cnt_s = early_total.to_string();
            ui.label(
                RichText::new(tr_fmt("lbl_early_total", &[("count", &cnt_s)]))
                    .color(pal.color_gold)
                    .strong()
                    .size(11.5 * fs),
            );
        });
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(tr("resets_note"))
            .size(10.5 * fs)
            .color(pal.text_muted),
    );
    ui.add_space(8.0);

    let events = db.list_reset_events(None, None, None, None, *early_only, 200);
    ScrollArea::both().id_salt("resets_scroll").show(ui, |ui| {
        egui::Grid::new("resets_grid")
            .striped(true)
            .num_columns(7)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                ui.label(RichText::new(tr("col_time")).strong());
                ui.label(RichText::new(tr("col_email")).strong());
                ui.label(RichText::new(tr("col_kind")).strong());
                ui.label(RichText::new(tr("col_bucket")).strong());
                ui.label(RichText::new(tr("col_change")).strong());
                ui.label(RichText::new(tr("col_expected")).strong());
                ui.label(RichText::new(tr("col_delta")).strong());
                ui.end_row();

                for ev in events {
                    let dt = local_datetime(ev.ts).format("%Y-%m-%d %H:%M").to_string();
                    let is_early = ev.kind == "early_reset";
                    let kind_txt = if is_early {
                        tr("kind_early")
                    } else {
                        tr("kind_scheduled")
                    };
                    let kind_col = if is_early {
                        pal.color_gold
                    } else {
                        pal.text_secondary
                    };
                    let win_lbl = if ev.bucket_window == "weekly" {
                        tr("window_weekly")
                    } else {
                        tr("window_5h")
                    };
                    let prev_s = format_scaled_pct(ev.prev_raw_pct, ev.scale_factor);
                    let curr_s = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor);
                    let mut change = format!("{prev_s} → {curr_s}");
                    if ev.scale_factor > 1.01 {
                        change.push_str(&format!(
                            " ({:.0}→{:.0}%)",
                            ev.prev_raw_pct, ev.curr_raw_pct
                        ));
                    }
                    let exp_txt = ev
                        .expected_reset_ts
                        .map(|t| local_datetime(t).format("%m/%d %H:%M").to_string())
                        .unwrap_or_else(|| "—".to_string());
                    let delta_txt = if is_early {
                        format_duration_loc(ev.early_by_sec, None)
                    } else {
                        "—".to_string()
                    };

                    ui.label(dt);
                    ui.label(short_account_label(&ev.account_email));
                    ui.label(RichText::new(kind_txt).color(kind_col));
                    ui.label(format!("{} · {win_lbl}", ev.model_group));
                    ui.label(change);
                    ui.label(exp_txt);
                    ui.label(RichText::new(delta_txt).color(if is_early {
                        pal.color_gold
                    } else {
                        pal.text_secondary
                    }));
                    ui.end_row();
                }
            });
    });
}
