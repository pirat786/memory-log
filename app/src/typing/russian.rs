// Rank single edits, keyboard-adjacent/orthographic typos, 2-edit long words, and space shifts.
use super::model::{decode, ModelData};
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

static MODEL_DATA: OnceLock<ModelData> = OnceLock::new();

#[allow(dead_code)]
pub fn set_model(data: ModelData) {
    let _ = MODEL_DATA.set(data);
}

fn model() -> &'static ModelData {
    MODEL_DATA.get_or_init(|| {
        decode(include_bytes!("../../keyboard-model/ru_model.mlm"))
            .expect("invalid embedded keyboard model")
    })
}

pub(super) fn en_words() -> &'static str {
    &model().en_words
}

#[cfg(test)]
pub(super) fn ru_zipf() -> &'static str {
    &model().ru_zipf
}

static DICTIONARY: LazyLock<HashMap<&'static str, u32>> = LazyLock::new(|| {
    // Each line shares a Zipf score in hundredths. Borrow words from the decoded model.
    let mut index = HashMap::with_capacity(217000);
    for line in model().ru_zipf.lines() {
        let (score, words) = line.split_once(' ').expect("missing Russian frequency bin");
        let score = score.parse::<u32>().expect("invalid Zipf score");
        index.extend(words.split_ascii_whitespace().map(|word| (word, score)));
    }
    index
});

fn key_pos(ch: char) -> Option<(i8, i8)> {
    const ROWS: [&str; 3] = [
        "йцукенгшщзхъ",
        "фывапролджэ",
        "ячсмитьбю",
    ];
    if ch == 'ё' {
        return Some((0, -2));
    }
    for (r, row) in ROWS.iter().enumerate() {
        if let Some(c) = row.chars().position(|k| k == ch) {
            return Some((r as i8, (c as i8) * 2 + r as i8));
        }
    }
    None
}

pub(super) fn is_adjacent(a: char, b: char) -> bool {
    a != b
        && matches!(
            (key_pos(a), key_pos(b)),
            (Some((r1, c1)), Some((r2, c2))) if r1.abs_diff(r2) <= 1 && c1.abs_diff(c2) <= 2
        )
}

#[allow(dead_code)]
pub fn adjacent_letters(ch: char) -> Vec<char> {
    ('а'..='я')
        .chain(['ё'])
        .filter(|&c| is_adjacent(ch, c))
        .collect()
}

pub fn is_orthographic_pair(a: char, b: char) -> bool {
    matches!(
        (a, b),
        ('о', 'а')
            | ('а', 'о')
            | ('е', 'и')
            | ('и', 'е')
            | ('е', 'я')
            | ('я', 'е')
            | ('и', 'я')
            | ('я', 'и')
            | ('з', 'с')
            | ('с', 'з')
            | ('д', 'т')
            | ('т', 'д')
            | ('б', 'п')
            | ('п', 'б')
            | ('в', 'ф')
            | ('ф', 'в')
            | ('г', 'к')
            | ('к', 'г')
            | ('ж', 'ш')
            | ('ш', 'ж')
            | ('г', 'в')
            | ('в', 'г')
    )
}

static DERIVED: LazyLock<std::collections::HashSet<&'static str>> =
    LazyLock::new(|| model().ru_derived.lines().collect());

pub(super) fn frequency(word: &str) -> u32 {
    DICTIONARY.get(word).copied().unwrap_or_default()
}

pub(super) fn contains(word: &str) -> bool {
    DICTIONARY.contains_key(word)
        || DERIVED.contains(word)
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
    static FORMS: LazyLock<Vec<(&'static str, &'static str, &'static str)>> = LazyLock::new(|| {
        model()
            .ru_compounds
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

// Repair a misplaced space between two Russian tokens without touching valid pairs.
#[allow(dead_code)]
pub fn repair_space(first: &str, second: &str) -> Option<String> {
    if first.is_empty() || second.is_empty() || (contains(first) && contains(second)) {
        return None;
    }
    let mut best: Option<(u32, String)> = None;
    let mut consider = |score: u32, text: String| {
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, text));
        }
    };
    let merged = format!("{first}{second}");
    if merged.chars().count() >= 5 {
        if let Some(&freq) = DICTIONARY.get(merged.as_str()) {
            if freq >= 420 {
                consider(freq + 100, merged);
            }
        }
    }
    if second.chars().count() >= 3 {
        let ch = second.chars().next()?;
        let a = format!("{first}{ch}");
        let b = &second[ch.len_utf8()..];
        if a.chars().count() >= 2 {
            if let (Some(&f1), Some(&f2)) = (DICTIONARY.get(a.as_str()), DICTIONARY.get(b)) {
                if f1 >= 350 && f2 >= 350 && f1 + f2 >= 900 {
                    consider(f1 + f2, format!("{a} {b}"));
                }
            }
        }
    }
    if first.chars().count() >= 3 {
        let ch = first.chars().next_back()?;
        let a = &first[..first.len() - ch.len_utf8()];
        let b = format!("{ch}{second}");
        if b.chars().count() >= 2 {
            if let (Some(&f1), Some(&f2)) = (DICTIONARY.get(a), DICTIONARY.get(b.as_str())) {
                if f1 >= 350 && f2 >= 350 && f1 + f2 >= 900 {
                    consider(f1 + f2, format!("{a} {b}"));
                }
            }
        }
    }
    best.map(|(_, s)| s)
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
    let counts = &model().ru_trigrams;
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
            rarest = rarest.min(counts.get(triple).copied().unwrap_or(0));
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

#[allow(dead_code)]
pub const BINS: usize = 3 * 3 * 4 * 3 * 2 * 2;

pub(super) fn best(word: &str) -> Option<(&'static str, bool)> {
    let weights = &model().ru_confidence;
    rank(word).map(|(entry, automatic, bin)| {
        (
            entry,
            automatic || bin.is_some_and(|i| weights.get(i).copied().unwrap_or(0) != 0),
        )
    })
}

fn damerau_levenshtein(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > 2 {
        return 3;
    }
    let mut dp = [[0usize; 34]; 34];
    for i in 0..=n {
        dp[i][0] = i;
    }
    for j in 0..=m {
        dp[0][j] = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = v;
        }
    }
    dp[n][m]
}

static SYMSPELL: LazyLock<HashMap<String, Vec<&'static str>>> = LazyLock::new(|| {
    let mut entries: Vec<(u32, &'static str)> = DICTIONARY
        .iter()
        .filter(|(&w, &freq)| freq >= 300 && (6..=18).contains(&w.chars().count()))
        .map(|(&w, &freq)| (freq, w))
        .collect();
    entries.sort_unstable_by(|a, b| b.0.cmp(&a.0));

    let mut index: HashMap<String, Vec<&'static str>> = HashMap::with_capacity(entries.len() * 12);
    let mut buf = String::with_capacity(40);
    let mut chars = Vec::with_capacity(20);
    let mut push_del = |key: &str, word: &'static str| {
        if let Some(bucket) = index.get_mut(key) {
            if bucket.len() < 4 && !bucket.contains(&word) {
                bucket.push(word);
            }
        } else {
            index.insert(key.to_owned(), vec![word]);
        }
    };

    for (_, word) in entries {
        chars.clear();
        chars.extend(word.chars());
        for i in 0..chars.len() {
            buf.clear();
            buf.extend(&chars[..i]);
            buf.extend(&chars[i + 1..]);
            push_del(&buf, word);
            for j in (i + 1)..chars.len() {
                buf.clear();
                buf.extend(&chars[..i]);
                buf.extend(&chars[i + 1..j]);
                buf.extend(&chars[j + 1..]);
                push_del(&buf, word);
            }
        }
    }
    index
});

// A transposition can hide an adjacent-key slip on one of the two keys.
// Inferred forms have no frequency, so require a unique match and an unseen trigram.
fn swapped_neighbor(chars: &[char]) -> Option<&'static str> {
    if !(7..=24).contains(&chars.len()) || rarest_trigram(chars) != 0 {
        return None;
    }
    let mut found = None;
    let mut buf = String::with_capacity(chars.len() * 2);
    for i in 1..chars.len() - 2 {
        let (a, b) = (chars[i], chars[i + 1]);
        if a == b {
            continue;
        }
        for (x, y) in adjacent_letters(a)
            .into_iter()
            .map(|c| (b, c))
            .chain(adjacent_letters(b).into_iter().map(|c| (c, a)))
        {
            if x == a || y == b {
                continue;
            }
            buf.clear();
            buf.extend(&chars[..i]);
            buf.extend([x, y]);
            buf.extend(&chars[i + 2..]);
            let entry = DICTIONARY
                .get_key_value(buf.as_str())
                .map(|(&w, _)| w)
                .or_else(|| DERIVED.get(buf.as_str()).copied());
            if let Some(word) = entry {
                if found.is_some_and(|other| other != word) {
                    return None;
                }
                found = Some(word);
            }
        }
    }
    found
}

// A run of three identical keys can hide either a single or a doubled letter.
// Check both spellings rather than arbitrarily shortening the run.
pub(super) fn repeated_keys(chars: &[char], start: usize) -> Option<&'static str> {
    let letter = chars[start];
    let end = start + chars[start..].iter().take_while(|&&c| c == letter).count();
    // Long runs, stretched vowels and word endings often express emphasis in chat.
    if start == 0 || end == chars.len() || end - start != 3 || "аеёиоуыэюя".contains(letter) {
        return None;
    }
    let mut found = None;
    for keep in 1..=2 {
        let candidate: String = chars[..start + keep].iter().chain(&chars[end..]).collect();
        if let Some((&entry, &freq)) = DICTIONARY.get_key_value(candidate.as_str()) {
            if freq >= 380 && candidate.chars().count() >= 5 {
                if found.is_some() {
                    return None;
                }
                found = Some(entry);
            }
        }
    }
    found
}

// Two independent slips: an adjacent swap and a vowel confusion or nearby key.
// Limit the search to short words with an intact first letter and a unique answer.
pub(super) fn swap_and_substitute(mut letters: Vec<char>) -> Option<&'static str> {
    let rare = rarest_trigram(&letters);
    if !(6..=12).contains(&letters.len()) || rare > 10 {
        return None;
    }
    static SUBSTITUTIONS: LazyLock<HashMap<char, Vec<char>>> = LazyLock::new(|| {
        ('а'..='я').chain(['ё']).map(|a| {
            let alternatives = ('а'..='я').chain(['ё'])
                .filter(|&b| is_orthographic_pair(a, b) || is_adjacent(a, b))
                .collect();
            (a, alternatives)
        }).collect()
    });
    let mut found = None;
    let mut candidate = String::with_capacity(2 * letters.len());
    for pos in 1..letters.len() - 1 {
        let original = letters[pos];
        for &ch in SUBSTITUTIONS.get(&original)? {
            // With plausible trigrams a keyboard neighbor alone is weak evidence.
            if rare > 2 && !is_orthographic_pair(original, ch) {
                continue;
            }
            letters[pos] = ch;
            for swap in 1..letters.len() - 1 {
                if pos == swap || pos == swap + 1 || letters[swap] == letters[swap + 1] {
                    continue;
                }
                letters.swap(swap, swap + 1);
                candidate.clear();
                candidate.extend(&letters);
                letters.swap(swap, swap + 1);
                if let Some((&entry, &freq)) = DICTIONARY.get_key_value(candidate.as_str()) {
                    if freq >= if rare <= 2 { 430 } else { 500 } {
                        if found.is_some_and(|other| other != entry) {
                            return None;
                        }
                        found = Some(entry);
                    }
                }
            }
        }
        letters[pos] = original;
    }
    found
}

fn rank_two_edits(chars: &[char]) -> Option<&'static str> {
    if !(7..=24).contains(&chars.len()) {
        return None;
    }
    let mut seen = std::collections::HashSet::with_capacity(32);
    let mut best: Option<&'static str> = None;
    let mut highest = 0u32;
    let mut second = 0u32;
    let mut del = String::with_capacity(chars.len() * 2);
    let mut entry_chars = Vec::with_capacity(20);

    let mut check_bucket = |key: &str| {
        let Some(bucket) = SYMSPELL.get(key) else {
            return;
        };
        for &entry in bucket {
            if !seen.insert(entry) {
                continue;
            }
            entry_chars.clear();
            entry_chars.extend(entry.chars());
            if damerau_levenshtein(chars, &entry_chars) != 2 {
                continue;
            }
            let freq = DICTIONARY[entry];
            let near = chars
                .iter()
                .zip(entry_chars.iter())
                .filter(|(&a, &b)| a != b && (is_adjacent(a, b) || is_orthographic_pair(a, b)))
                .count()
                > 0;
            let score = freq + if near { 40 } else { 0 };
            if score > highest {
                if best != Some(entry) {
                    second = highest;
                }
                highest = score;
                best = Some(entry);
            } else if best != Some(entry) {
                second = second.max(score);
            }
        }
    };

    for i in 0..chars.len() {
        del.clear();
        del.extend(&chars[..i]);
        del.extend(&chars[i + 1..]);
        check_bucket(&del);
        for j in (i + 1)..chars.len() {
            del.clear();
            del.extend(&chars[..i]);
            del.extend(&chars[i + 1..j]);
            del.extend(&chars[j + 1..]);
            check_bucket(&del);
        }
    }

    let entry = best?;
    let freq = DICTIONARY[entry];
    let first = entry.chars().next()?;
    // Two edits confined to the ending often replace a valid inflection.
    let prefix = entry.chars().zip(chars).take_while(|(a,b)| a == *b).count();
    if prefix + 3 >= chars.len().max(entry.chars().count()) && rarest_trigram(chars) > 1 {
        return None;
    }
    let starts_ok = first == chars[0] || is_orthographic_pair(first, chars[0]);
    (starts_ok
        && (freq >= 350 || (freq >= 300 && second == 0))
        && (second == 0 || highest >= second + 180))
        .then_some(entry)
}

fn for_each_one_edit(
    chars: &[char],
    capacity: usize,
    mut test: impl FnMut(&str, u32, bool, bool),
) {
    let paired_initial = "бвгджз".chars().zip("пфктшс".chars()).find_map(|(a, b)| {
        if chars[0] == a {
            Some(b)
        } else if chars[0] == b {
            Some(a)
        } else {
            None
        }
    });
    let mut buf = String::with_capacity(capacity);
    for i in 0..=chars.len() {
        buf.clear();
        buf.extend(&chars[..i]);
        let start = buf.len();
        if i + 1 < chars.len() {
            buf.push(chars[i + 1]);
            buf.push(chars[i]);
            buf.extend(&chars[i + 2..]);
            test(&buf, 100, true, true);
            buf.truncate(start);
        }
        if i < chars.len() {
            buf.extend(&chars[i + 1..]);
            let repeated = i > 0 && chars[i - 1] == chars[i];
            let adj_del = (i > 0 && is_adjacent(chars[i], chars[i - 1]))
                || (i + 1 < chars.len() && is_adjacent(chars[i], chars[i + 1]));
            let (bonus, near) = if repeated {
                (90, true)
            } else if adj_del {
                (45, true)
            } else {
                (15, false)
            };
            test(&buf, bonus, false, near);
            buf.truncate(start);
        }
        for letter in ('а'..='я').chain(['ё']) {
            buf.push(letter);
            buf.extend(&chars[i..]);
            let ins_bonus = if letter == 'ь' && i > 0 && chars[i - 1] == 'т' {
                25
            } else {
                10
            };
            test(
                &buf,
                ins_bonus,
                false,
                letter == 'ь' && i > 0 && chars[i - 1] == 'т',
            );
            buf.truncate(start);
            if i < chars.len() {
                buf.push(letter);
                buf.extend(&chars[i + 1..]);
                // Voiced/unvoiced initials, adjacent keys, and orthographic pairs get priority.
                let (bonus, near) =
                    if Some(letter) == paired_initial && i == 0 && chars.len() >= 6 {
                        (170, true)
                    } else if is_adjacent(chars[i], letter) {
                        (60, true)
                    } else if is_orthographic_pair(chars[i], letter) {
                        (50, true)
                    } else {
                        (0, false)
                    };
                test(&buf, bonus, false, near);
                buf.truncate(start);
            }
        }
    }
}

// The offline trainer uses the same candidates and features as the desktop app.
pub fn rank(word: &str) -> Option<(&'static str, bool, Option<usize>)> {
    let chars: Vec<_> = word.chars().collect();
    if !(4..=32).contains(&chars.len()) || contains(word) {
        return None;
    }
    let mut best: Option<(&'static str, bool, bool)> = None;
    let mut highest = 0u32;
    let mut second = 0u32;
    for_each_one_edit(&chars, word.len() + 2, |candidate, bonus, transposed, near| {
        let Some((&entry, &freq)) = DICTIONARY.get_key_value(candidate) else {
            return;
        };
        let score = freq + bonus;
        if score > highest {
            if !matches!(best, Some((s, _, _)) if s == entry) {
                second = highest;
            }
            highest = score;
            best = Some((entry, transposed, near));
        } else if !matches!(best, Some((s, _, _)) if s == entry) {
            second = second.max(score);
        }
    });
    if let Some((entry, swapped, near_edit)) = best {
        // Scores are hundredths of a log10 frequency. Keep close alternatives manual.
        let freq = DICTIONARY[entry];
        let confident_swap = swapped && chars.len() >= 5 && highest >= second + 100;
        let clear_edit = chars.len() >= 6 && freq >= 360 && highest >= second + 160;
        let unique_long = (chars.len() >= 8 && second == 0 && freq >= 300)
            || (chars.len() >= 10
                && second == 0
                && freq >= 200
                && (near_edit || rarest_trigram(&chars) <= 1));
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
            let near = usize::from(near_edit);
            Some(((((length * 3 + popularity) * 4 + lead) * 3 + edit) * 2 + rare) * 2 + near)
        } else {
            None
        };
        Some((entry, baseline, bin))
    } else {
        rank_two_edits(&chars)
            .or_else(|| swapped_neighbor(&chars))
            .map(|entry| (entry, true, None))
    }
}

pub(super) fn ambiguous_candidates(word: &str) -> Vec<(&'static str, u32)> {
    let chars: Vec<_> = word.chars().collect();
    if !(4..=24).contains(&chars.len())
        || !chars.iter().all(|c| matches!(c, 'а'..='я' | 'ё'))
        || contains(word)
    {
        return Vec::new();
    }
    let mut found: HashMap<&'static str, (u32, u32)> = HashMap::new();
    for_each_one_edit(&chars, word.len() + 2, |candidate, bonus, _, _| {
        let Some((&entry, &freq)) = DICTIONARY.get_key_value(candidate) else {
            return;
        };
        if freq < 280 {
            return;
        }
        let score = freq + bonus;
        found
            .entry(entry)
            .and_modify(|e| e.1 = e.1.max(score))
            .or_insert((freq, score));
    });
    let mut list: Vec<(&'static str, u32, u32)> = found
        .into_iter()
        .map(|(entry, (freq, score))| (entry, freq, score))
        .collect();
    list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)).then_with(|| a.0.cmp(b.0)));
    let Some(&(_, _, top_score)) = list.first() else {
        return Vec::new();
    };
    list.retain(|&(_, _, score)| score + 180 >= top_score);
    list.truncate(4);
    list.into_iter().map(|(entry, freq, _)| (entry, freq)).collect()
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
    fn combined_keyboard_slips_require_a_unique_dictionary_form() {
        assert!(contains("дообучим"));
        assert_eq!(best("дообумчм"), Some(("дообучим", true)));
        assert_eq!(best("дообучим"), None);
        assert_eq!(best("дообучить"), None);
        assert_eq!(swapped_neighbor(&"проверка".chars().collect::<Vec<_>>()), None);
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
            ("сенодня", "сегодня"),
            ("привкт", "привет"),
            ("спвсибо", "спасибо"),
            ("пожалусто", "пожалуйста"),
            ("пажалуста", "пожалуйста"),
            ("сиводня", "сегодня"),
            ("услджкнить", "усложнить"),
            ("препиняиния", "препинания"),
            ("запусить", "запустить"),
        ] {
            assert_eq!(best(src).map(|p| p.0), Some(dst), "{src}");
        }
        assert!(best("првиет").unwrap().1);
        for word in ["русском", "сегодня", "проверить", "ещё", "программы", "привет"] {
            assert!(contains(word), "{word}");
            assert!(best(word).is_none());
        }
    }

    #[test]
    fn space_shift_and_merge_repairs() {
        assert_eq!(repair_space("на", "стак").as_deref(), Some("нас так"));
        assert_eq!(repair_space("се", "годня").as_deref(), Some("сегодня"));
        assert_eq!(repair_space("мыв", "се").as_deref(), Some("мы все"));
        assert_eq!(repair_space("на", "стол"), None);
    }
}
