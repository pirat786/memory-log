use crate::state::AppState;
use serde::Deserialize;
use std::path::Path;
use std::sync::{atomic::AtomicBool, Arc, Mutex};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

#[cfg(windows)]
mod desktop;
pub(crate) mod model;
#[cfg(windows)]
mod native_edit;
mod rerank;
mod russian;
#[cfg(windows)]
mod watch;
#[cfg(windows)]
pub(crate) use watch::input_time;
mod words;

#[derive(Deserialize)]
#[serde(default)]
pub struct Settings {
    caps: bool,
    spelling: bool,
    remember: bool,
    exceptions: String,
    snippets: String,
    shortcuts: [String; 4],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            caps: true,
            spelling: true,
            remember: false,
            exceptions: String::new(),
            snippets: String::new(),
            shortcuts: ["R", "Space", "ArrowUp", "ArrowDown"].map(String::from),
        }
    }
}

impl Settings {
    fn keys(&self) -> Result<Vec<Shortcut>, String> {
        let mut keys = Vec::new();
        for key in &self.shortcuts {
            if !(key.len() == 1 && key.as_bytes()[0].is_ascii_uppercase()
                || matches!(
                    key.as_str(),
                    "ArrowUp" | "ArrowDown" | "ArrowRight" | "ArrowLeft" | "Space"
                ))
            {
                return Err("Invalid shortcut".into());
            }
            let parsed = format!("Ctrl+Alt+{key}")
                .parse::<Shortcut>()
                .map_err(|e| e.to_string())?;
            if keys.contains(&parsed) {
                return Err("Duplicate shortcut".into());
            }
            keys.push(parsed);
        }
        Ok(keys)
    }

    fn validate(&self) -> Result<(), String> {
        self.keys()?;
        if self.exceptions.len() > 16384 || self.snippets.len() > 32768 {
            return Err("Settings too long".into());
        }
        for line in self.snippets.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let Some((key, value)) = line.split_once('=') else {
                return Err("Expected key=value".into());
            };
            if key.is_empty()
                || key.len() > 48
                || !key.chars().all(|c| c.is_alphanumeric() || c == '_')
                || value.trim().is_empty()
                || value.len() > 1024
                || value.chars().any(char::is_control)
            {
                return Err("Invalid snippet".into());
            }
        }
        Ok(())
    }
}

pub struct Typing {
    pub enabled: AtomicBool,
    settings: Settings,
    keys: Vec<Shortcut>,
    saving: Mutex<()>,
    busy: Mutex<()>,
}

impl Typing {
    pub fn load(path: &Path, enabled: bool) -> Self {
        let settings = std::fs::read(path.with_file_name("typing.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
            .filter(|s| s.validate().is_ok())
            .unwrap_or_default();
        Self {
            enabled: AtomicBool::new(enabled),
            keys: settings.keys().expect("validated shortcuts"),
            settings,
            saving: Mutex::new(()),
            busy: Mutex::new(()),
        }
    }

    pub fn action(&self, shortcut: &Shortcut) -> Option<usize> {
        self.keys.iter().position(|k| k == shortcut)
    }
}

#[tauri::command]
pub fn typing_license() -> &'static str {
    "Russian word frequency and morphology data: wordfreq (Apache-2.0 / CC-BY-SA-4.0) and OpenCorpora / pymorphy3 (CC-BY-SA-4.0).\nEnglish word list: SCOWL / words.txt.\nSpelling ranker: MultidomainGold, Martynov et al. (MIT), https://huggingface.co/datasets/ai-forever/spellcheck_benchmark\nAdditional pairs: melsmm/spell-correction-ru (Apache-2.0), https://huggingface.co/datasets/melsmm/spell-correction-ru"
}

pub fn toggle(app: &AppHandle, state: &Arc<AppState>, enabled: bool) -> Result<bool, String> {
    let _saving = state.typing.saving.try_lock().map_err(|_| "Busy")?;
    let key = state.typing.keys[0];
    let shortcuts = app.global_shortcut();
    let registered = shortcuts.is_registered(key);
    if enabled && !registered {
        shortcuts.register(key).map_err(|e| e.to_string())?;
    }
    if let Err(e) = state.set_layout_fix_enabled(enabled) {
        if enabled && !registered {
            let _ = shortcuts.unregister(key);
        }
        return Err(e);
    }
    if !enabled && registered {
        let _ = shortcuts.unregister(key);
    }
    #[cfg(windows)]
    watch::configure(state);
    Ok(enabled)
}

pub fn start(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    for key in state
        .typing
        .keys
        .iter()
        .skip(usize::from(!state.layout_fix_enabled()))
    {
        if let Err(e) = app.global_shortcut().register(*key) {
            crate::log::info(&format!("Shortcut registration failed: {e}"));
        }
    }
    #[cfg(windows)]
    watch::configure(&state);
}

pub fn manual(state: &Arc<AppState>) {
    #[cfg(windows)]
    desktop::manual(state.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn corrects_russian_edits_without_overwriting_ambiguous_words() {
        let cfg = Settings::default();
        for (src, dst) in [
            ("прожалуйста", "пожалуйста"),
            ("Прожалуйста ", "Пожалуйста "),
            ("Прожалуйста! ", "Пожалуйста! "),
            ("прожалуйста! ", "пожалуйста! "),
            ("пожалуйсто", "пожалуйста"),
            ("пожалуйта", "пожалуйста"),
            ("пажалуйста", "пожалуйста"),
            ("спосибо", "спасибо"),
            ("спасиба", "спасибо"),
            ("севодня", "сегодня"),
            ("сигодня", "сегодня"),
            ("извените", "извините"),
            ("здравствуйтее", "здравствуйте"),
            ("будующий", "будущий"),
            ("черезчур", "чересчур"),
            ("програмирование", "программирование"),
            ("превет", "привет"),
            ("неправельно", "неправильно"),
            ("провирка", "проверка"),
            ("привеет", "привет"),
            ("приветт", "привет"),
            ("правиьность", "правильность"),
        ] {
            assert_eq!(
                desktop::plan(&cfg, src, false).map(|s| s.text),
                Some(dst.to_owned()),
                "{src}"
            );
        }
        for word in [
            "пожалуйста",
            "программистт",
            "проверка",
            "привит",
            "Qwerty123!",
            "ПароЛь123! ",
            "Прожалуйста!",
            "GitHub",
            "hello",
        ] {
            assert!(desktop::plan(&cfg, word, false).is_none(), "{word}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn preserves_ctr_and_decodes_rutube_with_comma_key() {
        let cfg = Settings::default();
        for src in ["ctr ", "CTR ", "ctr, ", "мой ctr ", "проверка CTR. ", "hello, ", "world. "] {
            assert!(desktop::plan(&cfg, src, false).is_none(), "{src}");
        }
        for (src, expected) in [
            ("hene,", "рутуб"),
            ("hene, ", "рутуб "),
            ("Hene, ", "Рутуб "),
            ("открой hene, ", "открой рутуб "),
            (".ne, ", "ютуб "),
            ("k.,k. ", "люблю "),
            ("hene,! ", "рутуб! "),
            ("cgfcb,j, ", "спасибо, "),
            ("gjrf. ", "пока. "),
            ("ghbdtn, ", "привет, "),
        ] {
            assert_eq!(desktop::plan(&cfg, src, false).map(|p| p.text), Some(expected.into()), "{src}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn repeated_keys_double_slips_and_missing_spaces() {
        let mut cfg = Settings::default();
        for (src, expected) in [
            ("привввет ", "привет "),
            ("превте ", "привет "),
            ("спасссибо ", "спасибо "),
            #[cfg(not(feature = "rubert"))]
            ("Какдела? ", "Как дела? "),
            #[cfg(not(feature = "rubert"))]
            ("добрыйдень ", "добрый день "),
            #[cfg(not(feature = "rubert"))]
            ("потомучто ", "потому что "),
        ] {
            assert_eq!(desktop::plan(&cfg, src, false).map(|p| p.text), Some(expected.into()), "{src}");
        }
        for src in ["сегодня ", "самолёт ", "программист ", "при этом ", "рутуб ", "ооочень ", "классссс "] {
            assert!(desktop::plan(&cfg, src, false).is_none(), "{src}");
        }
        cfg.spelling = false;
        assert!(desktop::plan(&cfg, "какдела ", false).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn corrects_chat_and_native_text() {
        let cfg = Settings::default();
        for word in ["ghbdtn", "ghbdtn "] {
            assert_eq!(
                desktop::plan(&cfg, word, false).unwrap().text,
                word.replace("ghbdtn", "привет")
            );
        }
        for manual in [false, true] {
            let phrase = "ghbdtn yt hf,jnftn";
            let suffix = words::suffix("Тест ghbdtn yt hf,jnftn").unwrap();
            assert_eq!(suffix, phrase);
            assert_eq!(
                desktop::plan(&cfg, suffix, manual).unwrap().text,
                "привет не работает"
            );
        }
        assert_eq!(words::suffix("hello yt hf,jnftn "), Some("yt hf,jnftn "));
        assert_eq!(words::suffix("hello world"), Some("world"));
        assert!(desktop::plan(&cfg, "пРИВЕТ ", false).unwrap().automatic);
        assert!(desktop::plan(&cfg, "https://example.com ", false).is_none());
        assert_eq!(
            desktop::plan(&cfg, "Ghbdtn rfr ltkf", true).unwrap().text,
            "Привет как дела"
        );
        assert_eq!(
            desktop::plan(&cfg, "hf,jnf.", false).unwrap().text,
            "работаю"
        );
        assert_eq!(
            desktop::plan(&cfg, "d fynbuhfdbnb gjxtve nj yt hf,jnftn b", false)
                .unwrap()
                .text,
            "в антигравити почему то не работает и"
        );
        assert!(desktop::plan(&cfg, "hello.", false).is_none());
    }

    #[test]
    fn validates_shortcuts_and_snippets() {
        let mut cfg = Settings::default();
        assert!(cfg.validate().is_ok());
        cfg.shortcuts[0] = cfg.shortcuts[1].clone();
        assert!(cfg.validate().is_err());
        cfg.shortcuts[0] = "A".into();
        cfg.snippets = "спс=Спасибо большое!".into();
        assert!(cfg.validate().is_ok());
        cfg.snippets = "bad".into();
        assert!(cfg.validate().is_err());
    }
}
