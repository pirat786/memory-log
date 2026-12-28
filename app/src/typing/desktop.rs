use super::{native_edit, words, AppState, Settings};
use ml_core::privacy::{looks_like_secret, HIDDEN_APP};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const LIMIT: i32 = 8192;
thread_local! {
    static AUTOMATION: Option<IUIAutomation> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
    };
}

pub(super) fn allowed(state: &AppState, hwnd: HWND) -> Option<String> {
    if !state.layout_fix_enabled() || state.is_paused() || !ml_collector::interactive_desktop() {
        return None;
    }
    let mut collector = ml_collector::default_collector();
    let sample = ml_core::PrivacyFilter::default().apply(collector.sample_with_url(false)?);
    if sample.app == HIDDEN_APP
        || sample.app == "unknown"
        || state.cached_recording_settings().excludes(&sample.app)
        || unsafe { GetForegroundWindow() } != hwnd
    {
        return None;
    }
    Some(sample.app.to_lowercase())
}

pub(super) fn manual(state: Arc<AppState>) {
    let raw = unsafe { GetForegroundWindow() }.0 as isize;
    std::thread::spawn(move || {
        let hwnd = HWND(raw as _);
        for _ in 0..80 {
            if unsafe { GetForegroundWindow() } != hwnd {
                return;
            }
            if !modifiers_down() {
                if let Ok(_busy) = state.typing.busy.try_lock() {
                    if allowed(&state, hwnd).is_none() {
                        return;
                    }
                    if unsafe { run(&state, hwnd, None) }.is_none() {
                        std::thread::sleep(Duration::from_millis(130));
                        if !modifiers_down() && allowed(&state, hwnd).is_some() {
                            unsafe {
                                let _ = run(&state, hwnd, None);
                            }
                        }
                    }
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

pub(super) fn modifiers_down() -> bool {
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) < 0 })
}

unsafe fn selection(pattern: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    let ranges = pattern.GetSelection().ok()?;
    if ranges.Length().ok()? != 1 {
        return None;
    }
    ranges.GetElement(0).ok()
}

unsafe fn read(range: &IUIAutomationTextRange) -> Option<String> {
    let raw = range.GetText(LIMIT + 1).ok()?;
    if raw.len() > LIMIT as usize {
        return None;
    }
    String::from_utf16(raw.as_wide()).ok()
}

unsafe fn previous_word(range: &IUIAutomationTextRange, manual: bool) -> Option<String> {
    let start = TextPatternRangeEndpoint_Start;
    let end = TextPatternRangeEndpoint_End;
    let left = range.Clone().ok()?;
    const CONTEXT_CHARS: i32 = 256;
    let moved = left.MoveEndpointByUnit(start, TextUnit_Character, -CONTEXT_CHARS).ok()?;
    let context = read(&left)?;
    let trimmed = context.trim_end_matches(words::SPACES);
    if !manual {
        let right = range.Clone().ok()?;
        right.MoveEndpointByUnit(end, TextUnit_Character, 1).ok()?;
        if context[trimmed.len()..].chars().count() > 1 || !read(&right)?.trim().is_empty() {
            return None;
        }
    }
    let suffix = if manual {
        words::suffix(&context)?
    } else {
        words::automatic_suffix(&context, moved == -CONTEXT_CHARS)?
    };
    if moved == -CONTEXT_CHARS && suffix == context {
        return None;
    }
    range
        .MoveEndpointByUnit(start, TextUnit_Character, -(suffix.chars().count() as i32))
        .ok()?;
    if range.CompareEndpoints(end, &left, end).ok()? != 0 || read(range)? != suffix {
        return None;
    }
    Some(suffix.to_owned())
}

pub(super) fn plan(cfg: &Settings, source: &str, manual: bool) -> Option<words::Suggestion> {
    let word = source.trim_end_matches(words::SPACES);
    // A completed Russian sentence can look like a mixed-case password.
    // Only strip a single trailing punctuation mark after a typed space.
    let checked = word
        .strip_suffix(['.', '!', '?', ','])
        .filter(|body| {
            let mut chars = body.chars();
            source != word
                && matches!(chars.next(), Some('А'..='Я' | 'Ё'))
                && chars.all(|c| matches!(c, 'а'..='я' | 'ё'))
        })
        .unwrap_or(word);
    if word.is_empty() || looks_like_secret(checked) {
        return None;
    }
    let mut result = if let Some(s) = words::suggest_live(cfg, word, !manual && source == word) {
        s
    } else if manual {
        let (text, ru) = crate::sys_tools::win::fix_keyboard_layout_with_target(word);
        words::Suggestion {
            text,
            language: Some(ru),
            automatic: false,
        }
    } else {
        return None;
    };
    result.text.push_str(&source[word.len()..]);
    if result.text == source {
        return None;
    }
    let short_omission = result.language.is_none()
        && word.chars().count() == 4
        && word
            .chars()
            .all(|c| matches!(c, 'а'..='я' | 'ё' | 'А'..='Я' | 'Ё'))
        && result.text.chars().count() == 5;
    if !manual && (!result.automatic || (source == word && word.chars().count() < 5 && !short_omission)) {
        return None;
    }
    result.automatic = true;
    Some(result)
}

fn ready(source: &str, automatic: Option<(u32, bool)>) -> bool {
    !matches!(automatic, Some((_, true))) || source.ends_with(words::SPACES)
}

fn unchanged(automatic: Option<(u32, bool)>) -> bool {
    automatic.is_none_or(|(stamp, _)| super::watch::input_time() == Some(stamp))
}

unsafe fn run_native(state: &AppState, cfg: &Settings, hwnd: HWND, edit: HWND, automatic: Option<(u32, bool)>) -> Option<()> {
    let manual = automatic.is_none();
    let filename = allowed(state, hwnd)? == "explorer";
    let target = native_edit::read(edit, manual, filename)?;
    if !ready(&target.source, automatic) {
        return None;
    }
    let result = plan(cfg, &target.source, manual)?;
    if allowed(state, hwnd).is_none()
        || native_edit::read(edit, manual, filename)? != target
        || native_editor()? != edit
        || GetForegroundWindow() != hwnd
        || !unchanged(automatic)
        || modifiers_down()
    {
        return None;
    }
    native_edit::replace(edit, &target, &result.text)?;
    if let Some(ru) = result.language {
        switch(hwnd, ru);
    }
    Some(())
}

unsafe fn is_writable_value(el: &IUIAutomationElement) -> Option<bool> {
    let value = el
        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        .ok()?;
    Some(!value.CurrentIsReadOnly().ok()?.as_bool())
}

unsafe fn is_editable_element(el: &IUIAutomationElement, manual: bool) -> bool {
    if el.CurrentIsPassword().is_ok_and(|p| p.as_bool())
        || !el.CurrentHasKeyboardFocus().is_ok_and(|f| f.as_bool())
        || is_writable_value(el) == Some(false)
    {
        return false;
    }
    let Ok(kind) = el.CurrentControlType() else {
        return false;
    };
    let role = el
        .CurrentAriaRole()
        .map(|r| r.to_string().to_ascii_lowercase())
        .unwrap_or_default();
    if kind == UIA_EditControlTypeId
        || kind == UIA_ComboBoxControlTypeId
        || matches!(role.as_str(), "textbox" | "combobox" | "searchbox")
    {
        return true;
    }
    kind == UIA_DocumentControlTypeId && (manual || is_writable_value(el) == Some(true))
}

unsafe fn focused_field(ui: &IUIAutomation, hwnd: HWND, manual: bool) -> Option<IUIAutomationElement> {
    let initial = ui.GetFocusedElement().ok();
    if let Some(ref field) = initial {
        if is_editable_element(field, manual)
            && field
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .is_ok()
        {
            return initial;
        }
    }
    let condition = ui
        .CreatePropertyCondition(
            UIA_HasKeyboardFocusPropertyId,
            &windows_core::VARIANT::from(true),
        )
        .ok()?;
    if let Ok(list) = ui
        .ElementFromHandle(hwnd)
        .and_then(|root| root.FindAll(TreeScope_Descendants, &condition))
    {
        let count = list.Length().unwrap_or(0);
        for i in (0..count).rev() {
            if let Ok(el) = list.GetElement(i) {
                if is_editable_element(&el, manual)
                    && el
                        .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                        .is_ok()
                {
                    return Some(el);
                }
            }
        }
    }
    manual.then_some(initial).flatten()
}

pub(super) unsafe fn run(state: &AppState, hwnd: HWND, automatic: Option<(u32, bool)>) -> Option<()> {
    let manual = automatic.is_none();
    let cfg = &state.typing.settings;
    if hwnd != GetForegroundWindow() || !state.layout_fix_enabled() || state.is_paused() {
        return None;
    }
    if let Some(edit) = native_editor() {
        return run_native(state, cfg, hwnd, edit, automatic);
    }
    let ui = AUTOMATION.with(Clone::clone)?;
    let field = focused_field(&ui, hwnd, manual)?;
    if !is_editable_element(&field, manual) {
        return None;
    }
    // Electron IDEs also expose their code editor and terminal as text boxes.
    if !manual {
        let class = field
            .CurrentClassName()
            .unwrap_or_default()
            .to_string()
            .to_lowercase();
        let name = field.CurrentName().unwrap_or_default().to_string().to_lowercase();
        if ["monaco", "xterm", "inputarea"].iter().any(|s| class.contains(s))
            || [
                "editor content",
                "terminal input",
                "содержимое редактора",
                "ввод терминала",
            ]
            .iter()
            .any(|s| name.contains(s))
        {
            return None;
        }
    }
    let pattern: IUIAutomationTextPattern = field.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
    let original = selection(&pattern)?;
    let range = original.Clone().ok()?;
    let empty = range
        .CompareEndpoints(
            TextPatternRangeEndpoint_Start,
            &range,
            TextPatternRangeEndpoint_End,
        )
        .ok()?
        == 0;
    let source = if empty {
        previous_word(&range, manual)?
    } else if manual {
        read(&range)?
    } else {
        return None;
    };
    if !ready(&source, automatic) {
        return None;
    }
    let result = plan(cfg, &source, manual)?;
    allowed(state, hwnd)?;
    let focused = || -> Option<bool> {
        Some(
            ui.CompareElements(&field, &focused_field(&ui, hwnd, manual)?)
                .ok()?
                .as_bool()
                && hwnd == GetForegroundWindow()
                && !modifiers_down()
                && state.layout_fix_enabled()
                && !state.is_paused(),
        )
    };
    if !focused()? || !original.Compare(&selection(&pattern)?).ok()?.as_bool() || read(&range)? != source {
        return None;
    }
    if result.text.is_empty() || result.text.chars().any(char::is_control) {
        return None;
    }
    let (source, replacement, tail) = if manual {
        (source.as_str(), result.text.as_str(), "")
    } else {
        automatic_edit(&source, &result.text)?
    };
    if !manual {
        // Anchor at the original caret. Chromium can count Unicode characters differently.
        let end = TextPatternRangeEndpoint_End;
        let start = TextPatternRangeEndpoint_Start;
        range.MoveEndpointByRange(start, &original, end).ok()?;
        range.MoveEndpointByUnit(start, TextUnit_Character, -((source.chars().count() + tail.chars().count()) as i32)).ok()?;
        if !tail.is_empty() {
            range.MoveEndpointByUnit(end, TextUnit_Character, -(tail.chars().count() as i32)).ok()?;
        }
        if read(&range)? != source || !unchanged(automatic) {
            return None;
        }
    }
    let selected = || selection(&pattern).is_some_and(|s| {
        range.Compare(&s).is_ok_and(|v| v.as_bool()) && read(&s).as_deref() == Some(source)
    });
    if empty {
        range.Select().ok()?;
    }
    // Keep the selection window short. Never type over an unverified selection.
    for _ in 0..8 {
        if selected() || !unchanged(automatic) || GetForegroundWindow() != hwnd {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    if !field.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
        || !state.layout_fix_enabled() || state.is_paused() || modifiers_down()
        || !selected() || !unchanged(automatic)
        || !replace(hwnd, replacement)
    {
        if empty && GetForegroundWindow() == hwnd && selected() {
            let _ = original.Select();
        }
        return None;
    }
    if !tail.is_empty() {
        let _ = restore_caret(&pattern, hwnd, replacement, tail);
    }
    if let Some(ru) = result.language {
        switch(hwnd, ru);
    }
    Some(())
}

// Never replay a sentence through SendInput. Prefer the most recent correction
// when several words changed, and allow a two-word merge such as "се годня".
fn automatic_edit<'a>(before: &'a str, after: &'a str) -> Option<(&'a str, &'a str, &'a str)> {
    let (left, right) = words::unchanged_edges(before, after);
    let tail = &before[before.len()-right..];
    let old = &before[left..before.len()-right];
    let new = &after[left..after.len()-right];
    let counts = (old.split_whitespace().count(), new.split_whitespace().count());
    let (old, new) = match counts {
        (1, 1) | (1, 2) | (2, 1) => (old, new),
        (a, b) if a == b => (
            old.split_inclusive(words::SPACES).next_back()?,
            new.split_inclusive(words::SPACES).next_back()?,
        ),
        _ => return None,
    };
    (old != new && !old.trim().is_empty() && !new.trim().is_empty()
        && old.chars().count() <= 48 && new.chars().count() <= 64)
        .then_some((old, new, tail))
}

unsafe fn restore_caret(pattern: &IUIAutomationTextPattern, hwnd: HWND, text: &str, tail: &str) -> Option<()> {
    let start = TextPatternRangeEndpoint_Start;
    let end = TextPatternRangeEndpoint_End;
    let stamp = super::watch::input_time()?;
    for _ in 0..8 {
        let caret = selection(pattern)?;
        if GetForegroundWindow() != hwnd || super::watch::input_time()? != stamp {
            return None;
        }
        if caret.CompareEndpoints(start, &caret, end).ok()? == 0 {
            let left = caret.Clone().ok()?;
            left.MoveEndpointByUnit(start, TextUnit_Character, -(text.chars().count() as i32)).ok()?;
            let right = caret.Clone().ok()?;
            right.MoveEndpointByUnit(end, TextUnit_Character, tail.chars().count() as i32).ok()?;
            if read(&left)? == text && read(&right)? == tail {
                right.MoveEndpointByRange(start, &right, end).ok()?;
                if caret.Compare(&selection(pattern)?).ok()?.as_bool()
                    && GetForegroundWindow() == hwnd && super::watch::input_time()? == stamp {
                    right.Select().ok()?;
                }
                return Some(());
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_pass_only_edits_completed_words() {
        assert!(!ready("покжи", Some((1, true))));
        assert!(ready("покжи ", Some((1, true))));
        assert!(ready("покжи\u{a0}", Some((1, true))));
        assert!(ready("покжи", Some((1, false))));
        assert!(ready("покжи", None));
    }

    #[test]
    fn browser_preserves_surrounding_words() {
        assert_eq!(
            automatic_edit("очень длинная фраза првиет мир ", "очень длинная фраза привет мир "),
            Some(("првиет ", "привет ", "мир "))
        );
        assert_eq!(
            automatic_edit("првиет как длеа ", "привет как дела "),
            Some(("длеа ", "дела ", ""))
        );
        assert_eq!(
            automatic_edit("было се годня", "было сегодня"),
            Some(("се годня", "сегодня", ""))
        );
        assert_eq!(
            automatic_edit("я\u{a0}покжи\u{a0}", "я\u{a0}покажи\u{a0}"),
            Some(("покжи\u{a0}", "покажи\u{a0}", ""))
        );
        assert!(automatic_edit("не удалять текст", "").is_none());
        assert!(automatic_edit("всё хорошо", "всё хорошо").is_none());
    }

    #[test]
    fn live_typing_skips_space_shift_on_unfinished_word() {
        let cfg = Settings::default();
        assert!(plan(&cfg, "скок темп ап", false).is_none());
        assert!(plan(&cfg, "скок темп апа", false).is_none());
        assert_eq!(plan(&cfg, "на стак ", false).map(|s| s.text), Some("нас так ".into()));
        assert_eq!(plan(&cfg, "на стак", true).map(|s| s.text), Some("нас так".into()));
    }
}

pub(super) unsafe fn native_editor() -> Option<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    GetGUIThreadInfo(0, &mut info).ok()?;
    let mut class = [0; 64];
    let len = GetClassNameW(info.hwndFocus, &mut class);
    let name = String::from_utf16_lossy(&class[..len.max(0) as usize]).to_lowercase();
    (name == "edit" || name.starts_with("richedit")).then_some(info.hwndFocus)
}

unsafe fn replace(hwnd: HWND, text: &str) -> bool {
    let mut inputs = Vec::new();
    for unit in text.encode_utf16() {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
        }
    }
    hwnd == GetForegroundWindow() && SendInput(&inputs, size_of::<INPUT>() as i32) as usize == inputs.len()
}

pub(super) unsafe fn switch(hwnd: HWND, ru: bool) {
    let mut layouts = [HKL::default(); 32];
    let count = GetKeyboardLayoutList(Some(&mut layouts));
    let target = if ru { 25 } else { 9 };
    if let Some(hkl) = layouts
        .iter()
        .take(count.max(0) as usize)
        .find(|h| h.0 as usize & 1023 == target)
    {
        if hwnd == GetForegroundWindow() {
            let _ = PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl.0 as isize));
        }
    }
}
