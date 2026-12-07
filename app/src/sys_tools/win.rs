#[cfg(windows)]
mod win {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn extract_file_path(raw: &str) -> Option<std::path::PathBuf> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let candidate = if let Some(rest) = trimmed.strip_prefix('"') {
            rest.split('"').next().unwrap_or("")
        } else if std::path::Path::new(trimmed).exists() {
            trimmed
        } else {
            let lower = trimmed.to_ascii_lowercase();
            if let Some(idx) = lower.find(".exe").or_else(|| lower.find(".lnk")) {
                &trimmed[..idx + 4]
            } else {
                trimmed.split_whitespace().next().unwrap_or("")
            }
        };
        let path = std::path::PathBuf::from(candidate.trim());
        path.exists().then_some(path)
    }

    pub fn reveal_in_explorer(target: &str) -> Result<(), String> {
        let path = extract_file_path(target).ok_or_else(|| "system.path_not_found".to_string())?;
        Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn open_url(raw: &str) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let clean = super::validate_http_url(raw)?;
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let url_w: Vec<u16> = clean.encode_utf16().chain(std::iter::once(0)).collect();
        let res = unsafe {
            ShellExecuteW(None, PCWSTR(op.as_ptr()), PCWSTR(url_w.as_ptr()), None, None, SW_SHOWNORMAL)
        };
        if (res.0 as isize) <= 32 {
            return Err(format!("Failed to open URL (code {})", res.0 as isize));
        }
        Ok(())
    }

    fn send_keys(events: &[(u16, bool)]) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
            KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LEFT,
        };
        let inputs: Vec<INPUT> = events
            .iter()
            .map(|&(vk, up)| {
                let mut flags = KEYBD_EVENT_FLAGS(0);
                if up {
                    flags |= KEYEVENTF_KEYUP;
                }
                if vk == VK_LEFT.0 {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            wScan: 0,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                }
            })
            .collect();
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn wait_clipboard_change(before: u32) -> bool {
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            if ml_collector::clipboard_seq() != before {
                return true;
            }
        }
        false
    }

    pub fn fix_selection_or_word_layout(clip_ignore: &std::sync::atomic::AtomicU32) {
        use std::sync::atomic::Ordering;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_C, VK_CONTROL, VK_LEFT, VK_MENU, VK_SHIFT, VK_V,
        };

        // Отпускаем модификаторы горячей клавиши (Ctrl+Alt), чтобы не мешали SendInput.
        std::thread::sleep(std::time::Duration::from_millis(40));
        send_keys(&[(VK_MENU.0, true), (VK_CONTROL.0, true), (VK_SHIFT.0, true)]);
        std::thread::sleep(std::time::Duration::from_millis(20));

        let seq0 = ml_collector::clipboard_seq();
        // Пробуем скопировать выделенный текст (Ctrl+C).
        send_keys(&[
            (VK_CONTROL.0, false),
            (VK_C.0, false),
            (VK_C.0, true),
            (VK_CONTROL.0, true),
        ]);

        if !wait_clipboard_change(seq0) {
            // Ничего не выделено: выделяем последнее слово (Ctrl+Shift+Left) и копируем.
            let seq1 = ml_collector::clipboard_seq();
            send_keys(&[
                (VK_CONTROL.0, false),
                (VK_SHIFT.0, false),
                (VK_LEFT.0, false),
                (VK_LEFT.0, true),
                (VK_SHIFT.0, true),
                (VK_C.0, false),
                (VK_C.0, true),
                (VK_CONTROL.0, true),
            ]);
            if !wait_clipboard_change(seq1) {
                return;
            }
        }

        let Some(text) = ml_collector::get_clipboard_text() else { return };
        let (fixed, to_ru) = super::fix_keyboard_layout_with_target(&text);
        if fixed == text {
            return;
        }
        if let Some(seq) = ml_collector::set_clipboard_text(&fixed) {
            clip_ignore.store(seq, Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(20));
            send_keys(&[
                (VK_CONTROL.0, false),
                (VK_V.0, false),
                (VK_V.0, true),
                (VK_CONTROL.0, true),
            ]);
            switch_input_language(to_ru);
        }
    }

    fn switch_input_language(to_ru: bool) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, PostMessageW, WM_INPUTLANGCHANGEREQUEST,
        };

        #[link(name = "user32")]
        extern "system" {
            fn GetKeyboardLayoutList(n_buff: i32, lp_list: *mut isize) -> i32;
        }

        let target_lang: usize = if to_ru { 0x19 } else { 0x09 };
        let mut hkls = [0isize; 32];
        let count = unsafe { GetKeyboardLayoutList(hkls.len() as i32, hkls.as_mut_ptr()) };
        if count <= 0 {
            return;
        }
        let Some(&hkl) = hkls[..count as usize]
            .iter()
            .find(|&&h| ((h as usize) & 0x3FF) == target_lang)
        else {
            return;
        };
        let hwnd = unsafe { GetForegroundWindow() };
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
            }
        }
    }

    pub fn pick_paths(folders: bool) -> Result<Vec<String>, String> {
        use windows::Win32::Foundation::ERROR_CANCELLED;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM,
            FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        };

        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize(); }
                }
            }
        }

        let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let _guard = ComGuard(com_hr.is_ok());

        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
            let mut opts = dialog.GetOptions().map_err(|e| e.to_string())?;
            opts |= FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM;
            if folders {
                opts |= FOS_PICKFOLDERS;
            }
            dialog.SetOptions(opts).map_err(|e| e.to_string())?;

            if let Err(e) = dialog.Show(None) {
                if e.code() == ERROR_CANCELLED.to_hresult() {
                    return Ok(Vec::new());
                }
                return Err(e.to_string());
            }

            let results = dialog.GetResults().map_err(|e| e.to_string())?;
            let count = results.GetCount().map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let item = results.GetItemAt(i).map_err(|e| e.to_string())?;
                let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|e| e.to_string())?;
                let path = pwstr.to_string().map_err(|e| e.to_string());
                CoTaskMemFree(Some(pwstr.0.cast()));
                out.push(path?);
            }
            Ok(out)
        }
    }
}

const EN_LAYOUT: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~@#$^&";
const RU_LAYOUT: &str = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ\"№;:?";

pub fn fix_keyboard_layout_with_target(text: &str) -> (String, bool) {
    let mut en_count = 0usize;
    let mut ru_count = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            en_count += 1;
        } else if ('а'..='я').contains(&ch) || ('А'..='Я').contains(&ch) || ch == 'ё' || ch == 'Ё' {
            ru_count += 1;
        }
    }
    let to_ru = en_count >= ru_count;
    let (from, to): (Vec<char>, Vec<char>) = if to_ru {
        (EN_LAYOUT.chars().collect(), RU_LAYOUT.chars().collect())
    } else {
        (RU_LAYOUT.chars().collect(), EN_LAYOUT.chars().collect())
    };
    let converted = text
        .chars()
        .map(|ch| {
            from.iter()
                .position(|&c| c == ch)
                .and_then(|idx| to.get(idx).copied())
                .unwrap_or(ch)
        })
        .collect();
    (converted, to_ru)
}

#[cfg(test)]
pub fn fix_keyboard_layout(text: &str) -> String {
    fix_keyboard_layout_with_target(text).0
}

pub fn validate_http_url(raw: &str) -> Result<String, String> {
    let parsed = url::Url::parse(raw.trim()).map_err(|e| e.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http and https URLs are allowed".into());
    }
    Ok(parsed.to_string())
}

#[cfg(not(windows))]
mod win {
    pub fn reveal_in_explorer(_: &str) -> Result<(), String> { Err("Windows only".into()) }
    pub fn open_url(raw: &str) -> Result<(), String> {
        let _ = super::validate_http_url(raw)?;
        Err("Windows only".into())
    }
    pub fn fix_selection_or_word_layout(_: &std::sync::atomic::AtomicU32) {}
    pub fn pick_paths(_: bool) -> Result<Vec<String>, String> { Ok(Vec::new()) }
}

pub use win::{fix_selection_or_word_layout, open_url, pick_paths, reveal_in_explorer};
