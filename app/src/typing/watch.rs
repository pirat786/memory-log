use super::desktop::{allowed, modifiers_down, run, switch};
use super::AppState;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::*;

static LISTENER: Mutex<Option<u32>> = Mutex::new(None);
const QUIET: Duration = Duration::from_millis(90);
const PAUSE: Duration = Duration::from_millis(210);

#[derive(Clone, Copy)]
enum Change {
    Focus(isize),
    Text(isize, u32),
    Stop,
}
type Sender = mpsc::SyncSender<Change>;
thread_local! {
    static SIGNAL: std::cell::OnceCell<Sender> = const { std::cell::OnceCell::new() };
}

pub(super) fn input_time() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut info).as_bool().then_some(info.dwTime) }
}

fn changed(tx: &Sender, top: HWND) {
    if modifiers_down() || unsafe { GetForegroundWindow() } != top {
        return;
    }
    if let Some(time) = input_time() {
        let _ = tx.try_send(Change::Text(top.0 as isize, time));
    }
}

// Chromium can expose contenteditable changes through UIA without a Win32 Edit window.
#[windows_core::implement(IUIAutomationEventHandler)]
struct TextChanged(Sender, isize);

impl IUIAutomationEventHandler_Impl for TextChanged_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: Option<&IUIAutomationElement>,
        _: UIA_EVENT_ID,
    ) -> windows_core::Result<()> {
        if sender.is_some_and(|s| unsafe {
            s.CurrentControlType().is_ok_and(|kind| {
                kind == UIA_EditControlTypeId || kind == UIA_ComboBoxControlTypeId
            }) || s.CurrentHasKeyboardFocus().is_ok_and(|f| f.as_bool())
        }) {
            changed(&self.0, HWND(self.1 as _));
        }
        Ok(())
    }
}

struct Subscription(IUIAutomation, IUIAutomationElement, IUIAutomationEventHandler);
impl Subscription {
    unsafe fn attach(top: HWND, tx: Sender) -> Option<Self> {
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = ui.ElementFromHandle(top).ok()?;
        if let Ok(field) = ui.GetFocusedElement() {
            let _ = field.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId);
        }
        let handler: IUIAutomationEventHandler = TextChanged(tx, top.0 as isize).into();
        ui.AddAutomationEventHandler(
            UIA_Text_TextChangedEventId,
            &root,
            TreeScope_Subtree,
            None,
            &handler,
        )
        .ok()?;
        let _ = ui.AddAutomationEventHandler(
            UIA_Text_TextSelectionChangedEventId,
            &root,
            TreeScope_Subtree,
            None,
            &handler,
        );
        Some(Self(ui, root, handler))
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        unsafe {
            let _ =
                self.0
                    .RemoveAutomationEventHandler(UIA_Text_TextSelectionChangedEventId, &self.1, &self.2);
            let _ = self
                .0
                .RemoveAutomationEventHandler(UIA_Text_TextChangedEventId, &self.1, &self.2);
        }
    }
}

pub(super) fn configure(state: &Arc<AppState>) {
    let mut listener = LISTENER.lock().unwrap();
    if let Some(thread) = listener.take() {
        unsafe {
            let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    if !state.layout_fix_enabled() {
        return;
    }
    let (ready, rx) = mpsc::channel();
    let state = state.clone();
    std::thread::spawn(move || unsafe {
        let (send, events) = mpsc::sync_channel(64);
        let _ = SIGNAL.with(|slot| slot.set(send.clone()));
        let mut hooks = Vec::new();
        for kind in [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_OBJECT_FOCUS,
            EVENT_OBJECT_VALUECHANGE,
            EVENT_OBJECT_TEXTSELECTIONCHANGED,
        ] {
            let hook = SetWinEventHook(
                kind,
                kind,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            if !hook.is_invalid() {
                hooks.push(hook);
            } else {
                crate::log::info("Typing event hook failed");
            }
        }
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = ready.send(windows::Win32::System::Threading::GetCurrentThreadId());
        let _ = send.try_send(Change::Focus(GetForegroundWindow().0 as isize));
        let tx = send.clone();
        std::thread::spawn(move || super::words::with_spell_cache(|| worker(state, events, tx)));
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for hook in hooks {
            let _ = UnhookWinEvent(hook);
        }
        let _ = send.send(Change::Stop);
    });
    *listener = rx.recv().ok();
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    source: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let top = GetForegroundWindow();
    if top.0.is_null() || (source != top && !IsChild(top, source).as_bool()) {
        return;
    }
    SIGNAL.with(|slot| {
        if let Some(tx) = slot.get() {
            if matches!(event, EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_FOCUS) {
                let _ = tx.try_send(Change::Focus(top.0 as isize));
            } else {
                let mut info = GUITHREADINFO {
                    cbSize: size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                if GetGUIThreadInfo(0, &mut info).is_ok() && info.hwndFocus == source {
                    changed(tx, top);
                }
            }
        }
    });
}

fn eligible(state: &AppState, hwnd: HWND) -> Option<String> {
    let app = allowed(state, hwnd)?;
    if matches!(
        app.as_str(),
        "code"
            | "cmd"
            | "powershell"
            | "pwsh"
            | "windowsterminal"
            | "devenv"
            | "idea64"
            | "rider64"
            | "pycharm64"
            | "conhost"
            | "wezterm-gui"
            | "memory-log"
    ) {
        return None;
    }
    Some(app)
}

// Selection, text and polling notifications can describe the same input.
fn schedule(pending: &mut Option<(isize, u32, Instant)>, raw: isize, time: u32, now: Instant) {
    if !matches!(*pending, Some((window,stamp,_)) if window == raw && stamp == time) {
        *pending = Some((raw, time, now));
    }
}

#[test]
fn repeated_events_do_not_postpone_correction() {
    let start = Instant::now();
    let mut pending = None;
    schedule(&mut pending, 1, 10, start);
    schedule(&mut pending, 1, 10, start + QUIET);
    assert_eq!(pending, Some((1, 10, start)));
    schedule(&mut pending, 1, 11, start + QUIET);
    assert_eq!(pending, Some((1, 11, start + QUIET)));
}

fn worker(state: Arc<AppState>, events: mpsc::Receiver<Change>, tx: Sender) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut layouts = std::collections::HashMap::new();
    let mut previous: Option<(String, u32)> = None;
    let mut current_window: Option<isize> = None;
    let mut subscription: Option<Subscription> = None;
    let mut pending = None;
    let mut fallback = None;
    let mut last_input = input_time();
    let mut cursor = windows::Win32::Foundation::POINT::default();
    let mut handled = None;
    let mut poll = Instant::now();
    loop {
        let next = if fallback.is_some() || pending.is_some() {
            if Instant::now() >= poll {
                Err(mpsc::RecvTimeoutError::Timeout)
            } else {
                events.recv_timeout(poll.saturating_duration_since(Instant::now()))
            }
        } else {
            events.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(Change::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Change::Focus(raw)) => {
                if current_window == Some(raw) {
                    continue;
                }
                current_window = Some(raw);
                last_input = input_time();
                let _ = unsafe { GetCursorPos(&mut cursor) };
                pending = None;
                handled = None;
                fallback = None;
                drop(subscription.take());
                let hwnd = HWND(raw as _);
                if let Some((name, tid)) = previous.take() {
                    let lang = unsafe { GetKeyboardLayout(tid) }.0 as usize & 1023;
                    if matches!(lang, 9 | 25) {
                        layouts.insert(name, lang == 25);
                    }
                }
                let Some(app) = eligible(&state, hwnd) else {
                    continue;
                };
                fallback = Some((raw, app == "explorer"));
                if state.typing.settings.remember {
                    if let Some(&ru) = layouts.get(&app) {
                        unsafe {
                            switch(hwnd, ru);
                        }
                    }
                    previous = Some((app, unsafe { GetWindowThreadProcessId(hwnd, None) }));
                }
                subscription = unsafe { Subscription::attach(hwnd, tx.clone()) };
            }
            Ok(Change::Text(raw, time)) => {
                if !state.is_paused() && input_time() == Some(time) && handled != Some((raw, time)) {
                    schedule(&mut pending, raw, time, Instant::now());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                poll = Instant::now() + Duration::from_millis(30);
                let current = input_time();
                if current != last_input {
                    last_input = current;
                    let old = cursor;
                    let mouse_still = unsafe { GetCursorPos(&mut cursor).is_ok() } && old == cursor;
                    if let (Some((raw, native_only)), Some(time)) = (fallback, current) {
                        if mouse_still
                            && !modifiers_down()
                            && handled != Some((raw, time))
                            && (!native_only || unsafe { super::desktop::native_editor().is_some() })
                            && !state.is_paused()
                        {
                            schedule(&mut pending, raw, time, Instant::now());
                        }
                    }
                }
                let Some((raw, time, since)) = pending else {
                    continue;
                };
                let retry = handled == Some((raw, time));
                if since.elapsed() < if retry { PAUSE } else { QUIET } {
                    continue;
                }
                pending = None;
                let hwnd = HWND(raw as _);
                if current != Some(time) || modifiers_down() || eligible(&state, hwnd).is_none() {
                    continue;
                }
                if let Ok(_busy) = state.typing.busy.try_lock() {
                    handled = Some((raw, time));
                    let done = unsafe { run(&state, hwnd, Some((time, !retry))) }.is_some();
                    if done {
                        last_input = input_time();
                        handled = last_input.map(|stamp| (raw, stamp));
                    } else if !retry && input_time() == Some(time) {
                        // Keep receiving keystrokes while waiting for an unfinished word.
                        pending = Some((raw, time, since));
                    }
                }
            }
        }
    }
}
