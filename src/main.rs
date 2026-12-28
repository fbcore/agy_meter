#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use crossbeam_channel::unbounded;
use egui::{ViewportBuilder, WindowLevel};

use agy_meter::autostart;
use agy_meter::config::AppConfig;
use agy_meter::controller::spawn_controller;
use agy_meter::i18n::set_language;
use agy_meter::single_instance;
use agy_meter::storage::db::UsageDatabase;
use agy_meter::ui::app::{MeterApp, COMPACT_H, COMPACT_W, EXPANDED_DEFAULT_H, EXPANDED_DEFAULT_W};
use agy_meter::ui::tray::MeterTray;

fn main() -> eframe::Result<()> {
    // Support lightweight CLI utility flags for diagnostics / autostart setup without launching GUI.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--register-autostart") {
        let res = autostart::set_windows_autostart(true);
        println!("{res}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--remove-autostart") {
        let res = autostart::set_windows_autostart(false);
        println!("{res}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--version") {
        println!("agy_meter {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let (wake_tx, wake_rx) = unbounded::<()>();
    let instance_guard = match single_instance::try_acquire(move || {
        let _ = wake_tx.send(());
    }) {
        Some(g) => g,
        None => {
            // Existing instance signaled to show & focus.
            return Ok(());
        }
    };

    let config = AppConfig::load();
    set_language(&config.language);
    let db = Arc::new(UsageDatabase::open_default().expect("Failed to open usage.db"));

    let (w, h) = if config.compact_mode {
        (COMPACT_W, COMPACT_H)
    } else if let Some(ref g) = config.window_geometry {
        ((g.w.max(360)) as f32, (g.h.max(320)) as f32)
    } else {
        (EXPANDED_DEFAULT_W, EXPANDED_DEFAULT_H)
    };

    let mut viewport = ViewportBuilder::default()
        .with_title("agy_meter")
        .with_decorations(false)
        .with_transparent(true)
        .with_taskbar(false)
        .with_inner_size([w, h])
        .with_min_inner_size([340.0, 260.0])
        .with_window_level(if config.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });

    if let Some(ref g) = config.window_geometry {
        viewport = viewport.with_position([g.x as f32, g.y as f32]);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "agy_meter",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                ctx.request_repaint();
            });

            let tray = MeterTray::new(Arc::clone(&repaint)).ok();
            let (cmd_tx, cmd_rx) = unbounded();
            let (ui_tx, ui_rx) = unbounded();

            let controller_handle = spawn_controller(
                config.clone(),
                Arc::clone(&db),
                cmd_rx,
                ui_tx,
                repaint,
            );

            Ok(Box::new(MeterApp::new(
                cc,
                config,
                db,
                cmd_tx,
                ui_rx,
                wake_rx,
                tray,
                controller_handle,
                instance_guard,
            )))
        }),
    )
}
