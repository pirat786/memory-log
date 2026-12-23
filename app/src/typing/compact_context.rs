//! Contextual fallback trained by tools/train_compact_context.py.
use super::{attested, features, russian, WIDTH};
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Context {
    weights: Vec<f64>,
    threshold: f64,
}

static MODEL: LazyLock<Context> = LazyLock::new(|| {
    let m: Context = serde_json::from_str(include_str!("../../keyboard-model/ru_context.json"))
        .expect("invalid context model");
    assert_eq!(m.weights.len(), WIDTH + 6);
    m
});

static COUNTS: LazyLock<Vec<u64>> = LazyLock::new(|| {
    let bytes =
        zstd::stream::decode_all(&include_bytes!("../../keyboard-model/ru_context.zst")[..])
            .expect("invalid context counts");
    bytes
        .chunks_exact(8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .collect()
});

pub(super) fn frequency(parts: &[&str]) -> f64 {
    // The low byte stores a quantized log count, with a sorted FNV fingerprint above it.
    let hash = parts
        .iter()
        .flat_map(|s| s.bytes())
        .fold(14695981039346656037u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(1099511628211)
        });
    COUNTS
        .binary_search_by_key(&(hash >> 8), |v| v >> 8)
        .map_or(0.0, |i| (COUNTS[i] & 255) as f64 / 12.0)
}

fn support(left: &str, word: &str, right: &str) -> f64 {
    let exact = frequency(&[left, " ", word]) + frequency(&[word, " ", right]);
    if exact > 0.0 || right.chars().count() < 5 {
        return exact.min(4.0);
    }
    let suffix = right.char_indices().rev().nth(1).unwrap().0;
    frequency(&[word, " *", &right[suffix..]]).min(1.5)
}

// Feature positions follow rerank::features. Keep these checks in sync with
// the calibration pass in train_compact_context.py.
fn reliable(f: &[f64; WIDTH], len: usize, pair: f64, left: &str, word: &str) -> bool {
    let [insert, delete, substitute, swap, near, spelling] = f[6..12] else {
        unreachable!()
    };
    let (rare, repeated, doubled, complex) = (f[18], f[23], f[24], f[27]);
    // A very common neighbor (over ~1,000 occurrences) is weak deletion evidence.
    let specific = || frequency(&[left]) <= 6.92 && frequency(&[left, " ", word]) > 0.0;
    complex == 0.0
        && (len >= 5 || insert > 0.0)
        && (delete == 0.0 || repeated > 0.0 || specific())
        && (substitute == 0.0 || near + spelling > 0.0 || pair >= 3.0)
        && (pair > 0.0 || rare + swap + doubled + spelling > 0.0)
}

pub(super) fn choose(words: &[&str], i: usize) -> Option<&'static str> {
    let source = *words.get(i)?;
    let len = source.chars().count();
    if words.len() < 2
        || !(4..=24).contains(&len)
        || russian::contains(source)
        || attested(&source.chars().collect::<Vec<_>>())
    {
        return None;
    }
    let prior = russian::best(source);
    let mut candidates = russian::ambiguous_candidates(source);
    if let Some((w, _)) = prior {
        if !candidates.iter().any(|&(c, _)| c == w) {
            candidates.push((w, russian::frequency(w)));
        }
    }
    let left = i.checked_sub(1).map_or("", |n| words[n]);
    let right = words.get(i + 1).copied().unwrap_or("");
    let mut best = ("", f64::NEG_INFINITY, false);
    let mut second = f64::NEG_INFINITY;
    for &(word, freq) in &candidates {
        let lexical = features(source, word, freq, prior);
        let other = candidates
            .iter()
            .filter(|p| p.0 != word)
            .map(|p| p.1)
            .max()
            .unwrap_or(freq);
        let pair = support(left, word, right);
        let extra = [
            f64::from(candidates.len() == 1),
            (freq as f64 - other as f64) / 400.0,
            frequency(&[source]),
            frequency(&[word]),
            f64::from(pair > 0.0),
            pair,
        ];
        let score = lexical
            .into_iter()
            .chain(extra)
            .zip(&MODEL.weights)
            .map(|(x, w)| x * w)
            .sum::<f64>();
        if score > best.1 {
            second = best.1;
            // If the winner fails the guard, abstain instead of promoting a runner-up.
            best = (word, score, reliable(&lexical, len, pair, left, word));
        } else {
            second = second.max(score);
        }
    }
    (best.2
        && best.1 >= MODEL.threshold
        && best.1 - second >= 0.65
        && !best.0.starts_with(source)
        && !source.starts_with(best.0))
    .then_some(best.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corpus_lookup_matches_export() {
        assert!(COUNTS.windows(2).all(|p| p[0] >> 8 < p[1] >> 8));
        assert_eq!(frequency(&["шаг", " ", "назад"]), 13.0 / 12.0);
        assert_eq!(frequency(&["он", " ", "пишет"]), 45.0 / 12.0);
        assert!(support("так", "давай", "дообучим") > 0.0);
    }

    #[test]
    fn abstains_for_partial_or_valid_words() {
        assert_eq!(choose(&["приве", "как"], 0), None);
        assert_eq!(choose(&["он", "пишет"], 1), None);
        assert_eq!(choose(&["пивет"], 0), None);
        assert_eq!(choose(&[], 0), None);
    }
}
