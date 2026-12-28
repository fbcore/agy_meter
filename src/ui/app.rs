//! Main frameless desktop widget built with eframe / egui.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use egui::{
    Color32, Context, CursorIcon, Pos2, Rect, ResizeDirection, RichText, Sense, Stroke, StrokeKind,
    Vec2, ViewportCommand,
};

use crate::cli::warmup_manager::describe_warmup_preview;
use crate::config::{AppConfig, WindowGeometry, GROUP_CLAUDE, GROUP_GEMINI};
use crate::controller::{BackendCmd, UiUpdate, ViewSnapshot};
use crate::i18n::{format_absolute_time, format_duration_loc, format_reset_label, local_datetime, set_language, tr, tr_fmt};
use crate::single_instance::SingleInstanceGuard;
use crate::storage::db::UsageDatabase;
use crate::storage::models::{format_duration_compact, short_account_label};
use crate::ui::burn_chart::show_burn_chart;
use crate::ui::quota_cards::show_quota_cards;
use crate::ui::settings_window::{show_settings_viewport, SettingsAction, SettingsState};
use crate::ui::theme::{
    apply_egui_visuals, apply_opacity, format_scaled_pct, get_palette, icon_button,
    install_windows_fonts, quota_color, series_color_for_theme, with_alpha, IconKind,
    ThemePalette,
};
use crate::ui::tray::{MeterTray, TrayAction};

pub const EXPANDED_DEFAULT_W: f32 = 460.0;
pub const EXPANDED_DEFAULT_H: f32 = 475.0;
pub const COMPACT_W: f32 = 365.0;
pub const COMPACT_H: f32 = 42.0;
const EDGE_MARGIN: f32 = 7.0;

pub struct MeterApp {
    config: AppConfig,
    db: Arc<UsageDatabase>,
    cmd_tx: Sender<BackendCmd>,
    ui_rx: Receiver<UiUpdate>,
    wake_rx: Receiver<()>,
    tray: Option<MeterTray>,
    controller_handle: Option<JoinHandle<()>>,
    _instance_guard: SingleInstanceGuard,

    view: Option<ViewSnapshot>,
    logged_out_msg: Option<String>,
    usable_banner: Option<String>,
    connected: bool,
    status_text: String,
    hidden_accounts: HashSet<String>,
    settings: SettingsState,
    window_visible: bool,
    expanded_size: Vec2,
    pending_save_geo: bool,
    last_geo: Option<WindowGeometry>,
    shutting_down: bool,
}

impl MeterApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: AppConfig,
        db: Arc<UsageDatabase>,
        cmd_tx: Sender<BackendCmd>,
        ui_rx: Receiver<UiUpdate>,
        wake_rx: Receiver<()>,
        tray: Option<MeterTray>,
        controller_handle: JoinHandle<()>,
        instance_guard: SingleInstanceGuard,
    ) -> Self {
        set_language(&config.language);
        install_windows_fonts(&cc.egui_ctx);
        let pal = get_palette(&config.theme);
        apply_egui_visuals(&cc.egui_ctx, &pal);

        let expanded_size = config
            .window_geometry
            .as_ref()
            .filter(|g| g.w >= 360 && g.h >= 320)
            .map(|g| Vec2::new(g.w as f32, g.h as f32))
            .unwrap_or(Vec2::new(EXPANDED_DEFAULT_W, EXPANDED_DEFAULT_H));

        let settings = SettingsState::closed(&config);
        Self {
            config,
            db,
            cmd_tx,
            ui_rx,
            wake_rx,
            tray,
            controller_handle: Some(controller_handle),
            _instance_guard: instance_guard,
            view: None,
            logged_out_msg: None,
            usable_banner: None,
            connected: false,
            status_text: tr("connecting").to_string(),
            hidden_accounts: HashSet::new(),
            settings,
            window_visible: true,
            expanded_size,
            pending_save_geo: false,
            last_geo: None,
            shutting_down: false,
        }
    }

    fn show_window(&mut self, ctx: &Context) {
        self.window_visible = true;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn hide_window(&mut self, ctx: &Context) {
        self.window_visible = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
    }

    fn set_compact_mode(&mut self, ctx: &Context, compact: bool) {
        if self.config.compact_mode == compact {
            return;
        }
        self.config.compact_mode = compact;
        self.config.save();
        let target = if compact {
            Vec2::new(COMPACT_W, COMPACT_H)
        } else {
            self.expanded_size
        };
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(target));
        ctx.request_repaint();
    }

    fn toggle_theme(&mut self, ctx: &Context) {
        self.config.theme = if self.config.theme == "light" {
            "dark".to_string()
        } else {
            "light".to_string()
        };
        self.config.save();
        let pal = get_palette(&self.config.theme);
        apply_egui_visuals(ctx, &pal);
        let _ = self.cmd_tx.send(BackendCmd::ReloadConfig(self.config.clone()));
    }

    fn toggle_pin(&mut self, ctx: &Context) {
        self.config.always_on_top = !self.config.always_on_top;
        self.config.save();
        let level = if self.config.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }

    fn open_settings(&mut self, tab: usize, early_only: bool) {
        let snap = self.view.as_ref().and_then(|v| v.snapshot.clone());
        self.settings
            .open_with(&self.config, &self.db, tab, early_only, snap);
    }

    fn quit(&mut self, ctx: &Context) {
        self.shutting_down = true;
        let _ = self.cmd_tx.send(BackendCmd::Shutdown);
        if let Some(h) = self.controller_handle.take() {
            let _ = h.join();
        }
        self.db.flush();
        self.tray.take();
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn drain_events(&mut self, ctx: &Context) {
        while self.wake_rx.try_recv().is_ok() {
            self.show_window(ctx);
        }

        while let Ok(upd) = self.ui_rx.try_recv() {
            match upd {
                UiUpdate::ViewState(vs) => {
                    self.logged_out_msg = None;
                    self.connected = vs.connected;
                    self.status_text = vs.status_text.clone();
                    self.update_tray_from_view(&vs);
                    self.view = Some(*vs);
                }
                UiUpdate::LoggedOut { message } => {
                    self.connected = false;
                    self.logged_out_msg = Some(message.clone());
                    self.status_text = message.clone();
                    if let Some(tray) = self.tray.as_mut() {
                        tray.update_status(
                            None,
                            "#D15B5B",
                            &format!("agy_meter — {message}"),
                            true,
                        );
                    }
                }
                UiUpdate::Switching {
                    account_email: _,
                    cached_view,
                } => {
                    self.logged_out_msg = None;
                    self.connected = false;
                    if let Some(vs) = cached_view {
                        self.status_text = vs.status_text.clone();
                        self.update_tray_from_view(&vs);
                        self.view = Some(*vs);
                    }
                }
                UiUpdate::StatusMessage {
                    connected,
                    acp_pid: _,
                    text,
                } => {
                    self.connected = connected;
                    self.status_text = text;
                }
                UiUpdate::UsableRecoveryBanner(text) => {
                    self.usable_banner = Some(text);
                }
                UiUpdate::Toast { .. } => {}
            }
        }

        let actions: Vec<TrayAction> = self
            .tray
            .as_ref()
            .map(|t| t.rx.try_iter().collect())
            .unwrap_or_default();
        for a in actions {
            match a {
                TrayAction::ToggleWindow => {
                    if self.window_visible {
                        self.hide_window(ctx);
                    } else {
                        self.show_window(ctx);
                    }
                }
                TrayAction::ToggleCompact => {
                    self.set_compact_mode(ctx, !self.config.compact_mode);
                    self.show_window(ctx);
                }
                TrayAction::ToggleTheme => self.toggle_theme(ctx),
                TrayAction::RefreshAcp => {
                    let _ = self.cmd_tx.send(BackendCmd::Poll {
                        force_account_check: true,
                        use_json: false,
                    });
                }
                TrayAction::SyncJson => {
                    let _ = self.cmd_tx.send(BackendCmd::Poll {
                        force_account_check: true,
                        use_json: true,
                    });
                }
                TrayAction::SwitchAccount => {
                    let _ = self.cmd_tx.send(BackendCmd::SwitchAccount);
                }
                TrayAction::OpenResets => {
                    self.show_window(ctx);
                    self.open_settings(3, true);
                }
                TrayAction::OpenSettings => {
                    self.show_window(ctx);
                    self.open_settings(0, false);
                }
                TrayAction::Quit => self.quit(ctx),
            }
        }
    }

    fn update_tray_from_view(&mut self, vs: &ViewSnapshot) {
        let Some(tray) = self.tray.as_mut() else {
            return;
        };
        let scale = vs.account.effective_scale();
        let sel_group = self.config.selected_group.as_str();
        let b5 = vs.snapshot.as_ref().and_then(|s| s.find_bucket(sel_group, "5h"));
        let bw = vs
            .snapshot
            .as_ref()
            .and_then(|s| s.find_bucket(sel_group, "weekly"));
        let raw5 = b5.map(|b| b.raw_remaining_pct);
        let dis5 = b5.is_some_and(|b| b.disabled);
        let t5 = if dis5 {
            tr("disabled").to_string()
        } else {
            raw5.map(|p| format_scaled_pct(p, scale))
                .unwrap_or_else(|| "—".to_string())
        };
        let tw = match bw {
            Some(b) if b.disabled => tr("disabled").to_string(),
            Some(b) => format_scaled_pct(b.raw_remaining_pct, scale),
            None => "—".to_string(),
        };
        let mut tooltip = format!(
            "agy_meter · {} ({})\n{}: {t5} | {}: {tw}",
            vs.account.email,
            vs.account.tier_display(),
            tr("window_5h"),
            tr("window_weekly"),
        );
        if let Some(b) = b5 {
            if !b.disabled {
                if let Some(rt) = b.reset_ts {
                    tooltip.push_str(&format!(
                        "\n5h: {}",
                        format_absolute_time(rt, vs.now_ts, true, None)
                    ));
                }
            }
        }
        tray.update_status(raw5, &vs.account.color_hex, &tooltip, dis5);
    }

    fn handle_edge_resize(&self, ctx: &Context, full_rect: Rect) {
        if self.config.compact_mode {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let left = pos.x <= full_rect.left() + EDGE_MARGIN;
        let right = pos.x >= full_rect.right() - EDGE_MARGIN;
        let top = pos.y <= full_rect.top() + EDGE_MARGIN;
        let bottom = pos.y >= full_rect.bottom() - EDGE_MARGIN;
        let corner_br = pos.x >= full_rect.right() - 16.0 && pos.y >= full_rect.bottom() - 16.0;

        let dir = if corner_br || (right && bottom) {
            Some(ResizeDirection::SouthEast)
        } else if left && top {
            Some(ResizeDirection::NorthWest)
        } else if right && top {
            Some(ResizeDirection::NorthEast)
        } else if left && bottom {
            Some(ResizeDirection::SouthWest)
        } else if left {
            Some(ResizeDirection::West)
        } else if right {
            Some(ResizeDirection::East)
        } else if top {
            Some(ResizeDirection::North)
        } else if bottom {
            Some(ResizeDirection::South)
        } else {
            None
        };

        if let Some(d) = dir {
            let cursor = match d {
                ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
                ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
                ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
                ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
            };
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
            }
        }
    }

    fn draw_compact(&mut self, ui: &mut egui::Ui, ctx: &Context, pal: &ThemePalette, fs: f32) {
        let mut clicked_expand = false;
        let mut dragged = false;

        ui.horizontal(|ui| {
            ui.set_height(COMPACT_H - 10.0);
            ui.spacing_mut().item_spacing.x = 7.0;

            let drag_area_w = (ui.available_width() - 62.0).max(120.0);
            let (area_rect, area_resp) =
                ui.allocate_exact_size(Vec2::new(drag_area_w, COMPACT_H - 10.0), Sense::click_and_drag());
            let area_resp = area_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr("compact_expand_tip"));
            if area_resp.drag_started() {
                dragged = true;
            } else if area_resp.clicked() {
                clicked_expand = true;
            }

            let p = ui.painter();
            let mut x = area_rect.left() + 4.0;
            let cy = area_rect.center().y;

            if let Some(ref vs) = self.view {
                let scale = vs.account.effective_scale();
                let acct_col = series_color_for_theme(&vs.account.color_hex, pal.is_light);
                p.circle_filled(Pos2::new(x + 4.0, cy), 4.0, acct_col);
                x += 14.0;

                let name = short_account_label(&vs.account.email);
                let name_short: String = name.chars().take(10).collect();
                let g_name = p.layout_no_wrap(name_short, egui::FontId::proportional(12.0 * fs), pal.text_primary);
                let nw = g_name.size().x;
                p.galley(Pos2::new(x, cy - g_name.size().y * 0.5), g_name, pal.text_primary);
                x += nw + 8.0;

                let sel_group = self.config.selected_group.as_str();
                let b5 = vs.snapshot.as_ref().and_then(|s| s.find_bucket(sel_group, "5h"));
                let bw = vs.snapshot.as_ref().and_then(|s| s.find_bucket(sel_group, "weekly"));

                let (t5, c5) = match b5 {
                    Some(b) if b.disabled => (format!("5h {}", tr("disabled")), pal.text_muted),
                    Some(b) => (
                        format!("5h {}", format_scaled_pct(b.raw_remaining_pct, scale)),
                        quota_color(b.raw_remaining_pct, false, pal),
                    ),
                    None => ("5h —".to_string(), pal.text_muted),
                };
                let g5 = p.layout_no_wrap(t5, egui::FontId::proportional(12.0 * fs), c5);
                let w5 = g5.size().x;
                p.galley(Pos2::new(x, cy - g5.size().y * 0.5), g5, c5);
                x += w5 + 8.0;

                let w_pref = if tr("window_weekly") == "주간" { "주" } else { "W" };
                let tw = match bw {
                    Some(b) if !b.disabled => {
                        format!("{w_pref} {}", format_scaled_pct(b.raw_remaining_pct, scale))
                    }
                    _ => "W —".to_string(),
                };
                let gw = p.layout_no_wrap(tw, egui::FontId::proportional(11.5 * fs), pal.text_secondary);
                let ww = gw.size().x;
                p.galley(Pos2::new(x, cy - gw.size().y * 0.5), gw, pal.text_secondary);
                x += ww + 8.0;

                let (eta_s, eta_c) = if vs.est_5h.status == "burning" {
                    if let Some(secs) = vs.est_5h.seconds_until_empty {
                        let col = if vs.est_5h.will_exhaust_before_reset == Some(true) {
                            pal.color_danger
                        } else {
                            pal.text_muted
                        };
                        (format_duration_compact(secs), col)
                    } else {
                        (String::new(), pal.text_muted)
                    }
                } else if let Some(b) = b5 {
                    if let Some(rt) = b.reset_ts {
                        if rt > vs.now_ts {
                            let (r_txt, _) = format_reset_label(
                                Some(rt),
                                vs.now_ts,
                                &self.config.reset_time_format,
                                true,
                                None,
                            );
                            (r_txt, pal.text_muted)
                        } else {
                            (String::new(), pal.text_muted)
                        }
                    } else {
                        (String::new(), pal.text_muted)
                    }
                } else {
                    (String::new(), pal.text_muted)
                };
                if !eta_s.is_empty() && x + 36.0 < area_rect.right() {
                    let ge = p.layout_no_wrap(eta_s, egui::FontId::proportional(11.0 * fs), eta_c);
                    p.galley(Pos2::new(x, cy - ge.size().y * 0.5), ge, eta_c);
                }
            } else {
                let lbl = self
                    .logged_out_msg
                    .as_deref()
                    .unwrap_or_else(|| tr("connecting"));
                let g = p.layout_no_wrap(lbl.to_string(), egui::FontId::proportional(12.0 * fs), pal.text_secondary);
                p.galley(Pos2::new(x, cy - g.size().y * 0.5), g, pal.text_secondary);
            }

            let theme_icon = if pal.is_light {
                IconKind::ThemeDark
            } else {
                IconKind::ThemeLight
            };
            if icon_button(ui, theme_icon, pal.text_secondary, pal, 24.0, tr("hdr_tip_theme")).clicked() {
                self.toggle_theme(ctx);
            }
            if icon_button(ui, IconKind::Refresh, pal.text_secondary, pal, 24.0, tr("hdr_tip_refresh")).clicked() {
                let _ = self.cmd_tx.send(BackendCmd::Poll {
                    force_account_check: true,
                    use_json: false,
                });
            }
        });

        if dragged {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            self.pending_save_geo = true;
        }
        if clicked_expand {
            self.set_compact_mode(ctx, false);
        }
    }

    fn draw_expanded(&mut self, ui: &mut egui::Ui, ctx: &Context, pal: &ThemePalette, fs: f32) {
        // ---- Header ----
        let mut collapse_clicked = false;
        let mut drag_started = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let title_w = (ui.available_width() - 166.0).max(120.0);
            let (title_rect, title_resp) =
                ui.allocate_exact_size(Vec2::new(title_w, 26.0), Sense::click_and_drag());
            let title_resp = title_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr("title_compact_tip"));
            if title_resp.drag_started() {
                drag_started = true;
            } else if title_resp.clicked() {
                collapse_clicked = true;
            }

            let p = ui.painter();
            let cy = title_rect.center().y;
            let mut x = title_rect.left() + 2.0;

            let (dot_col, label, badge_opt) = if let Some(ref msg) = self.logged_out_msg {
                let _ = msg;
                (pal.color_danger, tr("not_signed_in").to_string(), None)
            } else if let Some(ref vs) = self.view {
                let ac = series_color_for_theme(&vs.account.color_hex, pal.is_light);
                let is_ultra = vs.account.effective_scale() >= 4.5;
                (
                    ac,
                    short_account_label(&vs.account.email),
                    Some((vs.account.tier_display(), is_ultra)),
                )
            } else {
                (pal.text_muted, tr("connecting").to_string(), None)
            };

            p.circle_filled(Pos2::new(x + 4.0, cy), 4.0, dot_col);
            x += 13.0;

            let name_g = p.layout_no_wrap(label, egui::FontId::proportional(13.5 * fs), pal.text_primary);
            let nw = name_g.size().x;
            p.galley(Pos2::new(x, cy - name_g.size().y * 0.5), name_g, pal.text_primary);
            x += nw + 7.0;

            if let Some((badge_txt, is_ultra)) = badge_opt {
                let (bg, fg, brd) = if is_ultra {
                    (pal.ultra_badge_bg, pal.ultra_badge_text, pal.ultra_badge_border)
                } else {
                    (pal.pro_badge_bg, pal.pro_badge_text, pal.pro_badge_border)
                };
                let bg_g = p.layout_no_wrap(badge_txt, egui::FontId::proportional(10.0 * fs), fg);
                let bw = bg_g.size().x + 12.0;
                let bh = (bg_g.size().y + 3.0).max(17.0);
                let brect = Rect::from_min_size(Pos2::new(x, cy - bh * 0.5), Vec2::new(bw, bh));
                p.rect(brect, 5.0, bg, Stroke::new(1.0, brd), StrokeKind::Inside);
                p.galley(Pos2::new(brect.left() + 6.0, cy - bg_g.size().y * 0.5), bg_g, fg);
                x += bw + 7.0;
            }

            let conn_col = if self.connected {
                pal.color_ok
            } else {
                pal.color_warn
            };
            p.circle_filled(Pos2::new(x + 3.0, cy), 3.0, conn_col);

            // Header icon buttons
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, IconKind::Hide, pal.text_secondary, pal, 25.0, tr("hdr_tip_hide")).clicked() {
                    self.hide_window(ctx);
                }
                if icon_button(ui, IconKind::Settings, pal.text_secondary, pal, 25.0, tr("hdr_tip_settings")).clicked() {
                    self.open_settings(0, false);
                }
                let pin_col = if self.config.always_on_top {
                    pal.color_accent
                } else {
                    pal.text_secondary
                };
                if icon_button(ui, IconKind::Pin, pin_col, pal, 25.0, tr("hdr_tip_pin")).clicked() {
                    self.toggle_pin(ctx);
                }
                if icon_button(ui, IconKind::Switch, pal.text_secondary, pal, 25.0, tr("hdr_tip_switch")).clicked() {
                    let _ = self.cmd_tx.send(BackendCmd::SwitchAccount);
                }
                if icon_button(ui, IconKind::Refresh, pal.text_secondary, pal, 25.0, tr("hdr_tip_refresh")).clicked() {
                    let shift = ctx.input(|i| i.modifiers.shift);
                    let use_json = shift || self.config.high_precision_on_manual_refresh;
                    let _ = self.cmd_tx.send(BackendCmd::Poll {
                        force_account_check: true,
                        use_json,
                    });
                }
                let theme_icon = if pal.is_light {
                    IconKind::ThemeDark
                } else {
                    IconKind::ThemeLight
                };
                if icon_button(ui, theme_icon, pal.text_secondary, pal, 25.0, tr("hdr_tip_theme")).clicked() {
                    self.toggle_theme(ctx);
                }
            });
        });

        if drag_started {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            self.pending_save_geo = true;
        }
        if collapse_clicked {
            self.set_compact_mode(ctx, true);
            return;
        }

        ui.add_space(4.0);

        // ---- Segmented group switcher ----
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (g_key, lbl_key) in [(GROUP_GEMINI, "group_gemini"), (GROUP_CLAUDE, "group_claude")]
            {
                let active = self.config.selected_group == g_key;
                let mut rt = RichText::new(tr(lbl_key)).size(11.5 * fs).color(if active {
                    pal.text_primary
                } else {
                    pal.text_muted
                });
                if active {
                    rt = rt.strong();
                }
                let btn = egui::Button::new(rt)
                    .fill(if active {
                        pal.bg_card_alt
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(if active {
                        Stroke::new(1.0, pal.border_strong)
                    } else {
                        Stroke::NONE
                    })
                    .corner_radius(6.0);
                let mut resp = ui.add(btn).on_hover_cursor(CursorIcon::PointingHand);
                if !active {
                    if let Some(ref vs) = self.view {
                        let scale = vs.account.effective_scale();
                        let ob5 = vs.snapshot.as_ref().and_then(|s| s.find_bucket(g_key, "5h"));
                        let obw = vs.snapshot.as_ref().and_then(|s| s.find_bucket(g_key, "weekly"));
                        if let Some(bw) = obw {
                            let tip = if bw.disabled {
                                tr("disabled").to_string()
                            } else {
                                let o5 = match ob5 {
                                    Some(b) if b.disabled => tr("disabled").to_string(),
                                    Some(b) => format_scaled_pct(b.raw_remaining_pct, scale),
                                    None => "—".to_string(),
                                };
                                format!(
                                    "{} {o5} · {} {}",
                                    tr("window_5h"),
                                    tr("window_weekly"),
                                    format_scaled_pct(bw.raw_remaining_pct, scale)
                                )
                            };
                            resp = resp.on_hover_text(tip);
                        }
                    }
                }
                if resp.clicked() && !active {
                    self.config.selected_group = g_key.to_string();
                    self.config.save();
                    let _ = self.cmd_tx.send(BackendCmd::ReloadConfig(self.config.clone()));
                }
            }
        });

        // ---- Login required banner ----
        if let Some(msg) = self.logged_out_msg.clone() {
            ui.add_space(4.0);
            egui::Frame::NONE
                .fill(pal.login_bg)
                .stroke(Stroke::new(1.0, pal.login_border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg).color(pal.color_danger).size(11.5 * fs));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn = egui::Button::new(
                                RichText::new(tr("btn_login"))
                                    .color(pal.text_primary)
                                    .size(11.0 * fs),
                            )
                            .fill(pal.login_btn_bg)
                            .stroke(Stroke::new(1.0, pal.login_border));
                            if ui.add(btn).clicked() {
                                let _ = self.cmd_tx.send(BackendCmd::SwitchAccount);
                            }
                        });
                    });
                });
        }

        // ---- Usable recovery banner ----
        if let Some(banner_txt) = self.usable_banner.clone() {
            ui.add_space(4.0);
            egui::Frame::NONE
                .fill(pal.color_ok_bg)
                .stroke(Stroke::new(1.0, pal.color_ok_border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(banner_txt)
                                .color(pal.color_ok)
                                .size(11.0 * fs),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, IconKind::Close, pal.color_ok, pal, 18.0, "").clicked() {
                                self.usable_banner = None;
                            }
                        });
                    });
                });
        }

        ui.add_space(6.0);

        // ---- Quota Cards ----
        let now_ts = self.view.as_ref().map(|v| v.now_ts).unwrap_or_else(crate::storage::models::now_unix_secs);
        let scale = self
            .view
            .as_ref()
            .map(|v| v.account.effective_scale())
            .unwrap_or(1.0);
        let sel_group = self.config.selected_group.clone();
        let b5 = self
            .view
            .as_ref()
            .and_then(|v| v.snapshot.as_ref())
            .and_then(|s| s.find_bucket(&sel_group, "5h"));
        let bw = self
            .view
            .as_ref()
            .and_then(|v| v.snapshot.as_ref())
            .and_then(|s| s.find_bucket(&sel_group, "weekly"));
        let est_5h = self.view.as_ref().map(|v| &v.est_5h);
        let est_wk = self.view.as_ref().map(|v| &v.est_weekly);

        if show_quota_cards(
            ui,
            b5,
            bw,
            scale,
            est_5h,
            est_wk,
            now_ts,
            &self.config.reset_time_format,
            pal,
            fs,
        ) {
            self.config.reset_time_format = if self.config.reset_time_format == "absolute" {
                "relative".to_string()
            } else {
                "absolute".to_string()
            };
            self.config.save();
        }

        // ---- Early reset banner ----
        if let Some(ref vs) = self.view {
            if vs.early_reset_total > 0 {
                if let Some(ref ev) = vs.latest_early_reset {
                    ui.add_space(5.0);
                    let win_lbl = if ev.bucket_window == "weekly" {
                        tr("window_weekly")
                    } else {
                        tr("window_5h")
                    };
                    let g_short = if ev.model_group.starts_with("Gemini") {
                        tr("group_gemini")
                    } else {
                        tr("group_claude")
                    };
                    let cnt_s = vs.early_reset_total.to_string();
                    let p_s = format_scaled_pct(ev.prev_raw_pct, ev.scale_factor);
                    let c_s = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor);
                    let delta_s = format_duration_loc(ev.early_by_sec, None);
                    let txt = format!(
                        "◆  {}",
                        tr_fmt(
                            "early_banner",
                            &[
                                ("count", &cnt_s),
                                ("group", g_short),
                                ("win", win_lbl),
                                ("prev", &p_s),
                                ("curr", &c_s),
                                ("delta", &delta_s),
                            ],
                        )
                    );
                    let btn = egui::Button::new(
                        RichText::new(txt).color(pal.color_gold).size(10.5 * fs),
                    )
                    .fill(pal.color_gold_bg)
                    .stroke(Stroke::new(1.0, pal.color_gold_border))
                    .corner_radius(6.0)
                    .min_size(Vec2::new(ui.available_width(), 22.0));
                    if ui.add(btn).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.open_settings(3, true);
                    }
                }
            }
        }

        ui.add_space(6.0);

        // ---- Chart area (stretches to fill remaining height minus footer) ----
        let footer_h = 22.0;
        let chart_avail_h = (ui.available_height() - footer_h).max(120.0);
        ui.allocate_ui(Vec2::new(ui.available_width(), chart_avail_h), |ui| {
            let (series, bands, resets, t_min, t_max) = if let Some(ref vs) = self.view {
                (
                    vs.series.as_slice(),
                    vs.five_hour_bands.as_slice(),
                    vs.reset_events.as_slice(),
                    vs.t_min,
                    vs.t_max,
                )
            } else {
                (&[][..], &[][..], &[][..], now_ts - 3600.0, now_ts)
            };
            let chart_act = show_burn_chart(
                ui,
                series,
                bands,
                resets,
                &self.config.chart_mode,
                &self.config.chart_range,
                scale,
                t_min,
                t_max,
                &mut self.hidden_accounts,
                pal,
                fs,
            );
            if let Some(m) = chart_act.new_mode {
                self.config.chart_mode = m;
                self.config.save();
                let _ = self.cmd_tx.send(BackendCmd::ReloadConfig(self.config.clone()));
            }
            if let Some(r) = chart_act.new_range {
                self.config.chart_range = r;
                self.config.save();
                let _ = self.cmd_tx.send(BackendCmd::ReloadConfig(self.config.clone()));
            }
        });

        // ---- Minimal footer ----
        ui.horizontal(|ui| {
            let upd_txt = if let Some(snap) = self.view.as_ref().and_then(|v| v.snapshot.as_ref()) {
                let dt = local_datetime(snap.ts).format("%H:%M").to_string();
                let src = if snap.source == "json" { "JSON" } else { "ACP" };
                format!("{dt} · {src}")
            } else {
                "—".to_string()
            };
            ui.label(
                RichText::new(upd_txt)
                    .size(10.5 * fs)
                    .color(pal.text_muted),
            )
            .on_hover_text(&self.status_text);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0); // space for diagonal resize grip ticks
                let enabled_any = self.config.warmup_enabled_groups.values().any(|v| *v);
                let auto_lbl = if enabled_any {
                    let hrs = if self.config.warmup_active_hours_enabled {
                        format!(
                            "{:02}-{:02}",
                            self.config.warmup_start_hour, self.config.warmup_end_hour
                        )
                    } else {
                        tr("auto_24h").to_string()
                    };
                    tr_fmt("auto_on", &[("hrs", &hrs)])
                } else {
                    tr("auto_off").to_string()
                };

                let mut models = BTreeMap::new();
                for g in [GROUP_GEMINI, GROUP_CLAUDE] {
                    models.insert(g.to_string(), self.config.get_warmup_model(g));
                }
                let tip = format!(
                    "{}\n({})",
                    describe_warmup_preview(
                        &self.config.warmup_enabled_groups,
                        &models,
                        self.config.warmup_on_idle_100,
                        self.config.warmup_active_hours_enabled,
                        self.config.warmup_start_hour,
                        self.config.warmup_end_hour,
                        self.view.as_ref().and_then(|v| v.snapshot.as_ref()),
                        now_ts,
                    ),
                    tr("auto_tip_suffix"),
                );
                let btn = egui::Button::new(
                    RichText::new(auto_lbl).size(10.5 * fs).color(pal.text_muted),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE);
                if ui
                    .add(btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.open_settings(2, false);
                }
            });
        });
    }
}

impl eframe::App for MeterApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.shutting_down {
            return;
        }
        self.drain_events(ctx);

        // Save updated geometry when resized or moved
        if let Some(info) = ctx.input(|i| {
            let vp = i.viewport();
            vp.outer_rect.zip(vp.inner_rect)
        }) {
            let (outer, inner) = info;
            if !self.config.compact_mode && inner.width() >= 360.0 && inner.height() >= 320.0 {
                self.expanded_size = inner.size();
            }
            let geo = WindowGeometry {
                x: outer.left().round() as i32,
                y: outer.top().round() as i32,
                w: self.expanded_size.x.round() as i32,
                h: self.expanded_size.y.round() as i32,
            };
            if self.pending_save_geo && !ctx.input(|i| i.pointer.primary_down()) {
                self.pending_save_geo = false;
                if self.last_geo.as_ref() != Some(&geo) {
                    self.last_geo = Some(geo.clone());
                    self.config.window_geometry = Some(geo);
                    self.config.save();
                }
            }
        }

        let pal = get_palette(&self.config.theme);
        let fs = self.config.font_scale as f32;
        let bg = apply_opacity(pal.bg_dark, self.config.opacity);
        let border = with_alpha(pal.border_window, if pal.is_light { 145 } else { 125 });

        let full_rect = ctx.screen_rect();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(bg)
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(12.0)
                    .inner_margin(if self.config.compact_mode {
                        egui::Margin::symmetric(10, 5)
                    } else {
                        egui::Margin {
                            left: 13,
                            right: 13,
                            top: 10,
                            bottom: 8,
                        }
                    }),
            )
            .show(ctx, |ui| {
                if self.config.compact_mode {
                    self.draw_compact(ui, ctx, &pal, fs);
                } else {
                    self.draw_expanded(ui, ctx, &pal, fs);
                }
            });

        // Subtle diagonal resize grip ticks at bottom-right in expanded mode
        if !self.config.compact_mode {
            let fg = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("resize_grip"),
            ));
            let w = full_rect.right();
            let h = full_rect.bottom();
            let grip_stroke = Stroke::new(1.2, with_alpha(pal.text_muted, 130));
            fg.line_segment([Pos2::new(w - 11.0, h - 5.0), Pos2::new(w - 5.0, h - 11.0)], grip_stroke);
            fg.line_segment([Pos2::new(w - 7.0, h - 5.0), Pos2::new(w - 5.0, h - 7.0)], grip_stroke);
            self.handle_edge_resize(ctx, full_rect);
        }

        // Secondary Settings viewport (native window with always_on_top sync)
        let settings_action = show_settings_viewport(
            ctx,
            &mut self.settings,
            &self.db,
            &self.config,
            self.config.always_on_top,
        );
        match settings_action {
            SettingsAction::None => {}
            SettingsAction::Saved {
                new_config,
                scales_changed: _,
            } => {
                self.config = new_config;
                set_language(&self.config.language);
                let new_pal = get_palette(&self.config.theme);
                apply_egui_visuals(ctx, &new_pal);
                let level = if self.config.always_on_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                };
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
                if let Some(tray) = self.tray.as_ref() {
                    tray.retranslate();
                }
                let _ = self.cmd_tx.send(BackendCmd::ReloadConfig(self.config.clone()));
            }
            SettingsAction::SwitchAccount => {
                let _ = self.cmd_tx.send(BackendCmd::SwitchAccount);
            }
            SettingsAction::TestWarmup(group) => {
                let _ = self.cmd_tx.send(BackendCmd::ManualWarmup(group));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.shutting_down {
            self.shutting_down = true;
            let _ = self.cmd_tx.send(BackendCmd::Shutdown);
            if let Some(h) = self.controller_handle.take() {
                let _ = h.join();
            }
            self.db.flush();
            self.tray.take();
        }
    }
}
