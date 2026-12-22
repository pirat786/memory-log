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
    use std::sync::LazyLock;
    static MAPS: LazyLock<[[char; 0x460]; 2]> = LazyLock::new(|| {
        let mut maps = [['\0'; 0x460]; 2];
        for (en, ru) in EN_LAYOUT.chars().zip(RU_LAYOUT.chars()) {
            maps[1][en as usize] = ru;
            if let Some(slot) = maps[0].get_mut(ru as usize) {
                *slot = en;
            }
        }
        maps
    });
    let map = &MAPS[to_ru as usize];
    let converted = text.chars().map(|ch| {
        if ch == '№' && !to_ru { return '#'; }
        map.get(ch as usize).copied().filter(|c| *c != '\0').unwrap_or(ch)
    }).collect();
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
    pub fn pick_paths(_: bool) -> Result<Vec<String>, String> { Ok(Vec::new()) }
}

pub use win::{open_url, pick_paths, reveal_in_explorer};
