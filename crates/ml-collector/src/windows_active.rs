use std::time::{Duration, Instant};

use ml_core::Sample;
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};

use crate::Collector;

/// Читает время последнего ввода в сеансе, без перехвата клавиш или мыши.
pub fn idle_seconds() -> Option<u32> {
    let mut input = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut input).as_bool().then(|| GetTickCount().wrapping_sub(input.dwTime) / 1000) }
}

/// На экране блокировки и защищённом рабочем столе обычные окна не активны.
pub fn interactive_desktop() -> bool {
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else {
            return false;
        };
        let mut name = [0u16; 128];
        let result = GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            std::mem::size_of_val(&name) as u32,
            None,
        );
        let _ = CloseDesktop(desktop);
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        result.is_ok() && String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case("Default")
    }
}

const URL_REFRESH_INTERVAL: Duration = Duration::from_secs(15);

thread_local! {
    static UIA: Option<IUIAutomation> = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
    };
}

fn find_url_in_tree(
    walker: &IUIAutomationTreeWalker,
    el: &IUIAutomationElement,
    depth: usize,
    budget: &mut usize,
) -> Option<String> {
    if depth > 10 || *budget == 0 {
        return None;
    }
    *budget -= 1;

    let ctrl_type = unsafe { el.CurrentControlType() }.ok();
    if ctrl_type == Some(UIA_DocumentControlTypeId) {
        return None;
    }
    if ctrl_type == Some(UIA_EditControlTypeId) {
        if let Ok(pat) = unsafe { el.GetCurrentPattern(UIA_ValuePatternId) } {
            if let Ok(val_pat) = pat.cast::<IUIAutomationValuePattern>() {
                if let Ok(bstr) = unsafe { val_pat.CurrentValue() } {
                    if let Some(clean) = ml_core::privacy::sanitize_url(&bstr.to_string()) {
                        return Some(clean);
                    }
                }
            }
        }
    }

    let mut child = unsafe { walker.GetFirstChildElement(el) }.ok();
    while let Some(node) = child {
        if let Some(found) = find_url_in_tree(walker, &node, depth + 1, budget) {
            return Some(found);
        }
        if *budget == 0 {
            break;
        }
        child = unsafe { walker.GetNextSiblingElement(&node) }.ok();
    }
    None
}

fn read_browser_url(hwnd: HWND) -> Option<String> {
    UIA.with(|cell| {
        let uia = cell.as_ref()?;
        let root = unsafe { uia.ElementFromHandle(hwnd) }.ok()?;
        let walker = unsafe { uia.ControlViewWalker() }.ok()?;
        let mut budget = 200usize;
        find_url_in_tree(&walker, &root, 0, &mut budget)
    })
}

pub struct ActiveWindowCollector {
    last_hwnd: isize,
    last_pid: u32,
    last_app: String,
    last_url_hwnd: isize,
    last_url_title: String,
    last_url: Option<String>,
    last_url_at: Option<Instant>,
}

impl ActiveWindowCollector {
    pub fn new() -> Self {
        Self {
            last_hwnd: 0,
            last_pid: 0,
            last_app: String::new(),
            last_url_hwnd: 0,
            last_url_title: String::new(),
            last_url: None,
            last_url_at: None,
        }
    }
}

impl Collector for ActiveWindowCollector {
    fn sample(&mut self) -> Option<Sample> {
        self.sample_with_url(true)
    }

    fn sample_with_url(&mut self, collect_url: bool) -> Option<Sample> {
        let (app, title, hwnd) = unsafe { self.foreground_window()? };
        let url = if collect_url && ml_core::sites::is_browser(&app) {
            let hwnd_raw = hwnd.0 as isize;
            let stale = self
                .last_url_at
                .is_none_or(|t| t.elapsed() >= URL_REFRESH_INTERVAL);
            if hwnd_raw != self.last_url_hwnd || title != self.last_url_title || stale {
                self.last_url = read_browser_url(hwnd);
                self.last_url_hwnd = hwnd_raw;
                self.last_url_title = title.clone();
                self.last_url_at = Some(Instant::now());
            }
            self.last_url.clone()
        } else {
            None
        };
        Some(Sample {
            ts: chrono::Utc::now().timestamp(),
            app,
            title,
            idle_secs: idle_seconds().unwrap_or_default(),
            url,
        })
    }
}

impl ActiveWindowCollector {
    unsafe fn foreground_window(&mut self) -> Option<(String, String, HWND)> {
        let hwnd = GetForegroundWindow();
        if hwnd == HWND::default() {
            return None;
        }

        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf);
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let hwnd_raw = hwnd.0 as isize;
        let app = if hwnd_raw == self.last_hwnd && pid == self.last_pid && !self.last_app.is_empty() {
            self.last_app.clone()
        } else {
            let resolved = process_name(pid).unwrap_or_else(|| "unknown".to_string());
            self.last_hwnd = hwnd_raw;
            self.last_pid = pid;
            self.last_app = resolved.clone();
            resolved
        };
        Some((app, title, hwnd))
    }
}

pub(crate) unsafe fn window_app(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    process_name(pid)
}

unsafe fn process_name(pid: u32) -> Option<String> {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
    let _ = CloseHandle(handle);
    ok.ok()?;

    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let file = path.rsplit('\\').next()?;
    Some(file.trim_end_matches(".exe").to_string())
}
