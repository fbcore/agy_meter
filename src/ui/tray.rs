//! System tray icon with dynamic anti-aliased quota-ring RGBA rendering and localized menu.

use crossbeam_channel::{unbounded, Receiver};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use std::f32::consts::PI;
use std::sync::Arc;
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::i18n::tr;
use crate::ui::theme::{parse_hex_color, quota_color, DARK_PALETTE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleWindow,
    ToggleCompact,
    ToggleTheme,
    RefreshAcp,
    SyncJson,
    SwitchAccount,
    OpenResets,
    OpenSettings,
    Quit,
}

/// Generate a 64x64 RGBA quota ring icon matching the Python tray icon design.
pub fn build_tray_rgba(raw_pct: Option<f64>, account_color_hex: &str, disabled: bool) -> (Vec<u8>, u32, u32) {
    const SIZE: u32 = 64;
    let mut data = vec![0u8; (SIZE * SIZE * 4) as usize];
    let center = (SIZE as f32) * 0.5;
    let bg_r = 28.0_f32;
    let ring_r = 23.0_f32;
    let ring_half_w = 3.6_f32;
    let dot_r = 9.0_f32;

    let bg_col = [0x18_u8, 0x1B_u8, 0x20_u8];
    let track_col = [0x2E_u8, 0x34_u8, 0x40_u8];
    let dot_c = parse_hex_color(account_color_hex);
    let dot_col = [dot_c.r(), dot_c.g(), dot_c.b()];
    let arc_c = raw_pct
        .filter(|_| !disabled)
        .map(|p| quota_color(p, false, &DARK_PALETTE));
    let ratio = raw_pct
        .filter(|_| !disabled)
        .map(|p| (p / 100.0).clamp(0.0, 1.0) as f32)
        .unwrap_or(0.0);

    let blend = |dst: &mut [u8], rgb: [u8; 3], alpha: f32| {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let da = dst[3] as f32 / 255.0;
        let out_a = a + da * (1.0 - a);
        if out_a <= 0.001 {
            return;
        }
        for i in 0..3 {
            let src = rgb[i] as f32 / 255.0;
            let dc = dst[i] as f32 / 255.0;
            let out_c = (src * a + dc * da * (1.0 - a)) / out_a;
            dst[i] = (out_c * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = ((y * SIZE + x) * 4) as usize;
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            let dist = (dx * dx + dy * dy).sqrt();

            // Dark circular background
            let bg_a = (bg_r + 0.5 - dist).clamp(0.0, 1.0);
            blend(&mut data[idx..idx + 4], bg_col, bg_a);

            // Track ring
            let ring_d = (dist - ring_r).abs();
            let track_a = (ring_half_w + 0.5 - ring_d).clamp(0.0, 1.0);
            blend(&mut data[idx..idx + 4], track_col, track_a);

            // Active quota arc clockwise starting from 12 o'clock
            if let Some(ac) = arc_c {
                if ratio > 0.0 && track_a > 0.0 {
                    // Angle clockwise from top (0 = 12 o'clock, 1 = full circle)
                    let mut angle = dx.atan2(-dy);
                    if angle < 0.0 {
                        angle += 2.0 * PI;
                    }
                    let frac = angle / (2.0 * PI);
                    if frac <= ratio {
                        blend(&mut data[idx..idx + 4], [ac.r(), ac.g(), ac.b()], track_a);
                    }
                }
            }

            // Inner account dot
            let dot_a = (dot_r + 0.5 - dist).clamp(0.0, 1.0);
            blend(&mut data[idx..idx + 4], dot_col, dot_a);
        }
    }

    (data, SIZE, SIZE)
}

pub struct MeterTray {
    tray: TrayIcon,
    item_toggle: MenuItem,
    item_compact: MenuItem,
    item_theme: MenuItem,
    item_refresh: MenuItem,
    item_prec: MenuItem,
    item_switch: MenuItem,
    item_resets: MenuItem,
    item_settings: MenuItem,
    item_quit: MenuItem,
    pub rx: Receiver<TrayAction>,
    last_state: Option<(Option<i64>, String, bool, String)>,
}

impl MeterTray {
    pub fn new(repaint: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let menu = Menu::new();
        let item_toggle = MenuItem::new(tr("tray_toggle"), true, None);
        let item_compact = MenuItem::new(tr("tray_compact"), true, None);
        let item_theme = MenuItem::new(tr("tray_theme"), true, None);
        let item_refresh = MenuItem::new(tr("tray_refresh"), true, None);
        let item_prec = MenuItem::new(tr("tray_precision"), true, None);
        let item_switch = MenuItem::new(tr("tray_switch"), true, None);
        let item_resets = MenuItem::new(tr("tray_resets"), true, None);
        let item_settings = MenuItem::new(tr("tray_settings"), true, None);
        let item_quit = MenuItem::new(tr("tray_quit"), true, None);

        let _ = menu.append(&item_toggle);
        let _ = menu.append(&item_compact);
        let _ = menu.append(&item_theme);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_refresh);
        let _ = menu.append(&item_prec);
        let _ = menu.append(&item_switch);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_resets);
        let _ = menu.append(&item_settings);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_quit);

        let (rgba, w, h) = build_tray_rgba(None, "#5B8DEF", false);
        let icon = Icon::from_rgba(rgba, w, h).map_err(|e| format!("Tray icon error: {e}"))?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(tr("tray_starting"))
            .with_icon(icon)
            .build()
            .map_err(|e| format!("Failed to build tray icon: {e}"))?;

        let (tx, rx) = unbounded::<TrayAction>();

        let id_toggle = item_toggle.id().clone();
        let id_compact = item_compact.id().clone();
        let id_theme = item_theme.id().clone();
        let id_refresh = item_refresh.id().clone();
        let id_prec = item_prec.id().clone();
        let id_switch = item_switch.id().clone();
        let id_resets = item_resets.id().clone();
        let id_settings = item_settings.id().clone();
        let id_quit = item_quit.id().clone();

        let tx_menu = tx.clone();
        let rep_menu = Arc::clone(&repaint);
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            let action = if ev.id == id_toggle {
                Some(TrayAction::ToggleWindow)
            } else if ev.id == id_compact {
                Some(TrayAction::ToggleCompact)
            } else if ev.id == id_theme {
                Some(TrayAction::ToggleTheme)
            } else if ev.id == id_refresh {
                Some(TrayAction::RefreshAcp)
            } else if ev.id == id_prec {
                Some(TrayAction::SyncJson)
            } else if ev.id == id_switch {
                Some(TrayAction::SwitchAccount)
            } else if ev.id == id_resets {
                Some(TrayAction::OpenResets)
            } else if ev.id == id_settings {
                Some(TrayAction::OpenSettings)
            } else if ev.id == id_quit {
                Some(TrayAction::Quit)
            } else {
                None
            };
            if let Some(a) = action {
                let _ = tx_menu.send(a);
                rep_menu();
            }
        }));

        let tx_click = tx;
        let rep_click = repaint;
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                let _ = tx_click.send(TrayAction::ToggleWindow);
                rep_click();
            }
        }));

        Ok(Self {
            tray,
            item_toggle,
            item_compact,
            item_theme,
            item_refresh,
            item_prec,
            item_switch,
            item_resets,
            item_settings,
            item_quit,
            rx,
            last_state: None,
        })
    }

    pub fn retranslate(&self) {
        self.item_toggle.set_text(tr("tray_toggle"));
        self.item_compact.set_text(tr("tray_compact"));
        self.item_theme.set_text(tr("tray_theme"));
        self.item_refresh.set_text(tr("tray_refresh"));
        self.item_prec.set_text(tr("tray_precision"));
        self.item_switch.set_text(tr("tray_switch"));
        self.item_resets.set_text(tr("tray_resets"));
        self.item_settings.set_text(tr("tray_settings"));
        self.item_quit.set_text(tr("tray_quit"));
    }

    pub fn update_status(
        &mut self,
        raw_pct: Option<f64>,
        account_color: &str,
        tooltip: &str,
        disabled: bool,
    ) {
        let rounded = raw_pct.map(|p| p.round() as i64);
        let key = (rounded, account_color.to_string(), disabled, tooltip.to_string());
        if self.last_state.as_ref() == Some(&key) {
            return;
        }
        self.last_state = Some(key);
        let (rgba, w, h) = build_tray_rgba(raw_pct, account_color, disabled);
        if let Ok(icon) = Icon::from_rgba(rgba, w, h) {
            let _ = self.tray.set_icon(Some(icon));
        }
        let _ = self.tray.set_tooltip(Some(tooltip));
    }
}
