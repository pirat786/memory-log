#![allow(dead_code)]

mod model {
    include!("../app/src/typing/model.rs");
}

mod russian {
    include!("../app/src/typing/russian.rs");
}

use russian::{adjacent_letters, is_orthographic_pair, rank, repair_space, set_model, BINS};

const KINDS: usize = 9;
const KIND_NAMES: [&str; KINDS] = [
    "Omission",
    "Transposition",
    "Doubled key",
    "Adjacent key",
    "Orthographic",
    "Random sub",
    "Extra char",
    "2-edit (len>=7)",
    "Unfinished (neg)",
];

#[derive(Default, Copy, Clone, Debug)]
struct Stats {
    correct: usize,
    wrong: usize,
}

impl Stats {
    fn record(&mut self, hit: bool) {
        if hit {
            self.correct += 1;
        } else {
            self.wrong += 1;
        }
    }

    fn merge(&mut self, other: Stats) {
        self.correct += other.correct;
        self.wrong += other.wrong;
    }

    fn precision(&self) -> f64 {
        let total = self.correct + self.wrong;
        if total == 0 {
            100.0
        } else {
            self.correct as f64 * 100.0 / total as f64
        }
    }
}

fn lcg(state: &mut u64) -> usize {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*state >> 32) as usize
}

fn pack_from_legacy() -> Result<(), String> {
    let dir = std::path::Path::new("app/keyboard-model");
    let data = model::ModelData {
        ru_zipf: std::fs::read_to_string(dir.join("ru_zipf.txt")).map_err(|e| e.to_string())?,
        ru_trigrams: std::fs::read(dir.join("ru_trigrams.bin")).map_err(|e| e.to_string())?,
        ru_compounds: std::fs::read_to_string(dir.join("ru_compounds.txt"))
            .map_err(|e| e.to_string())?,
        en_words: std::fs::read_to_string(dir.join("words.txt")).map_err(|e| e.to_string())?,
        ru_confidence: vec![0u8; BINS],
        ru_derived: String::new(),
    };
    let encoded = model::encode(&data)?;
    std::fs::write(dir.join("ru_model.mlm"), encoded).map_err(|e| e.to_string())?;
    println!("Packed app/keyboard-model/ru_model.mlm");
    Ok(())
}

fn main() {
    if std::env::args().any(|a| a == "--pack") {
        pack_from_legacy().expect("failed to pack ru_model.mlm");
        return;
    }

    let model_path = "app/keyboard-model/ru_model.mlm";
    let bytes = std::fs::read(model_path).expect("failed to read ru_model.mlm");
    let mut data = model::decode(&bytes).expect("failed to decode ru_model.mlm");
    let ru_zipf = data.ru_zipf.clone();
    set_model(model::ModelData {
        ru_zipf: data.ru_zipf.clone(),
        ru_trigrams: data.ru_trigrams.clone(),
        ru_compounds: data.ru_compounds.clone(),
        en_words: data.en_words.clone(),
        ru_confidence: data.ru_confidence.clone(),
        ru_derived: data.ru_derived.clone(),
    });

    let words: Vec<(&str, u32)> = ru_zipf
        .lines()
        .filter_map(|line| {
            let (score_s, rest) = line.split_once(' ')?;
            let score = score_s.parse::<u32>().ok()?;
            Some((score, rest))
        })
        .flat_map(|(score, rest)| rest.split_ascii_whitespace().map(move |w| (w, score)))
        .filter(|(w, _)| (5..=16).contains(&w.chars().count()))
        .collect();

    let ortho_candidates: Vec<char> = ('а'..='я').chain(['ё']).collect();
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(12);
    let chunk_size = words.len().div_ceil(threads);

    struct WorkerOut {
        train: Vec<Stats>,
        test: Vec<(u8, bool, bool, Option<usize>)>,
        train_size: usize,
    }

    let outs: Vec<WorkerOut> = std::thread::scope(|s| {
        let mut handles = Vec::new();
        for (chunk_idx, chunk) in words.chunks(chunk_size).enumerate() {
            let base_idx = chunk_idx * chunk_size;
            let ortho = &ortho_candidates;
            handles.push(s.spawn(move || {
                let mut train = vec![Stats::default(); BINS];
                let mut test = Vec::new();
                let mut train_size = 0usize;

                for (offset, &(word, score)) in chunk.iter().enumerate() {
                    let word_idx = base_idx + offset;
                    let holdout = word_idx % 5 == 0;
                    let letters: Vec<char> = word.chars().collect();
                    let passes = if score >= 400 { 2 } else { 1 };

                    for pass in 0..passes {
                        let mut seed = ((word_idx as u64 + 1) * 0x9E37_79B9_7F4A_7C15)
                            ^ ((pass as u64) * 0xBF58_476D_1CE4_E5B9);
                        for kind in 0..KINDS {
                            if kind == 7 && letters.len() < 7 {
                                continue;
                            }
                            let i = 1 + lcg(&mut seed) % (letters.len() - 2);
                            let mut input = letters.clone();
                            match kind {
                                0 => {
                                    input.remove(i);
                                }
                                1 => input.swap(i, i + 1),
                                2 => input.insert(i, letters[i]),
                                3 => {
                                    let adj = adjacent_letters(letters[i]);
                                    if adj.is_empty() {
                                        continue;
                                    }
                                    input[i] = adj[lcg(&mut seed) % adj.len()];
                                }
                                4 => {
                                    let pairs: Vec<char> = ortho
                                        .iter()
                                        .copied()
                                        .filter(|&c| is_orthographic_pair(letters[i], c))
                                        .collect();
                                    if pairs.is_empty() {
                                        continue;
                                    }
                                    input[i] = pairs[lcg(&mut seed) % pairs.len()];
                                }
                                5 => {
                                    input[i] =
                                        char::from_u32('а' as u32 + (lcg(&mut seed) % 32) as u32)
                                            .unwrap();
                                }
                                6 => {
                                    input.insert(
                                        i,
                                        char::from_u32('а' as u32 + (lcg(&mut seed) % 32) as u32)
                                            .unwrap(),
                                    );
                                }
                                7 => {
                                    // 2-edit typo: orthographic/adjacent swap + doubled key or omission.
                                    let mut applied = false;
                                    for (pos, &ch) in letters.iter().enumerate().skip(1) {
                                        if pos + 1 < letters.len() {
                                            if let Some(p) = ortho
                                                .iter()
                                                .copied()
                                                .find(|&c| is_orthographic_pair(ch, c))
                                            {
                                                input[pos] = p;
                                                applied = true;
                                                break;
                                            }
                                        }
                                    }
                                    if !applied {
                                        input.insert(i, letters[i]);
                                    }
                                    let j = 1 + lcg(&mut seed) % (input.len() - 2);
                                    if j + 1 < input.len() && input[j] != input[j + 1] {
                                        input.swap(j, j + 1);
                                    } else {
                                        input.remove(j);
                                    }
                                }
                                _ => {
                                    input.pop();
                                }
                            }
                            if input == letters {
                                continue;
                            }
                            let input_str: String = input.into_iter().collect();
                            let Some((prediction, base, bin)) = rank(&input_str) else {
                                continue;
                            };
                            let hit = kind != 8 && prediction == word;
                            if holdout {
                                test.push((kind as u8, hit, base, bin));
                            } else {
                                train_size += 1;
                                if let Some(b) = bin {
                                    train[b].record(hit);
                                }
                            }
                        }
                    }
                }
                WorkerOut {
                    train,
                    test,
                    train_size,
                }
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut train = vec![Stats::default(); BINS];
    let mut test = Vec::new();
    let mut train_size = 0usize;
    for out in outs {
        train_size += out.train_size;
        for (i, st) in out.train.into_iter().enumerate() {
            train[i].merge(st);
        }
        test.extend(out.test);
    }

    let weights: Vec<u8> = train
        .iter()
        .map(|s| u8::from(s.correct >= 60 && s.correct >= 199 * s.wrong))
        .collect();

    let mut old = Stats::default();
    let mut new = Stats::default();
    let mut by_kind_old = [Stats::default(); KINDS];
    let mut by_kind_new = [Stats::default(); KINDS];
    for &(kind, hit, base, bin) in &test {
        let k = kind as usize;
        if base {
            old.record(hit);
            by_kind_old[k].record(hit);
        }
        if base || bin.is_some_and(|i| weights[i] != 0) {
            new.record(hit);
            by_kind_new[k].record(hit);
        }
    }

    println!(
        "Words: {}, train: {}, holdout: {}, enabled bins: {} / {BINS} ({threads} threads)",
        words.len(),
        train_size,
        test.len(),
        weights.iter().filter(|&&b| b != 0).count()
    );
    println!(
        "Baseline: {:?} ({:.2}%), Trained: {:?} ({:.2}%)",
        old,
        old.precision(),
        new,
        new.precision()
    );
    println!("Per-category holdout:");
    for k in 0..KINDS {
        println!(
            "  {:18}: base {:6}/{:<5} -> trained {:6}/{:<5} ({:.2}%)",
            KIND_NAMES[k],
            by_kind_old[k].correct,
            by_kind_old[k].wrong,
            by_kind_new[k].correct,
            by_kind_new[k].wrong,
            by_kind_new[k].precision()
        );
    }

    // Space-repair sanity benchmark
    let space_cases = [
        ("на", "стак", Some("нас так")),
        ("се", "годня", Some("сегодня")),
        ("мыв", "се", Some("мы все")),
        ("на", "стол", None),
        ("по", "жалуйста", Some("пожалуйста")),
    ];
    let space_hits = space_cases
        .iter()
        .filter(|&&(a, b, exp)| repair_space(a, b).as_deref() == exp)
        .count();
    println!("Space-repair check: {space_hits}/{}", space_cases.len());
    assert_eq!(space_hits, space_cases.len(), "Space-repair benchmark failed");

    assert!(
        new.correct > old.correct && (new.wrong - old.wrong) * 99 <= new.correct - old.correct,
        "Rejected model: insufficient accuracy on additional edits"
    );
    if data.ru_confidence != weights {
        data.ru_confidence = weights;
        let encoded = model::encode(&data).expect("failed to encode updated ru_model.mlm");
        std::fs::write(model_path, encoded).expect("failed to write ru_model.mlm");
    }
}
