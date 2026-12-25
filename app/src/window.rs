use std::sync::Arc;
#[cfg(windows)]
use std::sync::OnceLock;

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Size, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::log;
use crate::state::AppState;

#[cfg(windows)]
static OVERLAY_APP: OnceLock<AppHandle> = OnceLock::new();

#[cfg(windows)]
pub fn reassert_topmost(w: &WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    if !w.is_visible().unwrap_or(false) {
        return;
    }
    let Ok(hwnd) = w.hwnd() else { return };
    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd.0),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

#[cfg(not(windows))]
pub fn reassert_topmost(_w: &WebviewWindow) {}

pub fn keep_overlays_on_top(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("widget") {
        reassert_topmost(&w);
    }
    if let Some(w) = app.get_webview_window("pet") {
        reassert_topmost(&w);
    }
}

/// Поддерживает `widget` и `pet` поверх всех остальных окон по событиям смены активного окна
/// и выхода из свёрнутого состояния (Win+D), без опроса и нагрузки в простое.
#[cfg(windows)]
pub fn spawn_topmost_watch(app: AppHandle) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MINIMIZEEND, MSG, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    };

    if OVERLAY_APP.set(app).is_err() {
        return;
    }

    unsafe extern "system" fn on_win_event(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _hwnd: HWND,
        _id_object: i32,
        _id_child: i32,
        _event_thread: u32,
        _event_time: u32,
    ) {
        if let Some(app) = OVERLAY_APP.get() {
            keep_overlays_on_top(app);
        }
    }

    std::thread::Builder::new()
        .name("topmost-watch".into())
        .spawn(|| unsafe {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let hook_fg = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_win_event),
                0,
                0,
                flags,
            );
            let hook_min = SetWinEventHook(
                EVENT_SYSTEM_MINIMIZEEND,
                EVENT_SYSTEM_MINIMIZEEND,
                None,
                Some(on_win_event),
                0,
                0,
                flags,
            );
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !hook_fg.is_invalid() {
                let _ = UnhookWinEvent(hook_fg);
            }
            if !hook_min.is_invalid() {
                let _ = UnhookWinEvent(hook_min);
            }
        })
        .ok();
}

#[cfg(not(windows))]
pub fn spawn_topmost_watch(_app: AppHandle) {}

const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --renderer-process-limit=1";

/// Показывает главное окно. Когда оно закрыто, его веб-часть уничтожена (чтобы в памяти
/// оставался один процесс), поэтому окно создаётся заново по настройкам из tauri.conf.json.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    let Some(cfg) = app.config().app.windows.first() else { return };
    match WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
        Ok(w) => {
            let _ = w.set_focus();
        }
        Err(e) => log::info(&format!("не удалось открыть окно: {e}")),
    }
}

const COLLAPSED_W: f64 = 16.0;
const COLLAPSED_H: f64 = 68.0;
const EXPANDED_W: f64 = 350.0;
const EXPANDED_MIN_H: f64 = 220.0;
const EXPANDED_MAX_H: f64 = 460.0;
const EXPANDED_DEFAULT_H: f64 = 245.0;

fn dock_right_edge(w: &WebviewWindow, width: f64, height: f64) {
    let Ok(Some(monitor)) = w.current_monitor().or_else(|_| w.primary_monitor()) else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let margin = if width > COLLAPSED_W { 10.0 } else { 0.0 };
    let x = area.position.x as f64 + area.size.width as f64 - (width + margin) * scale;
    let y = area.position.y as f64 + (area.size.height as f64 - height * scale) * 0.45;
    let _ = w.set_size(Size::Logical(LogicalSize::new(width, height)));
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
    reassert_topmost(w);
}

pub fn open_widget(app: &AppHandle) -> bool {
    if app.get_webview_window("widget").is_some() {
        return true;
    }
    match WebviewWindowBuilder::new(app, "widget", WebviewUrl::App("widget.html".into()))
        .title("Memory Log Widget")
        .inner_size(COLLAPSED_W, COLLAPSED_H)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .additional_browser_args(BROWSER_ARGS)
        .build()
    {
        Ok(w) => {
            dock_right_edge(&w, COLLAPSED_W, COLLAPSED_H);
            let _ = w.show();
            reassert_topmost(&w);
            true
        }
        Err(e) => {
            log::info(&format!("не удалось открыть виджет: {e}"));
            false
        }
    }
}

pub fn toggle_widget(app: &AppHandle) -> bool {
    let open = if let Some(w) = app.get_webview_window("widget") {
        if crate::quick_files::is_drop_active() {
            let _ = w.show();
            let _ = w.set_focus();
            let _ = w.emit("widget-expand", ());
            true
        } else {
            let _ = w.close();
            false
        }
    } else {
        open_widget(app)
    };
    if let Some(state) = app.try_state::<Arc<AppState>>() {
        state.set_widget_enabled(open);
    }
    let _ = app.emit("widget-state", open);
    open
}

pub fn resize_widget(app: &AppHandle, expanded: bool, height: Option<f64>, focus: bool) {
    if let Some(w) = app.get_webview_window("widget") {
        if expanded {
            let h = height
                .unwrap_or(EXPANDED_DEFAULT_H)
                .clamp(EXPANDED_MIN_H, EXPANDED_MAX_H);
            dock_right_edge(&w, EXPANDED_W, h);
            if focus {
                let _ = w.set_focus();
            }
        } else {
            dock_right_edge(&w, COLLAPSED_W, COLLAPSED_H);
        }
    }
}

const PET_W: f64 = 160.0;
const PET_H: f64 = 128.0;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct PetMonitor {
    pub min_x: i32,
    pub max_x: i32,
    pub top_y: i32,
    pub floor_y: i32,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct PetEnv {
    pub cursor: Option<(i32, i32)>,
    pub active_rect: Option<(i32, i32, i32, i32)>,
    pub active_window: Option<[u32; 2]>,
    pub tracked_rect: Option<(i32, i32, i32, i32)>,
    pub input_time: Option<u32>,
    pub fullscreen: bool,
}

#[cfg(windows)]
fn pet_frame(hwnd: windows::Win32::Foundation::HWND) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    // GetWindowRect includes invisible resize borders above the painted title bar.
    let mut rect = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        ).is_err() {
            GetWindowRect(hwnd, &mut rect).ok()?;
        }
    }
    Some((rect.left, rect.top, rect.right, rect.bottom))
}

#[cfg(windows)]
pub fn pet_env(tracked: Option<[u32; 2]>) -> PetEnv {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible,
    };

    let mut pt = POINT::default();
    let cursor = unsafe { GetCursorPos(&mut pt).ok().map(|()| (pt.x, pt.y)) };

    let mut active_rect = None;
    let mut active_window = None;
    let mut fullscreen = false;

    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        let own_pid = std::process::id();
        let visible = unsafe { IsWindowVisible(fg).as_bool() };
        let minimized = unsafe { IsIconic(fg).as_bool() };

        if pid != 0 && pid != own_pid && visible && !minimized {
            let mut cls = [0u16; 64];
            let len = unsafe { GetClassNameW(fg, &mut cls) };
            let class_name = String::from_utf16_lossy(&cls[..len.max(0) as usize]);
            let is_shell = matches!(
                class_name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            );
            if !is_shell {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(fg, &mut rc).is_ok() } {
                    let w = rc.right - rc.left;
                    let h = rc.bottom - rc.top;
                    if w > 120 && h > 80 {
                        active_rect = pet_frame(fg);
                        active_window = active_rect.map(|_| [fg.0 as u32, pid]);
                        let mon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
                        let mut mi = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
                            let mr = mi.rcMonitor;
                            fullscreen = rc.left <= mr.left
                                && rc.top <= mr.top
                                && rc.right >= mr.right
                                && rc.bottom >= mr.bottom;
                        }
                    }
                }
            }
        }
    }

    let tracked_rect = tracked.and_then(|id @ [handle, owner]| {
        if Some(id) == active_window {
            return active_rect;
        }
        let hwnd = windows::Win32::Foundation::HWND(handle as usize as _);
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid != owner || pid == std::process::id()
                || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool()
            {
                return None;
            }
        }
        pet_frame(hwnd)
    });
    PetEnv {
        cursor, active_rect, active_window, tracked_rect, fullscreen,
        input_time: crate::typing::input_time(),
    }
}

#[cfg(not(windows))]
pub fn pet_env(_tracked: Option<[u32; 2]>) -> PetEnv {
    PetEnv {
        cursor: None, active_rect: None, active_window: None, tracked_rect: None,
        input_time: None, fullscreen: false,
    }
}

fn monitor_to_pet(monitor: &tauri::Monitor) -> PetMonitor {
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let min_x = area.position.x;
    let max_x = area.position.x + area.size.width as i32 - (PET_W * scale).round() as i32;
    let top_y = area.position.y;
    let floor_y = area.position.y + area.size.height as i32 - (PET_H * scale).round() as i32;
    PetMonitor {
        min_x,
        max_x: max_x.max(min_x + 1),
        top_y,
        floor_y,
        scale,
    }
}

pub fn pet_monitors(app: &AppHandle) -> Vec<PetMonitor> {
    let Some(w) = app.get_webview_window("pet") else {
        return vec![PetMonitor { min_x: 0, max_x: 800, top_y: 0, floor_y: 500, scale: 1.0 }];
    };
    let mut list: Vec<PetMonitor> = w
        .available_monitors()
        .map(|ms| ms.iter().map(monitor_to_pet).collect())
        .unwrap_or_default();
    if list.is_empty() {
        if let Ok(Some(m)) = w.current_monitor().or_else(|_| w.primary_monitor()) {
            list.push(monitor_to_pet(&m));
        }
    }
    if list.is_empty() {
        list.push(PetMonitor { min_x: 0, max_x: 800, top_y: 0, floor_y: 500, scale: 1.0 });
    }
    list.sort_by_key(|m| (m.min_x, m.top_y));
    list
}

pub fn pet_bounds(app: &AppHandle) -> (i32, i32, i32) {
    let Some(w) = app.get_webview_window("pet") else { return (0, 800, 500) };
    let Ok(Some(monitor)) = w.current_monitor().or_else(|_| w.primary_monitor()) else {
        return (0, 800, 500);
    };
    let m = monitor_to_pet(&monitor);
    (m.min_x, m.max_x, m.floor_y)
}

pub fn open_pet(app: &AppHandle) -> bool {
    if app.get_webview_window("pet").is_some() {
        return true;
    }
    match WebviewWindowBuilder::new(app, "pet", WebviewUrl::App("pet.html".into()))
        .title("Memory Log Pet")
        .inner_size(PET_W, PET_H)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .additional_browser_args(BROWSER_ARGS)
        .build()
    {
        Ok(w) => {
            let (min_x, max_x, y) = pet_bounds(app);
            let start_x = min_x + ((max_x - min_x) / 2);
            let _ = w.set_position(PhysicalPosition::new(start_x, y));
            let _ = w.show();
            reassert_topmost(&w);
            true
        }
        Err(e) => {
            log::info(&format!("не удалось открыть питомца: {e}"));
            false
        }
    }
}

pub fn toggle_pet(app: &AppHandle) -> bool {
    let open = if let Some(w) = app.get_webview_window("pet") {
        let _ = w.close();
        false
    } else {
        open_pet(app)
    };
    if let Some(state) = app.try_state::<Arc<AppState>>() {
        state.set_pet_enabled(open);
    }
    let _ = app.emit("pet-state", open);
    open
}

pub fn move_pet(app: &AppHandle, x: i32, y: i32) {
    if let Some(w) = app.get_webview_window("pet") {
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
}
