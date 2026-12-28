use super::{rerank::contextual_choice, Settings};
use crate::sys_tools::win::fix_keyboard_layout_with_target;

use std::sync::LazyLock;

// Protect real English words from automatic layout conversion.
fn is_english(word: &str) -> bool {
    static INDEX: LazyLock<std::collections::HashSet<&'static str>> =
        LazyLock::new(|| super::russian::en_words().lines().collect());
    // CTR is a common metric, but the same keys spell the Russian abbreviation "сек".
    word.trim_end_matches([',', '.', ';']) == "ctr" || INDEX.contains(word)
}

pub(super) struct Suggestion {
    pub text: String,
    pub language: Option<bool>,
    pub automatic: bool,
}

pub(super) const SPACES: [char; 3] = [' ', '\u{a0}', '\u{202f}'];

// Keep complete unchanged tokens outside the selection. Offsets are UTF-8 bytes.
pub(super) fn unchanged_edges(before: &str, after: &str) -> (usize, usize) {
    let prefix = before.split_inclusive(SPACES)
        .zip(after.split_inclusive(SPACES))
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum::<usize>();
    let suffix = before[prefix..].split_inclusive(SPACES).rev()
        .zip(after[prefix..].split_inclusive(SPACES).rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum::<usize>();
    if prefix + suffix >= before.len().min(after.len()) {
        (0, 0)
    } else {
        (prefix, suffix)
    }
}
const EN_RU_PUNCT: &str = "[];',.`{}:\"<>~";

// A punctuation key may finish a Russian word. Keep the whole key sequence
// when stripping it would only match a rare word and the ending is plausible.
fn layout_match(source: &str, decoded: &str) -> bool {
    use super::russian::{contains, frequency, rarest_trigram};
    if contains(decoded) {
        return true;
    }
    let Some(stem) = source.strip_suffix(|c| EN_RU_PUNCT.contains(c)) else {
        return false;
    };
    if stem.len() < 3 || is_english(stem) {
        return false;
    }
    let mut letters = decoded.chars();
    letters.next_back();
    matches!(frequency(letters.as_str()), 1..=299)
        && rarest_trigram(&decoded.chars().collect::<Vec<_>>()) >= 2
}

fn is_en_ru_layout_word(word: &str) -> bool {
    let mut has_alpha = false;
    for c in word.chars() {
        if c.is_ascii_alphabetic() {
            has_alpha = true;
        } else if !EN_RU_PUNCT.contains(c) {
            return false;
        }
    }
    if !has_alpha {
        return false;
    }
    let lower = word.to_ascii_lowercase();
    if lower.len() > 1 && is_english(&lower) {
        return false;
    }
    let decoded = fix_keyboard_layout_with_target(word).0.to_lowercase();
    decoded.chars().all(|c| matches!(c, 'а'..='я' | 'ё')) && layout_match(&lower, &decoded)
}

// An isolated "yt" is ambiguous. Include short words only next to a
// confidently decoded word, stopping at real English or unrelated text.
fn layout_span(text: &str) -> Option<&str> {
    let mut end = text.len();
    let mut strong = 0;
    let mut unknown = false;
    let mut accepted = None;
    let mut count = 0;
    while end > 0 && count < 12 {
        let token = text[..end].split_whitespace().next_back()?;
        if !text[..end].ends_with(token) {
            break;
        }
        let lower = token.to_ascii_lowercase();
        if !lower
            .chars()
            .all(|c| c.is_ascii_lowercase() || EN_RU_PUNCT.contains(c))
            || (lower.len() > 1 && is_english(&lower))
        {
            break;
        }
        let decoded = fix_keyboard_layout_with_target(&lower).0.to_lowercase();
        if layout_match(&lower, &decoded) {
            strong += usize::from(
                token.len() >= 5
                    || (token.len() >= 4 && token.chars().any(|c| EN_RU_PUNCT.contains(c))),
            );
        } else if !unknown
            && token.len() >= 6
            && lower.bytes().all(|c| c.is_ascii_lowercase())
            && super::russian::rarest_trigram(&decoded.chars().collect::<Vec<_>>()) >= 2
        {
            unknown = true;
        } else {
            break;
        }
        count += 1;
        let start = end - token.len();
        if count > 1 && strong >= if unknown { 2 } else { 1 } {
            accepted = Some(&text[start..]);
        }
        end = text[..start].trim_end_matches(SPACES).len();
        if end == start {
            break;
        }
    }
    accepted
}

pub(super) fn suffix(context: &str) -> Option<&str> {
    let base = context.trim_end_matches(SPACES);
    let trimmed = if base
        .split_whitespace()
        .next_back()
        .is_some_and(is_en_ru_layout_word)
    {
        base
    } else {
        base.trim_end_matches(['!', '?', '.'])
    };
    let word = layout_span(trimmed).or_else(|| trimmed.split_whitespace().next_back())?;
    if !trimmed.ends_with(word) {
        return None;
    }
    Some(&context[trimmed.len() - word.len()..])
}

fn russian_token(token: &str) -> bool {
    let core = token.trim_end_matches(['.', '!', '?', ',', ':', ';']);
    !core.is_empty()
        && core
            .chars()
            .all(|c| matches!(c, 'а'..='я' | 'ё' | 'А'..='Я' | 'Ё' | '-'))
}

// A burst may contain an adaptive Russian phrase bounded by sentence/line breaks.
pub(super) fn automatic_suffix(context: &str, cropped: bool) -> Option<&str> {
    let trimmed_end = context.trim_end_matches(SPACES).len();
    let mut end = trimmed_end;
    let mut start = end;
    let mut has_russian = false;
    while end > 0 {
        let Some(token) = context[..end].split_whitespace().next_back() else {
            break;
        };
        if !context[..end].ends_with(token) || (cropped && token.len() == end) {
            break;
        }
        let is_layout = token.len() >= 2 && is_en_ru_layout_word(token);
        if start < trimmed_end && token.ends_with(['.', '!', '?']) && !is_layout {
            break;
        }
        if russian_token(token) {
            has_russian = true;
        } else if !is_layout {
            break;
        }
        start = end - token.len();
        end = context[..start].trim_end_matches(SPACES).len();
        if end == start || context[end..start].chars().any(|c| !SPACES.contains(&c)) {
            break;
        }
    }
    if has_russian && start < trimmed_end {
        let prefix = context[..start].trim_end_matches(SPACES);
        if let Some(span) = layout_span(prefix) {
            if !cropped || span.len() < prefix.len() {
                start = prefix.len() - span.len();
            }
        }
        Some(&context[start..])
    } else {
        suffix(context)
    }
}

fn title(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase())
}

fn caps(word: &str) -> Option<String> {
    let mut chars = word.chars();
    (word.chars().count() >= 4 && chars.next()?.is_lowercase() && chars.all(char::is_uppercase))
        .then(|| title(word))
}

fn russian_phrase(cfg: &Settings, text: &str, pending_tail: bool) -> Option<Suggestion> {
    let mut output = String::with_capacity(text.len());
    let mut tokens = text.split_inclusive(SPACES).peekable();
    let mut parts = Vec::new();
    let mut noisy = false;
    while let Some(part) = tokens.next() {
        let token = part.trim_end_matches(SPACES);
        if ml_core::privacy::looks_like_secret(token) {
            return None;
        }
        let lower = token.to_lowercase();
        if cfg.spelling && (token == lower || token == title(token)) {
            if let Some(next) = tokens.peek() {
                let tail = next
                    .trim_end_matches(SPACES)
                    .trim_end_matches(['.', '!', '?', ',', ':', ';']);
                if let Some(form) = super::russian::compound(&lower, tail) {
                    let fixed = if lower == token {
                        form.to_owned()
                    } else {
                        title(form)
                    };
                    parts.push((token, &next[tail.len()..], Some(fixed)));
                    tokens.next();
                    noisy = true;
                    continue;
                }
                if (!pending_tail || next.len() > tail.len())
                    && tail.chars().all(|c| matches!(c, 'а'..='я' | 'ё'))
                {
                    if let Some(form) = super::russian::repair_space(&lower, tail) {
                        let fixed = if lower == token { form } else { title(&form) };
                        parts.push((token, &next[tail.len()..], Some(fixed)));
                        tokens.next();
                        noisy = true;
                        continue;
                    }
                }
            }
        }
        if token.len() >= 2 && is_en_ru_layout_word(token) && !is_excluded(cfg, token) {
            let (decoded, _) = fix_keyboard_layout_with_target(token);
            if !is_excluded(cfg, &decoded) {
                noisy = true;
                parts.push((token, &part[token.len()..], Some(decoded)));
                continue;
            }
        }
        let fixed = suggest(cfg, token)
            .filter(|s| s.automatic && s.language.is_none())
            .map(|s| s.text);
        noisy |= fixed.is_some();
        parts.push((token, &part[token.len()..], fixed));
    }
    let mut resolved: Vec<(String, &str, bool)> = Vec::with_capacity(parts.len());
    for (token, space, fixed) in parts {
        let mut value = fixed;
        if cfg.spelling && noisy && value.is_none() && !space.is_empty() {
            let lower = token.to_lowercase();
            if token == lower || token == title(token) {
                if let Some(form) = super::russian::insertion(&lower) {
                    value = Some(if lower == token {
                        form.to_owned()
                    } else {
                        title(form)
                    });
                }
            }
        }
        let unresolved = value.is_none();
        resolved.push((value.unwrap_or_else(|| token.to_owned()), space, unresolved));
    }
    if cfg.spelling && resolved.len() >= 2 {
        let mut clean_words: Vec<String> = resolved
            .iter()
            .map(|(w, _, _)| {
                w.trim_end_matches(['.', '!', '?', ',', ':', ';'])
                    .to_lowercase()
            })
            .collect();
        for i in 0..resolved.len() {
            if !resolved[i].2 {
                continue;
            }
            let stem_len = resolved[i]
                .0
                .trim_end_matches(['.', '!', '?', ',', ':', ';'])
                .len();
            let (stem, punct) = resolved[i].0.split_at(stem_len);
            let lower = stem.to_lowercase();
            if stem != lower && stem != title(stem) {
                continue;
            }
            // Bound transformer work to the same window as the spelling benchmark.
            let start = i.saturating_sub(5);
            let end = (i + 6).min(clean_words.len());
            let word_refs: Vec<&str> = clean_words[start..end].iter().map(String::as_str).collect();
            if let Some(chosen) = contextual_choice(&word_refs, i - start).filter(|s| !is_excluded(cfg, s)) {
                let mut replaced = if lower == stem {
                    chosen.to_owned()
                } else {
                    title(chosen)
                };
                replaced.push_str(punct);
                resolved[i].0 = replaced;
                clean_words[i] = chosen.to_owned();
            }
        }
    }
    for (word, space, _) in resolved {
        output.push_str(&word);
        output.push_str(space);
    }
    (output != text).then_some(Suggestion {
        text: output,
        language: None,
        automatic: true,
    })
}

fn is_excluded(cfg: &Settings, word: &str) -> bool {
    let lower = word.to_lowercase();
    cfg.exceptions
        .split(|c: char| c.is_whitespace() || c == ',')
        .any(|x| x.to_lowercase() == lower)
}

fn try_layout_plus_typo(cfg: &Settings, word: &str) -> Option<Suggestion> {
    if !cfg.spelling
        || word.contains(char::is_whitespace)
        || word.chars().count() < 5
        || is_excluded(cfg, word)
    {
        return None;
    }
    let mut has_alpha = false;
    let mut pure_ascii = true;
    for c in word.chars() {
        if c.is_ascii_alphabetic() {
            has_alpha = true;
        } else if EN_RU_PUNCT.contains(c) {
            pure_ascii = false;
        } else {
            return None;
        }
    }
    if !has_alpha {
        return None;
    }
    let lower_en = word.to_ascii_lowercase();
    if pure_ascii && (is_english(&lower_en) || system_check(&lower_en, false).0 == Some(true)) {
        return None;
    }
    let (decoded, _) = fix_keyboard_layout_with_target(word);
    let decoded_lower = decoded.to_lowercase();
    if !decoded_lower.chars().all(|c| matches!(c, 'а'..='я' | 'ё'))
        || super::russian::contains(&decoded_lower)
        || system_check(&decoded_lower, true).0 == Some(true)
    {
        return None;
    }
    let (fixed, auto) = super::rerank::lexical(&decoded_lower)?;
    let no_en_vowels = !lower_en.chars().any(|c| "aeiouy".contains(c));
    if !auto && pure_ascii && !no_en_vowels {
        return None;
    }
    if is_excluded(cfg, fixed) {
        return None;
    }
    let text = if decoded != decoded_lower && decoded == title(&decoded) {
        title(fixed)
    } else {
        fixed.to_owned()
    };
    Some(Suggestion {
        text,
        language: Some(true),
        automatic: true,
    })
}

pub(super) fn suggest(cfg: &Settings, word: &str) -> Option<Suggestion> {
    suggest_live(cfg, word, false)
}

pub(super) fn suggest_live(cfg: &Settings, word: &str, pending_tail: bool) -> Option<Suggestion> {
    if word.is_empty() || word.len() > 768 {
        return None;
    }
    if !word.contains(char::is_whitespace)
        && word.chars().count() >= 4
        && is_en_ru_layout_word(word)
        && !is_excluded(cfg, word)
    {
        let (fixed, _) = fix_keyboard_layout_with_target(word);
        if !is_excluded(cfg, &fixed) {
            return Some(Suggestion {
                text: fixed,
                language: Some(true),
                automatic: true,
            });
        }
    }
    // Recheck the layout after removing each mark: the previous one may be a letter.
    let mut body = word.trim_start_matches(['«', '“', '(']);
    while let Some(shorter) = body.strip_suffix(['.', ',', '!', '?', ':', ';', '»', '”', ')']) {
        if body != word && body.len() >= 4 && is_en_ru_layout_word(body) {
            break;
        }
        body = shorter;
    }
    let keep_trailing_dot = word.contains(char::is_whitespace)
        && word
            .split_whitespace()
            .next_back()
            .is_some_and(is_en_ru_layout_word);
    if body != word && !body.is_empty() && !keep_trailing_dot {
        let start = word.find(body)?;
        let mut result = suggest(cfg, body)?;
        result.text = format!("{}{}{}", &word[..start], result.text, &word[start + body.len()..]);
        return Some(result);
    }
    if word.contains(char::is_whitespace) {
        if word.split_whitespace().any(|token| is_excluded(cfg, token)) {
            return None;
        }
        if word.chars().all(|c| !c.is_whitespace() || SPACES.contains(&c))
            && word.split_whitespace().any(russian_token)
            && word
                .split_whitespace()
                .all(|t| russian_token(t) || (t.len() >= 2 && is_en_ru_layout_word(t)))
        {
            return russian_phrase(cfg, word, pending_tail);
        }
        if let Some(index) = word.find(|c: char| matches!(c, 'а'..='я'|'А'..='Я'|'ё'|'Ё')) {
            let prefix = word[..index].trim_end_matches(SPACES);
            let tail = &word[index..];
            if prefix.is_empty()
                || prefix.len() == index
                || layout_span(prefix)? != prefix
                || !tail.split_whitespace().all(russian_token)
                || word.chars().any(|c| c.is_whitespace() && !SPACES.contains(&c))
            {
                return None;
            }
            let mut text = fix_keyboard_layout_with_target(prefix).0;
            text.push_str(&word[prefix.len()..index]);
            let fixed = russian_phrase(cfg, tail, pending_tail);
            text.push_str(fixed.as_ref().map_or(tail, |s| s.text.as_str()));
            return Some(Suggestion {
                text,
                language: None,
                automatic: true,
            });
        }
        if layout_span(word)? != word {
            return None;
        }
        return Some(Suggestion {
            text: fix_keyboard_layout_with_target(word).0,
            language: Some(true),
            automatic: true,
        });
    }
    let lower = word.to_lowercase();
    let excluded = |s: &str| is_excluded(cfg, s);
    if excluded(&lower) {
        return None;
    }
    let replace = |text, language, automatic| {
        Some(Suggestion {
            text,
            language,
            automatic,
        })
    };
    for line in cfg.snippets.lines() {
        if let Some((key, value)) = line.trim().split_once('=') {
            if key == word && value.trim() != word {
                return replace(value.trim().to_owned(), None, true);
            }
        }
    }
    let ru = lower.chars().all(|c| matches!(c, 'а'..='я' | 'ё'));
    if !ru && !lower.chars().all(|c| c.is_ascii_lowercase()) {
        return try_layout_plus_typo(cfg, word);
    }
    if cfg.caps {
        if let Some(fixed) = caps(word) {
            return replace(fixed, None, true);
        }
    }
    if lower.chars().count() < 3 || (word != lower && word != title(word)) {
        return None;
    }
    let (other, target) = fix_keyboard_layout_with_target(&lower);
    let case = |s: String| if word != lower { title(&s) } else { s };
    if (ru && super::russian::contains(&lower)) || (!ru && is_english(&lower)) {
        return None;
    }
    if ((ru && is_english(&other)) || (!ru && super::russian::contains(&other))) && !excluded(&other) {
        return replace(case(other), Some(target), true);
    }
    if !cfg.spelling || lower.chars().count() < 4 {
        return None;
    }
    let (valid, candidate) = system_check(&lower, ru);
    if valid == Some(true) {
        return None;
    }
    if !excluded(&other)
        && other.chars().all(char::is_alphabetic)
        && system_check(&other, !ru).0 == Some(true)
    {
        return replace(case(other), Some(target), valid == Some(false));
    }
    if ru {
        if let Some((s, auto)) = super::rerank::spelling(&lower) {
            if excluded(&s) || s.split_whitespace().any(excluded) {
                return None;
            }
            return replace(case(s), None, auto);
        }
    }
    // Only Russian spelling is corrected. Latin input is checked for wrong layout above.
    if !ru {
        return try_layout_plus_typo(cfg, word);
    }
    let fixed = candidate?;
    if fixed == lower || excluded(&fixed) || !fixed.chars().all(char::is_alphabetic) {
        return None;
    }
    replace(case(fixed), None, false)
}

#[cfg(not(windows))]
fn system_check(_: &str, _: bool) -> (Option<bool>, Option<String>) {
    (None, None)
}

#[cfg(windows)]
type Checkers = [Option<windows::Win32::Globalization::ISpellChecker>; 2];

#[cfg(windows)]
thread_local! {
    static CHECKERS: std::cell::RefCell<Option<Checkers>> = const { std::cell::RefCell::new(None) };
}

// Release spell checkers before Windows unloads their COM server at thread exit.
// Only the long-running worker needs to cache them between corrections.
#[cfg(windows)]
pub(super) fn with_spell_cache<T>(run: impl FnOnce() -> T) -> T {
    use windows::core::w;
    use windows::Win32::Globalization::{ISpellCheckerFactory, SpellCheckerFactory};
    use windows::Win32::System::Com::*;
    if CHECKERS.with_borrow(Option::is_some) {
        return run();
    }
    struct Scope(bool);
    impl Drop for Scope {
        fn drop(&mut self) {
            CHECKERS.take();
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _scope = Scope(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
    let items = unsafe {
        let factory: Option<ISpellCheckerFactory> =
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok();
        [w!("en-US"), w!("ru-RU")].map(|lang| factory.as_ref()?.CreateSpellChecker(lang).ok())
    };
    CHECKERS.set(Some(items));
    run()
}

#[cfg(windows)]
fn system_check(word: &str, ru: bool) -> (Option<bool>, Option<String>) {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::System::Com::CoTaskMemFree;
    with_spell_cache(|| {
        CHECKERS.with_borrow(|items| unsafe {
            let checker = items.as_ref()?[ru as usize].as_ref()?;
            let word = HSTRING::from(word);
            let mut error = None;
            checker.Check(&word).ok()?.Next(&mut error).ok().ok()?;
            if error.is_none() {
                return Some((Some(true), None));
            }
            let mut out = [PWSTR::null()];
            if let Ok(list) = checker.Suggest(&word) {
                let _ = list.Next(&mut out, None);
            }
            let suggestion = if !out[0].is_null() {
                let s = out[0].to_string().ok();
                CoTaskMemFree(Some(out[0].0.cast()));
                s
            } else {
                None
            };
            Some((Some(false), suggestion))
        })
        .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn russian_burst_boundaries() {
        let cfg = Settings::default();
        for word in [
            "чо",
            "ме",
            "я чо то думаю",
            "это ме еще",
            "покажи ме",
            "покажи мне еще",
        ] {
            assert!(suggest(&cfg, word).is_none(), "{word}");
        }
        assert_eq!(automatic_suffix("пкажи\nкак дела", false), Some("как дела"));
        assert_eq!(automatic_suffix("кажи как дела", true), Some("как дела"));
        assert_eq!(
            automatic_suffix("https://test.ru пкажи еще", false),
            Some("пкажи еще")
        );
        assert_eq!(
            suggest(&cfg, "Пкажи\u{a0}чо нибуд еще").unwrap().text,
            "Покажи\u{a0}что-нибудь еще"
        );
    }
    #[test]
    fn conservative_layout_and_case() {
        let mut cfg = Settings::default();
        for (src, dst) in [
            ("Ghbdtn", "Привет"),
            ("руддщ", "hello"),
            ("пРИВЕТ", "Привет"),
            ("hELLO", "Hello"),
        ] {
            assert_eq!(suggest(&cfg, src).unwrap().text, dst);
        }
        for word in [
            "github",
            "API",
            "iPhone",
            "ПРИВЕТ",
            "https://ghbdtn",
            "test_10",
            "abcЯ",
            "a@b.ru",
        ] {
            assert!(suggest(&cfg, word).is_none());
        }
        cfg.exceptions = "GHBDTN".into();
        assert!(suggest(&cfg, "ghbdtn").is_none());
        cfg.snippets = "brb=be right back".into();
        assert_eq!(suggest(&cfg, "brb").unwrap().text, "be right back");
    }
    #[test]
    fn russian_corrections_and_opt_out() {
        let mut cfg = Settings::default();
        for (src, dst) in [
            ("Првиет", "Привет"),
            ("Првиет!", "Привет!"),
            ("rjvgm.nth", "компьютер"),
            ("Спосибо", "Спасибо"),
            ("пожалуста", "пожалуйста"),
            ("правиьность", "правильность"),
            ("зделать", "сделать"),
            ("ghjdthrf", "проверка"),
            ("hf,jnf.", "работаю"),
            ("pyf.", "знаю"),
            ("levf.", "думаю"),
            ("ltkf.", "делаю"),
            (":bpym", "Жизнь"),
            ("<eltn", "Будет"),
            ("z pyf.", "я знаю"),
            ("на стак", "нас так"),
            ("се годня", "сегодня"),
            ("мыв се", "мы все"),
            ("услджкнить", "усложнить"),
            ("препиняиния", "препинания"),
            ("запусить", "запустить"),
            ("gbdtn", "привет"),
            ("Gbdtn", "Привет"),
            ("hf,jftn", "работает"),
            ("ctujyz", "сегодня"),
        ] {
            assert_eq!(suggest(&cfg, src).map(|s| s.text), Some(dst.to_string()), "{src}");
        }
        assert!(suggest(&cfg, "на стол").is_none());
        for word in ["github", "hello", "python", "world", "config"] {
            assert!(suggest(&cfg, word).is_none(), "{word}");
        }
        assert_eq!(suffix("hf,jnf."), Some("hf,jnf."));
        assert_eq!(suffix("z pyf."), Some("z pyf."));
        assert_eq!(
            suggest(&cfg, "d fynbuhfdbnb gjxtve nj yt hf,jnftn b")
                .map(|s| s.text),
            Some("в антигравити почему то не работает и".to_string())
        );
        for word in ["hello.", "world."] {
            assert!(suggest(&cfg, word).is_none(), "{word}");
        }
        cfg.spelling = false;
        assert!(suggest(&cfg, "првиет").is_none());
        cfg.caps = false;
        assert!(suggest(&cfg, "пРИВЕТ").is_none());
    }

    #[test]
    #[ignore = "requires local RUSpellRU corpus"]
    fn spelling_holdout() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tools/checkpoints/benchmarks/sage/data/example_data/RUSpellRU");
        let read = |file| std::fs::read_to_string(dir.join(file)).unwrap().to_lowercase();
        let src = read("sources.txt");
        let gold = read("corrections.txt");
        let mut good = 0;
        let mut bad = 0;
        for (a, b) in src.lines().zip(gold.lines()) {
            let words: Vec<_> = a.split_whitespace().collect();
            if words.len() != b.split_whitespace().count() { continue; }
            for (i, (&s, g)) in words.iter().zip(b.split_whitespace()).enumerate() {
                let ru = |c: char| matches!(c, 'а'..='я'|'ё');
                if s == g || !s.chars().all(ru) || !g.chars().all(ru)
                    || !(4..=24).contains(&s.chars().count()) || super::super::russian::contains(s)
                    || matches!(super::super::rerank::lexical(s), Some((_, true))) { continue; }
                if let Some(choice) = contextual_choice(&words, i) {
                    if choice == g { good += 1; } else { bad += 1; }
                }
            }
        }
        println!("ML_SPELLING {good} {bad}");
        assert!(good > 0);
    }

    #[test]
    fn corrects_multiple_errors_before_the_last_space() {
        let cfg = Settings::default();
        for src in ["так двай дообумчм", "так двай дообучим"] {
            assert_eq!(suggest(&cfg, src).map(|s| s.text).as_deref(), Some("так давай дообучим"));
        }
        assert!(suggest(&cfg, "так давай дообучим").is_none());
    }

    #[test]
    fn contextual_ai_disambiguation_and_commas() {
        let cfg = Settings::default();
        for (src, dst) in [
            ("он назвад цену", "он назвал цену"),
            ("сделал шаг назвад", "сделал шаг назад"),
            ("он пивет код на ноутбуке", "он пишет код на ноутбуке"),
        ] {
            assert_eq!(suggest(&cfg, src).map(|s| s.text), Some(dst.to_string()), "{src}");
        }
        assert!(
            suggest(&cfg, "Когда перемещаешь блоки то они меняются местами").is_none(),
            "automatic comma insertion should stay disabled"
        );
        assert_eq!(suggest(&cfg, "rfr дела").map(|s| s.text), Some("как дела".to_string()));
        assert_eq!(
            suggest(&cfg, "пропускаектся").map(|s| s.text),
            Some("пропускается".to_string())
        );
        let burst = "rfr дела и что будем делать дальше иногда пропускаектся слова";
        let tail = automatic_suffix(burst, false).unwrap();
        assert_eq!(tail, burst);
        let fixed = suggest(&cfg, tail).unwrap().text;
        assert!(fixed.starts_with("как дела"), "{fixed}");
        assert!(fixed.contains("пропускается"), "{fixed}");

        let long_burst = "rfr дела и что мы будем делать дальше когда в большом предложении иногда пропускаектся разные слова";
        let long_tail = automatic_suffix(long_burst, false).unwrap();
        assert_eq!(long_tail, long_burst);
        let long_fixed = suggest(&cfg, long_tail).unwrap().text;
        assert!(long_fixed.starts_with("как дела"), "{long_fixed}");
        assert!(long_fixed.contains("пропускается"), "{long_fixed}");

        assert_eq!(
            suggest(&cfg, "иногда rfr пропускаектся слова").map(|s| s.text),
            Some("иногда как пропускается слова".to_string())
        );
        assert_eq!(
            automatic_suffix("Привет мир. rfr дела", false),
            Some("rfr дела")
        );
    }
}
