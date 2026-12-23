use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{
    EM_GETLINE, EM_GETPASSWORDCHAR, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX, EM_REPLACESEL, EM_SETSEL,
};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(PartialEq, Debug)]
pub(super) struct Target {
    pub source: String,
    start: usize,
    end: usize,
    selected: bool,
    selection: (usize, usize),
}

unsafe fn message(edit: HWND, msg: u32, w: usize, l: isize) -> Option<usize> {
    let mut result = 0;
    (SendMessageTimeoutW(
        edit,
        msg,
        WPARAM(w),
        LPARAM(l),
        SMTO_ABORTIFHUNG,
        150,
        Some(&mut result),
    )
    .0 != 0)
        .then_some(result)
}

unsafe fn bounds(edit: HWND) -> Option<(usize, usize)> {
    let mut start = 0u32;
    let mut end = 0u32;
    message(
        edit,
        EM_GETSEL,
        (&mut start as *mut u32) as usize,
        (&mut end as *mut u32) as isize,
    )?;
    Some((start as usize, end as usize))
}

pub(super) unsafe fn read(edit: HWND, manual: bool, filename: bool) -> Option<Target> {
    if GetWindowLongW(edit, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) != 0
        || message(edit, EM_GETPASSWORDCHAR, 0, 0)? != 0
    {
        return None;
    }
    let (a, b) = bounds(edit)?;
    if a > b || (!manual && a != b) {
        return None;
    }
    let line = message(edit, EM_LINEFROMCHAR, a, 0)?;
    let base = message(edit, EM_LINEINDEX, line, 0)?;
    let mut data = [0u16; 8193];
    let mut end = b.checked_sub(base)?;
    if end == 0 || end >= data.len() {
        return None;
    }
    data[0] = data.len() as u16;
    let n = message(edit, EM_GETLINE, line, data.as_mut_ptr() as isize)?;
    if n < end || n > data.len() {
        return None;
    }
    // Explorer leaves the extension outside the selected basename.
    let mut stem = n;
    if filename {
        if let Some(dot) = data[..n].iter().position(|&c| c == 46) {
            let ext = String::from_utf16(&data[dot + 1..n]).ok()?;
            if dot == 0
                || !ext.split('.').all(|part| {
                    (1..=16).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            {
                return None;
            }
            stem = dot;
            if end == n && (a == b || a == base) {
                end = stem;
            } else if end > stem {
                return None;
            }
        }
    }
    let start = if a == b {
        let slice = &data[..end];
        let last = slice.iter().rposition(|c| *c != 32)?;
        if !manual && (end > last + 2 || end != stem) {
            return None;
        }
        const CONTEXT_CHARS: usize = 256;
        let from = end.saturating_sub(CONTEXT_CHARS);
        let context = String::from_utf16_lossy(&slice[from..]);
        let suffix = if manual || filename {
            super::words::suffix(&context)?
        } else {
            super::words::automatic_suffix(&context, from > 0 || base != 0)?
        };
        if from > 0 && suffix == context {
            return None;
        }
        let pos = end.checked_sub(suffix.encode_utf16().count())?;
        // A soft-wrapped line may start in the middle of a word.
        if (pos == 0 && base != 0 && GetWindowLongW(edit, GWL_STYLE) & ES_AUTOHSCROLL == 0)
            || end - pos > CONTEXT_CHARS
        {
            return None;
        }
        pos
    } else {
        a.checked_sub(base)?
    };
    let source = String::from_utf16(data.get(start..end)?).ok()?;
    Some(Target {
        start: base + start,
        end: base + end,
        selected: a != b && base + end == b,
        selection: (a, b),
        source,
    })
}

pub(super) unsafe fn replace(edit: HWND, target: &Target, text: &str) -> Option<()> {
    if text.is_empty() || bounds(edit)? != target.selection {
        return None;
    }
    let (mut start, mut end) = (target.start, target.end);
    let mut replacement = text;
    if !target.selected && target.selection == (end, end) {
        let (prefix, suffix) = super::words::unchanged_edges(&target.source, text);
        start += text[..prefix].encode_utf16().count();
        end -= text[text.len()-suffix..].encode_utf16().count();
        replacement = &text[prefix..text.len()-suffix];
    }
    if replacement.is_empty() || start >= end {
        return None;
    }
    // EM_REPLACESEL with undo enabled preserves the clipboard and groups the edit.
    let wide = HSTRING::from(replacement);
    if !target.selected {
        message(edit, EM_SETSEL, start, end as isize)?;
    }
    if bounds(edit)? != (start, end) {
        return None;
    }
    if message(edit, EM_REPLACESEL, 1, wide.as_ptr() as isize).is_none() {
        if !target.selected && bounds(edit)? == (start, end) {
            message(edit, EM_SETSEL, target.selection.0, target.selection.1 as isize)?;
        }
        return None;
    }
    let after = start + replacement.encode_utf16().count();
    if end < target.end && bounds(edit)? == (after, after) {
        let caret = after + target.end - end;
        message(edit, EM_SETSEL, caret, caret as isize)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    #[test]
    fn simulated_typing_in_private_edit() {
        let cfg = crate::typing::Settings::default();
        unsafe {
            let edit = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                w!(""),
                WS_POPUP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                600,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut stats = [0usize; 3];
            let samples = super::super::russian::ru_zipf()
                .lines()
                .flat_map(|line| line.split_whitespace().skip(1))
                .filter(|s| (6..=12).contains(&s.chars().count()))
                .step_by(97)
                .take(320);
            for (i, word) in samples.enumerate() {
                let mut letters: Vec<_> = word.chars().collect();
                let pos = 1 + (i / 4) % (letters.len() - 2);
                match i % 4 {
                    0 => {
                        letters.remove(pos);
                    }
                    1 => letters.swap(pos, pos + 1),
                    2 => letters.insert(pos, letters[pos]),
                    _ => {}
                }
                let input: String = letters.into_iter().collect();
                SetWindowTextW(edit, w!("")).unwrap();
                for unit in input.encode_utf16() {
                    SendMessageW(edit, WM_CHAR, WPARAM(unit as usize), LPARAM(1));
                }
                let target = read(edit, false, false).unwrap();
                assert_eq!(target.source, input);
                let Some(plan) = crate::typing::desktop::plan(&cfg, &target.source, false) else {
                    stats[2] += 1;
                    continue;
                };
                assert_ne!(input, word, "changed a valid dictionary form");
                replace(edit, &target, &plan.text).unwrap();
                let mut buf = [0; 64];
                let len = GetWindowTextW(edit, &mut buf);
                let actual = String::from_utf16_lossy(&buf[..len as usize]);
                assert_eq!(actual, plan.text);
                stats[usize::from(actual != word)] += 1;
            }
            DestroyWindow(edit).unwrap();
            println!(
                "Edit simulation: correct {}, incorrect {}, unchanged {}",
                stats[0], stats[1], stats[2]
            );
            assert!(stats[0] > 80 && stats[1] * 20 < stats[0]);
        }
    }

    #[test]
    fn native_edit_corrects_and_undoes_in_one_step() {
        unsafe {
            // A private hidden control avoids injecting input into the user's session.
            let edit = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                w!("Тест првиет "),
                WS_POPUP,
                0,
                0,
                320,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let content = || {
                let mut chars = [0; 64];
                let len = GetWindowTextW(edit, &mut chars);
                String::from_utf16_lossy(&chars[..len as usize])
            };
            message(edit, EM_SETSEL, 12, 12).unwrap();
            let target = read(edit, false, false).unwrap();
            assert_eq!(target.source, "Тест првиет ");
            let cfg = crate::typing::Settings::default();
            let result = crate::typing::desktop::plan(&cfg, &target.source, false).unwrap();
            assert!(result.automatic);
            message(edit, EM_SETSEL, 0, 0).unwrap();
            assert!(replace(edit, &target, &result.text).is_none());
            assert_eq!(content(), "Тест првиет ");
            message(edit, EM_SETSEL, 12, 12).unwrap();
            replace(edit, &target, &result.text).unwrap();
            assert_eq!(content(), "Тест привет ");
            SendMessageW(edit, WM_UNDO, WPARAM(0), LPARAM(0));
            assert_eq!(content(), "Тест првиет ");
            message(edit, EM_SETSEL, 0, 12).unwrap();
            let all = read(edit, true, false).unwrap();
            replace(edit, &all, "ghbdtn").unwrap();
            let bare = read(edit, false, false).unwrap();
            let result = crate::typing::desktop::plan(&cfg, &bare.source, false).unwrap();
            replace(edit, &bare, &result.text).unwrap();
            assert_eq!(content(), "привет");
            message(edit, EM_SETSEL, 0, 4).unwrap();
            assert!(read(edit, false, false).is_none());
            assert_eq!(read(edit, true, false).unwrap().source, "прив");

            SetWindowTextW(edit, w!("прожалуйста")).unwrap();
            let end = "прожалуйста".encode_utf16().count();
            message(edit, EM_SETSEL, end, end as isize).unwrap();
            let target = read(edit, false, false).unwrap();
            let result = crate::typing::desktop::plan(&cfg, &target.source, false).unwrap();
            replace(edit, &target, &result.text).unwrap();
            assert_eq!(content(), "пожалуйста");
            SendMessageW(edit, WM_UNDO, WPARAM(0), LPARAM(0));
            assert_eq!(content(), "прожалуйста");
            DestroyWindow(edit).unwrap();
        }
    }

    #[test]
    fn corrects_entire_phrase_after_pause_or_manual_selection() {
        unsafe {
            let edit = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                w!("ghbdtn yt hf,jnftn"),
                WS_POPUP,
                0,
                0,
                500,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let cfg = crate::typing::Settings::default();
            for (input, expected) in [
                ("ghbdtn yt hf,jnftn", "привет не работает"),
                ("gjrf;b xnj vj;yj cltkfnm", "покажи что можно сделать"),
                (
                    "d fynbuhfdbnb gjxtve nj yt hf,jnftn b вообще перестало работать",
                    "в антигравити почему то не работает и вообще перестало работать",
                ),
                (
                    "пожалуйста пкажи чо нибуд ме еще",
                    "пожалуйста покажи что-нибудь мне еще",
                ),
                (
                    "прожалуйста  скажи что нибудь еще!",
                    "пожалуйста  скажи что-нибудь еще!",
                ),
                ("првиет как дела ", "привет как дела "),
                ("так двай дообумчм", "так давай дообучим"),
                ("так двай дообумчм ", "так давай дообучим "),
                ("загрузть ", "загрузить "),
                (
                    "привет как покжи что мжно сделать с этим",
                    "привет как покажи что можно сделать с этим",
                ),
                ("Мжно", "Можно"),
                ("покжи", "покажи"),
                ("что мжно сделать?", "что можно сделать?"),
            ] {
                SetWindowTextW(edit, &HSTRING::from(input)).unwrap();
                let len = input.encode_utf16().count();
                for manual in [false, true] {
                    message(edit, EM_SETSEL, if manual { 0 } else { len }, len as isize).unwrap();
                    let target = read(edit, manual, false).unwrap();
                    let result = crate::typing::desktop::plan(&cfg, &target.source, manual).unwrap();
                    replace(edit, &target, &result.text).unwrap();
                    let mut buf = [0; 64];
                    let n = GetWindowTextW(edit, &mut buf);
                    assert_eq!(String::from_utf16_lossy(&buf[..n as usize]), expected);
                    if !manual {
                        assert_eq!(bounds(edit), Some((n as usize, n as usize)));
                    }
                    SendMessageW(edit, WM_UNDO, WPARAM(0), LPARAM(0));
                }
            }
            DestroyWindow(edit).unwrap();
        }
    }

    #[test]
    fn explorer_keeps_extension_and_undo() {
        unsafe {
            let edit = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                w!("gjvjub.txt"),
                WS_POPUP,
                0,
                0,
                320,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let cfg = crate::typing::Settings::default();
            for (start, end) in [(6, 6), (10, 10), (0, 10), (0, 6)] {
                let manual = start != end;
                message(edit, EM_SETSEL, start, end as isize).unwrap();
                if end == 6 && !manual {
                    assert!(read(edit, false, false).is_none());
                }
                let target = read(edit, manual, true).unwrap();
                assert_eq!(target.source, "gjvjub");
                let result = crate::typing::desktop::plan(&cfg, &target.source, manual).unwrap();
                replace(edit, &target, &result.text).unwrap();
                let mut buf = [0; 64];
                let n = GetWindowTextW(edit, &mut buf);
                assert_eq!(String::from_utf16_lossy(&buf[..n as usize]), "помоги.txt");
                SendMessageW(edit, WM_UNDO, WPARAM(0), LPARAM(0));
            }
            DestroyWindow(edit).unwrap();
        }
    }

    #[test]
    fn phrase_without_space_or_with_chromium_spaces() {
        let cfg = crate::typing::Settings::default();
        for sep in [" ", "\u{a0}", "\u{202f}"] {
            for tail in ["", sep, "!", "."] {
                let context = format!("test dhjlt{sep}hf,jnftn{tail}");
                let source = crate::typing::words::suffix(&context).unwrap();
                let result = crate::typing::desktop::plan(&cfg, source, false).unwrap();
                assert_eq!(result.text, format!("вроде{sep}работает{tail}"));
            }
        }
    }

    #[test]
    fn password_edits_are_skipped() {
        unsafe {
            let edit = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                w!("првиет "),
                WS_POPUP | WINDOW_STYLE(ES_PASSWORD as u32),
                0,
                0,
                320,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            message(edit, EM_SETSEL, 7, 7).unwrap();
            assert!(read(edit, true, false).is_none());
            assert!(read(edit, false, false).is_none());
            DestroyWindow(edit).unwrap();
        }
    }
}
