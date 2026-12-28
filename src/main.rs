#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crossbeam_channel::unbounded;
use egui::{ViewportBuilder, ViewportCommand, WindowLevel};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use agy_meter::autostart;
use agy_meter::config::AppConfig;
use agy_meter::controller::{spawn_controller, BackendCmd};
use agy_meter::i18n::set_language;
use agy_meter::single_instance;
use agy_meter::storage::db::UsageDatabase;
use agy_meter::ui::app::{MeterApp, COMPACT_H, COMPACT_W, EXPANDED_DEFAULT_H, EXPANDED_DEFAULT_W};
use agy_meter::ui::tray::{
    clamp_window_pos_to_virtual_screen, close_win32_window, hide_win32_window,
    is_win32_window_visible, show_win32_window, MeterTray, TrayAction, TrayHandle,
};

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

    let main_hwnd = Arc::new(AtomicIsize::new(0));
    let repaint_slot: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> =
        Arc::new(Mutex::new(None));

    let (wake_tx, wake_rx) = unbounded::<()>();
    let wake_hwnd = Arc::clone(&main_hwnd);
    let wake_repaint = Arc::clone(&repaint_slot);
    let instance_guard = match single_instance::try_acquire(move || {
        let _ = wake_tx.send(());
        let hwnd = wake_hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            show_win32_window(hwnd);
        }
        if let Ok(guard) = wake_repaint.lock() {
            if let Some(ref rep) = *guard {
                rep();
            }
        }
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
        .with_visible(true)
        .with_taskbar(false)
        .with_inner_size([w, h])
        .with_min_inner_size([340.0, 260.0])
        .with_window_level(if config.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });

    if let Some(ref g) = config.window_geometry {
        let (cx, cy) = clamp_window_pos_to_virtual_screen(g.x, g.y, w as i32, h as i32);
        viewport = viewport.with_position([cx as f32, cy as f32]);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "agy_meter",
        options,
        Box::new(move |cc| {
            if let Ok(wh) = cc.window_handle() {
                if let RawWindowHandle::Win32(h) = wh.as_raw() {
                    main_hwnd.store(h.hwnd.get(), Ordering::Release);
                }
            }

            let ctx = cc.egui_ctx.clone();
            let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                ctx.request_repaint();
            });
            if let Ok(mut guard) = repaint_slot.lock() {
                *guard = Some(Arc::clone(&repaint));
            }

            let (cmd_tx, cmd_rx) = unbounded::<BackendCmd>();
            let (ui_tx, ui_rx) = unbounded();
            let (tray_tx, tray_rx) = unbounded::<TrayAction>();

            let tray_handle_slot: Arc<Mutex<Option<TrayHandle>>> = Arc::new(Mutex::new(None));
            let tray_hwnd = Arc::clone(&main_hwnd);
            let tray_cmd_tx = cmd_tx.clone();
            let tray_action_tx = tray_tx.clone();
            let tray_ctx = cc.egui_ctx.clone();
            let tray_slot_cb = Arc::clone(&tray_handle_slot);
            let tray_db_wd = Arc::clone(&db);

            let tray = MeterTray::spawn(Arc::new(move |action| {
                let hwnd = tray_hwnd.load(Ordering::Acquire);
                match action {
                    TrayAction::RefreshAcp => {
                        let _ = tray_cmd_tx.send(BackendCmd::Poll {
                            force_account_check: true,
                            use_json: false,
                        });
                    }
                    TrayAction::SyncJson => {
                        let _ = tray_cmd_tx.send(BackendCmd::Poll {
                            force_account_check: true,
                            use_json: true,
                        });
                    }
                    TrayAction::SwitchAccount => {
                        let _ = tray_cmd_tx.send(BackendCmd::SwitchAccount);
                    }
                    TrayAction::ToggleWindow => {
                        if hwnd != 0 && is_win32_window_visible(hwnd) {
                            hide_win32_window(hwnd);
                        } else {
                            if hwnd != 0 {
                                show_win32_window(hwnd);
                            }
                            let _ = tray_action_tx.send(TrayAction::ToggleWindow);
                            tray_ctx.request_repaint();
                        }
                    }
                    TrayAction::ToggleCompact
                    | TrayAction::OpenResets
                    | TrayAction::OpenSettings => {
                        let _ = tray_action_tx.send(action);
                        if hwnd != 0 {
                            show_win32_window(hwnd);
                        }
                        tray_ctx.request_repaint();
                    }
                    TrayAction::ToggleTheme => {
                        let _ = tray_action_tx.send(action);
                        tray_ctx.request_repaint();
                    }
                    TrayAction::Quit => {
                        let _ = tray_cmd_tx.send(BackendCmd::Shutdown);
                        let _ = tray_action_tx.send(TrayAction::Quit);
                        if let Ok(guard) = tray_slot_cb.lock() {
                            if let Some(ref th) = *guard {
                                th.shutdown();
                            }
                        }
                        if hwnd != 0 {
                            close_win32_window(hwnd);
                        }
                        tray_ctx.send_viewport_cmd(ViewportCommand::Close);
                        tray_ctx.request_repaint();
                        let db_wd = Arc::clone(&tray_db_wd);
                        let _ = thread::Builder::new()
                            .name("agy_meter-quit-watchdog".to_string())
                            .spawn(move || {
                                thread::sleep(Duration::from_millis(2500));
                                db_wd.flush();
                                std::process::exit(0);
                            });
                    }
                }
            }))
            .ok();

            if let Ok(mut guard) = tray_handle_slot.lock() {
                *guard = tray.clone();
            }

            let controller_handle = spawn_controller(
                config.clone(),
                Arc::clone(&db),
                cmd_rx,
                ui_tx,
                tray.clone(),
                repaint,
            );

            Ok(Box::new(MeterApp::new(
                cc,
                config,
                db,
                cmd_tx,
                ui_rx,
                wake_rx,
                tray_rx,
                tray,
                main_hwnd,
                controller_handle,
                instance_guard,
            )))
        }),
    )
}
