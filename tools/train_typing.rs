#![allow(dead_code)]

mod model {
    include!("../app/src/typing/model.rs");
}

mod russian {
    include!("../app/src/typing/russian.rs");
}

use russian::{adjacent_letters, is_orthographic_pair, rank, set_model, BINS};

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
    });

    let mut train = vec![Stats::default(); BINS];
    let mut test = Vec::new();
    let mut size = 0usize;
    let mut seed = 918273u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize
    };
    let ortho_candidates: Vec<char> = ('а'..='я').chain(['ё']).collect();

    for word in ru_zipf
        .lines()
        .flat_map(|line| line.split_whitespace().skip(1))
        .filter(|s| (6..=14).contains(&s.chars().count()))
        .take(60000)
    {
        // Split before generating mutations so a source word never appears in both sets.
        let holdout = random() % 5 == 0;
        let letters: Vec<_> = word.chars().collect();
        for kind in 0..8 {
            let i = 1 + random() % (letters.len() - 2);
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
                    input[i] = adj[random() % adj.len()];
                }
                4 => {
                    let pairs: Vec<char> = ortho_candidates
                        .iter()
                        .copied()
                        .filter(|&c| is_orthographic_pair(letters[i], c))
                        .collect();
                    if pairs.is_empty() {
                        input[i] = char::from_u32('а' as u32 + (random() % 32) as u32).unwrap();
                    } else {
                        input[i] = pairs[random() % pairs.len()];
                    }
                }
                5 => input[i] = char::from_u32('а' as u32 + (random() % 32) as u32).unwrap(),
                6 => input.insert(
                    i,
                    char::from_u32('а' as u32 + (random() % 32) as u32).unwrap(),
                ),
                _ => {
                    input.pop();
                } // An unfinished word should stay unchanged.
            }
            if input == letters {
                continue;
            }
            let input: String = input.into_iter().collect();
            let Some((prediction, base, bin)) = rank(&input) else {
                continue;
            };
            let hit = kind != 7 && prediction == word;
            if holdout {
                test.push((hit, base, bin));
            } else {
                size += 1;
                if let Some(b) = bin {
                    train[b].record(hit);
                }
            }
        }
    }

    let weights: Vec<u8> = train
        .iter()
        .map(|s| u8::from(s.correct >= 80 && s.correct >= 199 * s.wrong))
        .collect();
    let mut old = Stats::default();
    let mut new = Stats::default();
    for &(hit, base, bin) in &test {
        if base {
            old.record(hit);
        }
        if base || bin.is_some_and(|i| weights[i] != 0) {
            new.record(hit);
        }
    }
    println!(
        "Ranked train {size}, holdout {}, enabled bins {} / {BINS}",
        test.len(),
        weights.iter().filter(|&&b| b != 0).count()
    );
    println!("Baseline {old:?}, trained {new:?}");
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
