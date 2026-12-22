//! Rank single edits by type and corpus frequency. A corpus is not a spelling authority.
use std::{collections::HashMap, sync::LazyLock};

static DICTIONARY: LazyLock<HashMap<&'static str, u32>> = LazyLock::new(|| {
    // Each line shares a Zipf score in hundredths. Borrow words from the executable.
    let mut index = HashMap::with_capacity(217000);
    for line in include_str!("../../keyboard-model/ru_zipf.txt").lines() {
        let (score, words) = line.split_once(' ').expect("missing Russian frequency bin");
        let score = score.parse::<u32>().expect("invalid Zipf score");
        index.extend(words.split_ascii_whitespace().map(|word| (word, score)));
    }
    index
});

pub(super) fn contains(word: &str) -> bool {
    DICTIONARY.contains_key(word)
        || (word.contains('ё') && DICTIONARY.contains_key(word.replace('ё', "е").as_str()))
}

fn missing_char(input: &str, full: &str) -> bool {
    if input.len() + 2 != full.len() {
        return false;
    }
    let mut chars = input.chars().peekable();
    for c in full.chars() {
        chars.next_if_eq(&c);
    }
    chars.next().is_none()
}

// Match only unique dictionary compounds, allowing one omission per component.
pub(super) fn compound(first: &str, last: &str) -> Option<&'static str> {
    if last.len() < 6 || contains(last) {
        return None;
    }
    static FORMS: LazyLock<Vec<(&str, &str, &str)>> = LazyLock::new(|| {
        include_str!("../../keyboard-model/ru_compounds.txt")
            .lines()
            .filter_map(|s| {
                let (a, b) = s.split_once('-')?;
                Some((s, a, b))
            })
            .collect()
    });
    let mut candidates = FORMS
        .iter()
        .filter(|(_, a, b)| (last == *b || missing_char(last, b)) && (first == *a || missing_char(first, a)));
    let result = candidates.next()?.0;
    candidates.next().is_none().then_some(result)
}

// In a burst with other errors, prefer a missing key if the surrounding
// letters stay intact and the next insertion is much less frequent.
pub(super) fn insertion(word: &str) -> Option<&'static str> {
    if !matches!(word.chars().count(), 2 | 5..=16) || contains(word) {
        return None;
    }
    let mut candidates = Vec::new();
    let mut buf = String::with_capacity(word.len() + 2);
    buf.push_str(word);
    for (i, _) in word.char_indices().skip(1) {
        for letter in ('а'..='я').chain(['ё']) {
            buf.insert(i, letter);
            if let Some((&form, &freq)) = DICTIONARY.get_key_value(buf.as_str()) {
                candidates.push((freq, form));
            }
            buf.remove(i);
        }
    }
    candidates.sort_unstable();
    candidates.dedup();
    let (freq, form) = candidates.pop()?;
    let threshold = if word.chars().count() == 2 { 600 } else { 360 };
    (freq >= threshold && candidates.last().is_none_or(|(other, _)| freq >= other + 100)).then_some(form)
}

// Same alphabet as tools/build_ru_model.py, with a boundary on each side.
pub(super) fn rarest_trigram(chars: &[char]) -> u8 {
    const COUNTS: &[u8; 34 * 34 * 34] = include_bytes!("../../keyboard-model/ru_trigrams.bin");
    let mut previous = 33;
    let mut rarest = u8::MAX;
    for (i, &ch) in chars.iter().chain([&' ']).enumerate() {
        let letter = match ch {
            'а'..='я' => ch as usize - 'а' as usize,
            'ё' => 32,
            ' ' => 33,
            _ => return u8::MAX,
        };
        let triple = previous * 34 + letter;
        if i > 0 {
            rarest = rarest.min(COUNTS[triple]);
        }
        previous = triple % (34 * 34);
    }
    rarest
}

fn likely_omission(word: &str, chars: &[char], entry: &str, freq: u32, lead: u32) -> bool {
    // Don't complete an unfinished prefix. Short inputs need a stronger lead.
    let (min_freq, min_lead) = match chars.len() {
        4 => (500, 140),
        5..=7 => (360, 50),
        _ => return false,
    };
    freq >= min_freq
        && lead >= min_lead
        && entry.starts_with(chars[0])
        && entry.ends_with(chars[chars.len() - 1])
        && !entry.starts_with(word)
        && missing_char(word, entry)
        && rarest_trigram(chars) <= 1
}

pub(super) const BINS: usize = 3 * 3 * 4 * 3 * 2;
const MODEL: &[u8; BINS] = include_bytes!("../../keyboard-model/ru_confidence.bin");

pub(super) fn best(word: &str) -> Option<(&'static str, bool)> {
    rank(word).map(|(entry, automatic, bin)| (entry, automatic || bin.is_some_and(|i| MODEL[i] != 0)))
}

// The offline trainer uses the same candidates and features as the desktop app.
pub(super) fn rank(word: &str) -> Option<(&'static str, bool, Option<usize>)> {
    let chars: Vec<_> = word.chars().collect();
    if !(4..=32).contains(&chars.len()) || contains(word) {
        return None;
    }
    let paired_initial = "бвгджз".chars().zip("пфктшс".chars()).find_map(|(a, b)| {
        if chars[0] == a {
            Some(b)
        } else if chars[0] == b {
            Some(a)
        } else {
            None
        }
    });
    let mut best = None;
    let mut highest = 0u32;
    let mut second = 0u32;
    let mut test = |candidate: &str, bonus: u32, transposed: bool| {
        let Some((&entry, &freq)) = DICTIONARY.get_key_value(candidate) else {
            return;
        };
        let score = freq + bonus;
        if score > highest {
            if !matches!(best, Some((s,_)) if s == entry) {
                second = highest;
            }
            highest = score;
            best = Some((entry, transposed));
        } else if !matches!(best, Some((s,_)) if s == entry) {
            second = second.max(score);
        }
    };
    let mut buf = String::with_capacity(word.len() + 2);
    for i in 0..=chars.len() {
        buf.clear();
        buf.extend(&chars[..i]);
        let start = buf.len();
        if i + 1 < chars.len() {
            buf.push(chars[i + 1]);
            buf.push(chars[i]);
            buf.extend(&chars[i + 2..]);
            test(&buf, 100, true);
            buf.truncate(start);
        }
        if i < chars.len() {
            buf.extend(&chars[i + 1..]);
            let repeated = i > 0 && chars[i - 1] == chars[i];
            test(&buf, if repeated { 90 } else { 15 }, false);
            buf.truncate(start);
        }
        for letter in ('а'..='я').chain(['ё']) {
            buf.push(letter);
            buf.extend(&chars[i..]);
            test(&buf, 10, false);
            buf.truncate(start);
            if i < chars.len() {
                buf.push(letter);
                buf.extend(&chars[i + 1..]);
                // Voiced and unvoiced consonants are often confused before another consonant.
                let bonus = if Some(letter) == paired_initial && i == 0 && chars.len() >= 6 {
                    170
                } else {
                    0
                };
                test(&buf, bonus, false);
                buf.truncate(start);
            }
        }
    }
    best.map(|(entry, swapped)| {
        // Scores are hundredths of a log10 frequency. Keep close alternatives manual.
        let freq = DICTIONARY[entry];
        let confident_swap = swapped && chars.len() >= 5 && highest >= second + 100;
        let clear_edit = chars.len() >= 6 && freq >= 360 && highest >= second + 160;
        let unique_long = chars.len() >= 8 && second == 0 && freq >= 300;
        let omitted = likely_omission(word, &chars, entry, freq, highest - second);
        let baseline = confident_swap || clear_edit || unique_long || omitted;
        let bin = if !baseline
            && chars.len() >= 5
            && freq >= 250
            && highest > second
            && entry.starts_with(chars[0])
            && entry.ends_with(chars[chars.len() - 1])
            && !entry.starts_with(word)
            && !word.starts_with(entry)
        {
            let length = [6, 8].partition_point(|&n| chars.len() >= n);
            let popularity = [320, 400].partition_point(|&n| freq >= n);
            let lead = [35, 80, 140].partition_point(|&n| highest - second >= n);
            let edit = match entry.len().cmp(&word.len()) {
                std::cmp::Ordering::Less => 0,
                std::cmp::Ordering::Equal => 1,
                std::cmp::Ordering::Greater => 2,
            };
            let rare = usize::from(rarest_trigram(&chars) <= 1);
            Some((((length * 3 + popularity) * 4 + lead) * 3 + edit) * 2 + rare)
        } else {
            None
        };
        (entry, baseline, bin)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_contains_only_russian_forms() {
        assert!(DICTIONARY.len() >= 200_000);
        assert!(DICTIONARY
            .keys()
            .all(|w| w.chars().all(|c| matches!(c, 'а'..='я' | 'ё'))));
        assert!(best("правиьность").unwrap().1);
    }

    #[test]
    fn omissions_require_unusual_triples_and_internal_gaps() {
        for (src, expected) in [
            ("мжно", "можно"),
            ("покжи", "покажи"),
            ("привт", "привет"),
            ("првет", "привет"),
        ] {
            assert_eq!(best(src), Some((expected, true)), "{src}");
        }
        for word in ["можн", "приве", "привит", "покои", "нужно", "показ"] {
            assert!(!best(word).is_some_and(|(_, auto)| auto), "{word}");
        }
    }

    #[test]
    fn compounds_use_dictionary_forms() {
        assert_eq!(compound("кому", "нибудь"), Some("кому-нибудь"));
        assert_eq!(compound("где", "нибуд"), Some("где-нибудь"));
        assert_eq!(compound("это", "слово"), None);
    }

    #[test]
    fn russian_typos_and_inflection() {
        for (src, dst) in [
            ("првиет", "привет"),
            ("приветт", "привет"),
            ("клавиатра", "клавиатура"),
            ("проврека", "проверка"),
            ("програмимрование", "программирование"),
            ("правиьность", "правильность"),
            ("здраствуй", "здравствуй"),
        ] {
            assert_eq!(best(src).map(|p| p.0), Some(dst), "{src}");
        }
        assert!(best("првиет").unwrap().1);
        for word in ["русском", "сегодня", "проверить", "ещё", "программы", "привет"]
        {
            assert!(contains(word), "{word}");
            assert!(best(word).is_none());
        }
    }
}
