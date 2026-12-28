//! Native Win32 system tray icon running on its own dedicated message-pump thread,
//! with dynamic anti-aliased quota-ring RGBA rendering and localized popup menu.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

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

/// Generate a 64x64 RGBA quota ring icon matching the widget design.
pub fn build_tray_rgba(
    raw_pct: Option<f64>,
    account_color_hex: &str,
    disabled: bool,
) -> (Vec<u8>, u32, u32) {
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

#[derive(Debug, Clone)]
struct TrayVisualUpdate {
    raw_pct: Option<f64>,
    account_color: String,
    tooltip: String,
    disabled: bool,
}

#[derive(Clone)]
pub struct TrayHandle {
    hwnd: Arc<AtomicIsize>,
    pending: Arc<Mutex<Option<TrayVisualUpdate>>>,
    closed: Arc<AtomicBool>,
}

impl TrayHandle {
    pub fn update_status(
        &self,
        raw_pct: Option<f64>,
        account_color: &str,
        tooltip: &str,
        disabled: bool,
    ) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut guard) = self.pending.lock() {
            *guard = Some(TrayVisualUpdate {
                raw_pct,
                account_color: account_color.to_string(),
                tooltip: tooltip.to_string(),
                disabled,
            });
        }
        #[cfg(windows)]
        {
            let raw = self.hwnd.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
                    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
                    let _ = PostMessageW(
                        HWND(raw as *mut _),
                        win32::WM_APP_UPDATE_TRAY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    pub fn retranslate(&self) {
        // Popup menu is built dynamically using current tr(...) strings on every right-click.
    }

    pub fn shutdown(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(windows)]
        {
            let raw = self.hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                unsafe {
                    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
                    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
                    let _ = PostMessageW(
                        HWND(raw as *mut _),
                        win32::WM_APP_QUIT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }
}

pub struct MeterTray;

impl MeterTray {
    pub fn spawn(on_action: Arc<dyn Fn(TrayAction) + Send + Sync>) -> Result<TrayHandle, String> {
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let pending = Arc::new(Mutex::new(None));
        let closed = Arc::new(AtomicBool::new(false));

        #[cfg(windows)]
        {
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
            let hwnd_t = Arc::clone(&hwnd_slot);
            let pending_t = Arc::clone(&pending);
            let closed_t = Arc::clone(&closed);
            thread::Builder::new()
                .name("agy_meter-tray".to_string())
                .spawn(move || {
                    win32::run_tray_thread(hwnd_t, pending_t, closed_t, on_action, ready_tx);
                })
                .map_err(|e| format!("Failed to spawn tray thread: {e}"))?;

            ready_rx
                .recv()
                .map_err(|_| "Tray thread exited before ready".to_string())??;
        }

        #[cfg(not(windows))]
        let _ = on_action;

        Ok(TrayHandle {
            hwnd: hwnd_slot,
            pending,
            closed,
        })
    }
}

pub fn show_win32_window(hwnd_raw: isize) {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{
                IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
            };
            let hwnd = HWND(hwnd_raw as *mut _);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd_raw;
}

pub fn hide_win32_window(hwnd_raw: isize) {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            let _ = ShowWindow(HWND(hwnd_raw as *mut _), SW_HIDE);
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd_raw;
}

pub fn is_win32_window_visible(hwnd_raw: isize) -> bool {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return false;
        }
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
            IsWindowVisible(HWND(hwnd_raw as *mut _)).as_bool()
        }
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd_raw;
        true
    }
}

pub fn close_win32_window(hwnd_raw: isize) {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd_raw;
}

pub fn clamp_window_pos_to_virtual_screen(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            return (x, y);
        }
        let max_x = (vx + vw - w.max(120)).max(vx);
        let max_y = (vy + vh - h.max(60)).max(vy);
        (x.clamp(vx, max_x), y.clamp(vy, max_y))
    }
    #[cfg(not(windows))]
    {
        let _ = (w, h);
        (x, y)
    }
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HBITMAP, HDC,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
        GetWindowLongPtrW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
        SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenuEx, TranslateMessage, CREATESTRUCTW,
        GWLP_USERDATA, HICON, HMENU, ICONINFO, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN,
        TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU,
        WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };

    pub const WM_APP_TRAY_ICON: u32 = WM_APP + 1;
    pub const WM_APP_UPDATE_TRAY: u32 = WM_APP + 2;
    pub const WM_APP_QUIT: u32 = WM_APP + 3;

    const TRAY_ICON_ID: u32 = 1;

    const CMD_TOGGLE: usize = 1001;
    const CMD_COMPACT: usize = 1002;
    const CMD_THEME: usize = 1003;
    const CMD_REFRESH: usize = 1004;
    const CMD_PRECISION: usize = 1005;
    const CMD_SWITCH: usize = 1006;
    const CMD_RESETS: usize = 1007;
    const CMD_SETTINGS: usize = 1008;
    const CMD_QUIT: usize = 1009;

    struct TrayThreadState {
        pending: Arc<Mutex<Option<TrayVisualUpdate>>>,
        closed: Arc<AtomicBool>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
        taskbar_created_msg: u32,
        current_icon: Option<HICON>,
        current_tooltip: String,
        last_key: Option<(Option<i64>, String, bool, String)>,
        icon_added: bool,
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_tip(buf: &mut [u16; 128], tip: &str) {
        buf.fill(0);
        for (i, ch) in tip.encode_utf16().take(127).enumerate() {
            buf[i] = ch;
        }
    }

    unsafe fn rgba_to_hicon(rgba: &[u8], w: u32, h: u32) -> Option<HICON> {
        if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..zeroed()
            },
            ..zeroed()
        };

        let mut bits: *mut c_void = ptr::null_mut();
        let hbm_color: HBITMAP =
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if hbm_color.is_invalid() || bits.is_null() {
            if !hbm_color.is_invalid() {
                let _ = DeleteObject(hbm_color);
            }
            return None;
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        for i in (0..dst.len()).step_by(4) {
            // Convert RGBA -> BGRA
            dst[i] = rgba[i + 2];
            dst[i + 1] = rgba[i + 1];
            dst[i + 2] = rgba[i];
            dst[i + 3] = rgba[i + 3];
        }

        let mask_stride = ((w + 15) / 16 * 2) as usize;
        let mask_bits = vec![0u8; mask_stride * h as usize];
        let hbm_mask: HBITMAP = CreateBitmap(
            w as i32,
            h as i32,
            1,
            1,
            Some(mask_bits.as_ptr() as *const c_void),
        );
        if hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_color);
            return None;
        }

        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&icon_info).ok();
        let _ = DeleteObject(hbm_mask);
        let _ = DeleteObject(hbm_color);
        hicon
    }

    unsafe fn add_or_modify_icon(
        hwnd: HWND,
        msg: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE,
        hicon: Option<HICON>,
        tooltip: &str,
    ) -> bool {
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY_ICON;
        if let Some(icon) = hicon {
            nid.uFlags |= NIF_ICON;
            nid.hIcon = icon;
        }
        write_tip(&mut nid.szTip, tooltip);
        Shell_NotifyIconW(msg, &nid).as_bool()
    }

    unsafe fn delete_icon(hwnd: HWND) {
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }

    unsafe fn append_item(hmenu: HMENU, id: usize, label: &str) {
        let wide = to_wide_null(label);
        let _ = AppendMenuW(hmenu, MF_STRING, id, PCWSTR(wide.as_ptr()));
    }

    unsafe fn show_popup_menu(hwnd: HWND, state: &TrayThreadState) {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };

        append_item(hmenu, CMD_TOGGLE, tr("tray_toggle"));
        append_item(hmenu, CMD_COMPACT, tr("tray_compact"));
        append_item(hmenu, CMD_THEME, tr("tray_theme"));
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        append_item(hmenu, CMD_REFRESH, tr("tray_refresh"));
        append_item(hmenu, CMD_PRECISION, tr("tray_precision"));
        append_item(hmenu, CMD_SWITCH, tr("tray_switch"));
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        append_item(hmenu, CMD_RESETS, tr("tray_resets"));
        append_item(hmenu, CMD_SETTINGS, tr("tray_settings"));
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        append_item(hmenu, CMD_QUIT, tr("tray_quit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let flags = (TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN).0;
        let cmd = TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, hwnd, None).0 as usize;
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);

        let action = match cmd {
            CMD_TOGGLE => Some(TrayAction::ToggleWindow),
            CMD_COMPACT => Some(TrayAction::ToggleCompact),
            CMD_THEME => Some(TrayAction::ToggleTheme),
            CMD_REFRESH => Some(TrayAction::RefreshAcp),
            CMD_PRECISION => Some(TrayAction::SyncJson),
            CMD_SWITCH => Some(TrayAction::SwitchAccount),
            CMD_RESETS => Some(TrayAction::OpenResets),
            CMD_SETTINGS => Some(TrayAction::OpenSettings),
            CMD_QUIT => Some(TrayAction::Quit),
            _ => None,
        };
        if let Some(a) = action {
            (state.on_action)(a);
        }
    }

    unsafe fn apply_pending_update(hwnd: HWND, state: &mut TrayThreadState) {
        let upd = state.pending.lock().ok().and_then(|mut g| g.take());
        let Some(upd) = upd else {
            return;
        };
        let rounded = upd.raw_pct.map(|p| p.round() as i64);
        let key = (
            rounded,
            upd.account_color.clone(),
            upd.disabled,
            upd.tooltip.clone(),
        );
        if state.last_key.as_ref() == Some(&key) {
            return;
        }
        state.last_key = Some(key);
        state.current_tooltip = upd.tooltip;

        let (rgba, w, h) = build_tray_rgba(upd.raw_pct, &upd.account_color, upd.disabled);
        let new_icon = rgba_to_hicon(&rgba, w, h);
        let old_icon = if new_icon.is_some() {
            state.current_icon.replace(new_icon.unwrap())
        } else {
            None
        };

        let msg = if state.icon_added { NIM_MODIFY } else { NIM_ADD };
        if add_or_modify_icon(hwnd, msg, state.current_icon, &state.current_tooltip) {
            state.icon_added = true;
        }
        if let Some(old) = old_icon {
            let _ = DestroyIcon(old);
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
            return LRESULT(0);
        }

        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayThreadState;
        if state_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *state_ptr;

        match msg {
            WM_APP_TRAY_ICON => {
                let ev = (lparam.0 as u32) & 0xFFFF;
                match ev {
                    WM_LBUTTONUP => {
                        (state.on_action)(TrayAction::ToggleWindow);
                        return LRESULT(0);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        show_popup_menu(hwnd, state);
                        return LRESULT(0);
                    }
                    _ => return LRESULT(0),
                }
            }
            WM_APP_UPDATE_TRAY => {
                apply_pending_update(hwnd, state);
                return LRESULT(0);
            }
            WM_APP_QUIT => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            m if m == state.taskbar_created_msg && m != 0 => {
                state.icon_added = add_or_modify_icon(
                    hwnd,
                    NIM_ADD,
                    state.current_icon,
                    &state.current_tooltip,
                );
                return LRESULT(0);
            }
            WM_DESTROY => {
                state.closed.store(true, Ordering::Release);
                if state.icon_added {
                    delete_icon(hwnd);
                    state.icon_added = false;
                }
                if let Some(icon) = state.current_icon.take() {
                    let _ = DestroyIcon(icon);
                }
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state_ptr));
                return LRESULT(0);
            }
            _ => {}
        }

        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    pub fn run_tray_thread(
        hwnd_slot: Arc<AtomicIsize>,
        pending: Arc<Mutex<Option<TrayVisualUpdate>>>,
        closed: Arc<AtomicBool>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
        ready_tx: mpsc::SyncSender<Result<(), String>>,
    ) {
        unsafe {
            let hinstance = match GetModuleHandleW(None) {
                Ok(h) => h.into(),
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("GetModuleHandleW failed: {e}")));
                    return;
                }
            };

            let class_name = w!("agy_meter_tray_wnd");
            let wnd_class = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..zeroed()
            };
            // Ignore ERROR_CLASS_ALREADY_EXISTS on subsequent runs
            let _ = RegisterClassW(&wnd_class);

            let (rgba, w, h) = build_tray_rgba(None, "#5B8DEF", false);
            let initial_icon = rgba_to_hicon(&rgba, w, h);
            let initial_tip = tr("tray_starting").to_string();
            let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

            let state = Box::new(TrayThreadState {
                pending,
                closed,
                on_action,
                taskbar_created_msg,
                current_icon: initial_icon,
                current_tooltip: initial_tip,
                last_key: None,
                icon_added: false,
            });
            let state_ptr = Box::into_raw(state);

            let hwnd = match CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name,
                w!("agy_meter_tray"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                HWND::default(),
                HMENU::default(),
                hinstance,
                Some(state_ptr as *const c_void),
            ) {
                Ok(h) if !h.is_invalid() => h,
                Ok(_) | Err(_) => {
                    let s = Box::from_raw(state_ptr);
                    if let Some(icon) = s.current_icon {
                        let _ = DestroyIcon(icon);
                    }
                    let _ = ready_tx.send(Err("CreateWindowExW for tray failed".to_string()));
                    return;
                }
            };

            {
                let s = &mut *state_ptr;
                s.icon_added =
                    add_or_modify_icon(hwnd, NIM_ADD, s.current_icon, &s.current_tooltip);
            }

            hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
            let _ = ready_tx.send(Ok(()));

            // If an update arrived right before HWND was published, apply it immediately.
            let _ = PostMessageW(hwnd, WM_APP_UPDATE_TRAY, WPARAM(0), LPARAM(0));

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
