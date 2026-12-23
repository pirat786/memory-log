use super::russian;
use serde::Deserialize;
use std::sync::LazyLock;

#[cfg(not(feature = "rubert"))]
#[path = "compact_context.rs"]
mod compact_context;

// Each state is a sorted span of edges. Bit 6 marks an accepting edge,
// bit 7 ends the span and the upper bits point to the next state.
static MORPH: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let bytes = zstd::stream::decode_all(&include_bytes!("../../keyboard-model/ru_morph.zst")[..])
        .expect("invalid embedded morphology index");
    bytes
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect()
});

fn attested(chars: &[char]) -> bool {
    let mut node = MORPH[0] as usize;
    let mut terminal = false;
    for &ch in chars {
        let label = match ch {
            'а'..='е' => ch as u32 - 'а' as u32,
            'ё' => 6,
            'ж'..='я' => ch as u32 - 'а' as u32 + 1,
            _ => return false,
        };
        if node == 0 {
            return false;
        }
        loop {
            let edge = MORPH[node];
            if edge & 63 == label {
                terminal = edge & 64 != 0;
                node = (edge >> 8) as usize;
                break;
            }
            if edge & 63 > label || edge & 128 != 0 {
                return false;
            }
            node += 1;
        }
    }
    terminal
}

const WIDTH: usize = 36;

#[derive(Deserialize)]
struct Weights {
    weights: Vec<f64>,
    threshold: f64,
    min_logit: f64,
}

static MODEL: LazyLock<Weights> = LazyLock::new(|| {
    let model: Weights = serde_json::from_str(include_str!("../../keyboard-model/ru_pairs.json"))
        .expect("invalid embedded pair weights");
    assert_eq!(model.weights.len(), WIDTH);
    model
});

pub(super) fn features(
    input: &str,
    candidate: &str,
    freq: u32,
    best: Option<(&str, bool)>,
) -> [f64; WIDTH] {
    let a: Vec<_> = input.chars().collect();
    let b: Vec<_> = candidate.chars().collect();
    let diffs: Vec<_> = a
        .iter()
        .zip(&b)
        .enumerate()
        .filter_map(|(i, (x, y))| (x != y).then_some(i))
        .collect();
    let pos = diffs.first().copied().unwrap_or(a.len().min(b.len()));
    let sub = a.len() == b.len() && diffs.len() == 1;
    let swap = a.len() == b.len()
        && diffs.len() == 2
        && diffs[1] == pos + 1
        && a[pos] == b[pos + 1]
        && a[pos + 1] == b[pos];
    let near = sub && russian::is_adjacent(a[pos], b[pos]);
    let ortho = sub && russian::is_orthographic_pair(a[pos], b[pos]);
    let rare = russian::rarest_trigram(&a);
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let simple = pos + suffix >= a.len().min(b.len()) && a.len().abs_diff(b.len()) == 1;
    let inserted = a.len() > b.len() && simple;
    let omitted = a.len() < b.len() && simple;
    let repeated = |s: &[char]| pos > 0 && s[pos - 1] == s[pos];
    let neighbor = |s: &[char]| {
        (pos > 0 && russian::is_adjacent(s[pos - 1], s[pos]))
            || (pos + 1 < s.len() && russian::is_adjacent(s[pos], s[pos + 1]))
    };
    let known = attested(&a);
    let candidate_rare = russian::rarest_trigram(&b);
    let flag = |x: bool| if x { 1.0 } else { 0.0 };
    [
        1.0,
        a.len() as f64 / 8.0,
        freq as f64 / 400.0,
        pos as f64 / a.len() as f64,
        flag(best.is_some_and(|(w, _)| w == candidate)),
        flag(best == Some((candidate, true))),
        flag(a.len() < b.len()),
        flag(a.len() > b.len()),
        flag(sub),
        flag(swap),
        flag(near),
        flag(ortho),
        flag(a.first() == b.first()),
        flag(a.last() == b.last()),
        flag(input.starts_with(candidate)),
        flag(candidate.starts_with(input)),
        flag(rare == 0),
        flag(rare <= 2),
        flag(rare < 20),
        flag(a.windows(2).any(|p| p[0] == p[1])),
        flag(a.len() <= 5),
        flag(a.len() >= 9),
        flag(known),
        flag(inserted && repeated(&a)),
        flag(omitted && repeated(&b)),
        flag(inserted && neighbor(&a)),
        flag(omitted && neighbor(&b)),
        flag(!simple && !sub && !swap),
        flag(pos + 2 >= a.len()),
        flag(pos == 0),
        flag(suffix >= 3),
        flag(candidate_rare == 0),
        flag(candidate_rare > rare),
        flag(known && rare > 2),
        flag(
            sub && matches!(
                a[pos],
                'а' | 'е' | 'и' | 'о' | 'у' | 'ы' | 'э' | 'ю' | 'я' | 'ё'
            ),
        ),
        flag(omitted && matches!(b[pos], 'ь' | 'ъ' | 'й')),
    ]
}

type Prediction = Option<(&'static str, bool)>;

fn logit(input: &str, candidate: &str, freq: u32, prior: Prediction) -> f64 {
    features(input, candidate, freq, prior)
        .iter()
        .zip(MODEL.weights.iter())
        .map(|(x, w)| x * w)
        .sum()
}

pub(super) fn lexical(input: &str) -> Prediction {
    let prior = russian::best(input);
    let (original, auto) = prior?;
    let freq = russian::frequency(original);
    // Derived forms lack a measured frequency and were outside the training domain.
    if freq == 0 || input.chars().count() > 24 {
        return prior;
    }
    let chars: Vec<_> = input.chars().collect();
    // Keep an attested inflection available for manual review.
    if attested(&chars) {
        return Some((original, false));
    }
    let mut top = (original, logit(input, original, freq, prior));
    let mut second = f64::NEG_INFINITY;
    for (word, freq) in russian::ambiguous_candidates(input) {
        if word == original {
            continue;
        }
        let score = logit(input, word, freq, prior);
        if score > top.1 {
            second = top.1;
            top = (word, score);
        } else {
            second = second.max(score);
        }
    }
    let (word, score) = top;
    let agreed = auto && word == original;
    let internal =
        input.chars().next() == word.chars().next() && input.chars().last() == word.chars().last();
    let threshold = if !agreed && second.is_finite() {
        MODEL.threshold
    } else if agreed && internal && !second.is_finite() {
        // The dictionary independently supports an internal edit.
        0.85
    } else {
        MODEL.min_logit
    };
    let prefix = word.starts_with(input) || input.starts_with(word);
    // The pair corpus underrepresents long two-key slips with an unseen trigram.
    let rare_slip = agreed
        && internal
        && chars.len() >= 9
        && russian::rarest_trigram(&chars) == 0
        && !second.is_finite();
    let accepted = rare_slip || (score >= threshold && (agreed || !prefix));
    Some((if accepted { word } else { original }, accepted))
}

#[cfg(not(feature = "rubert"))]
fn missing_space(word: &str) -> Option<String> {
    let mut result = None;
    for (pos, _) in word.char_indices().skip(3) {
        let (left, right) = word.split_at(pos);
        if right.chars().count() < 3 {
            break;
        }
        // Require two independently common words and at least twelve observations
        // of this exact phrase. A legal split alone is too weak for autocorrection.
        if russian::frequency(left) >= 400 && russian::frequency(right) >= 400
            && compact_context::frequency(&[left, " ", right]) >= 31.0 / 12.0
        {
            if result.is_some() {
                return None;
            }
            result = Some(format!("{left} {right}"));
        }
    }
    result
}

// Prefer direct evidence of a stuck key or a missing space over a spelling guess.
// For a swap plus substitution, defer to any confident single-edit candidate.
pub(super) fn spelling(word: &str) -> Option<(String, bool)> {
    let chars: Vec<_> = word.chars().collect();
    let eligible = (6..=24).contains(&chars.len())
        && chars.iter().all(|c| matches!(c, 'а'..='я' | 'ё'))
        && !russian::contains(word) && !attested(&chars);
    if eligible {
        if let Some(pos) = chars.windows(3).position(|w| w[0] == w[1] && w[1] == w[2]) {
            if let Some(fixed) = russian::repeated_keys(&chars, pos) {
                return Some((fixed.to_owned(), true));
            }
            // Preserve a valid double consonant when the user pressed it three times.
            if let Some((fixed, true)) = lexical(word) {
                if fixed.chars().eq(chars[..pos].iter().chain(&chars[pos + 1..]).copied()) {
                    return Some((fixed.to_owned(), true));
                }
            }
            return None;
        }
        #[cfg(not(feature = "rubert"))]
        if let Some(split) = missing_space(word) {
            return Some((split, true));
        }
    }
    let prior = lexical(word);
    if eligible && !prior.is_some_and(|(_, auto)| auto) {
        if let Some(fixed) = russian::swap_and_substitute(chars) {
            return Some((fixed.to_owned(), true));
        }
    }
    prior.map(|(candidate, auto)| (candidate.to_owned(), auto))
}

pub(super) fn contextual_choice(words: &[&str], i: usize) -> Option<&'static str> {
    #[cfg(not(feature = "rubert"))]
    return compact_context::choose(words, i);
    #[cfg(feature = "rubert")]
    contextual::<true>(words, i)
}

#[cfg(feature = "rubert")]
pub(super) fn contextual<const LEARNED: bool>(words: &[&str], i: usize) -> Option<&'static str> {
    let source = words[i];
    let cands = russian::ambiguous_candidates(source);
    if cands.len() < 2 || (LEARNED && attested(&source.chars().collect::<Vec<_>>())) {
        return None;
    }
    let candidates: Vec<_> = cands.iter().map(|&(w, _)| w).collect();
    let scores = ml_neural::score_candidates(words, i, &candidates)?;
    let prior = russian::best(source);
    let mut best = (0usize, f32::NEG_INFINITY);
    let mut second = f32::NEG_INFINITY;
    for (idx, (&(word, freq), &mlm)) in cands.iter().zip(&scores.values).enumerate() {
        // Limit lexical evidence so a common spelling cannot override strong context.
        let lexical = if LEARNED {
            logit(source, word, freq, prior).clamp(-4.0, 4.0)
        } else {
            0.0
        };
        let score = mlm + 0.015 * freq as f32 + 0.25 * lexical as f32;
        if score > best.1 {
            second = best.1;
            best = (idx, score);
        } else {
            second = second.max(score);
        }
    }
    let chosen = candidates[best.0];
    // Shortening and short inputs are especially prone to accidental matches.
    let margin = if source.chars().count() < 5 || chosen.len() < source.len() {
        4.0
    } else {
        scores.required_margin(best.0)
    };
    (best.1 - second >= margin).then_some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morphology_distinguishes_complete_words_from_prefixes() {
        for word in ["проверка", "учёный", "перемещаешь", "словарями"]
        {
            assert!(attested(&word.chars().collect::<Vec<_>>()), "{word}");
        }
        for word in ["", "проверк", "загрузть", "првиет", "word"] {
            assert!(!attested(&word.chars().collect::<Vec<_>>()), "{word}");
        }
        assert!(!lexical("перемещаешь").is_some_and(|(_, auto)| auto));
    }

    #[test]
    fn learned_scores_can_promote_and_reject_edits() {
        assert_eq!(russian::best("загрузть"), Some(("загрузить", false)));
        assert_eq!(lexical("загрузть"), Some(("загрузить", true)));
        assert_eq!(russian::best("вобщем"), Some(("общем", true)));
        assert_eq!(lexical("вобщем"), Some(("общем", false)));
        assert_eq!(lexical("дообумчм"), Some(("дообучим", true)));
        assert!(MODEL.weights.iter().all(|w| w.is_finite()));
        assert!(MODEL.threshold > MODEL.min_logit);
    }

    #[test]
    fn incomplete_words_and_context_remain_distinct() {
        for word in ["пивет", "двай", "программистт", "приве"] {
            assert!(!lexical(word).is_some_and(|(_, auto)| auto));
        }
        assert_eq!(
            contextual_choice(&["он", "пивет", "код", "на", "ноутбуке"], 1),
            Some("пишет")
        );
        assert_eq!(
            contextual_choice(&["пивет", "как", "у", "тебя", "дела"], 0),
            Some("привет")
        );
    }
}
