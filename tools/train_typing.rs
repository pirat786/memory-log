#![allow(dead_code)]
#[path = "../app/src/typing/russian.rs"]
mod russian;
use russian::{rank, BINS};

#[derive(Default, Copy, Clone, Debug)]
struct Stats {
    correct: usize,
    wrong: usize,
}

impl Stats {
    fn record(&mut self, hit: bool) {
        if hit {
            self.correct += 1
        } else {
            self.wrong += 1
        }
    }
}

fn main() {
    let mut train = [Stats::default(); BINS];
    let mut test = Vec::new();
    let mut size = 0;
    let mut seed = 918273u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize
    };
    for word in include_str!("../app/keyboard-model/ru_zipf.txt")
        .lines()
        .flat_map(|line| line.split_whitespace().skip(1))
        .filter(|s| (6..=14).contains(&s.chars().count()))
        .take(60000)
    {
        // Split before generating mutations so a source word never appears in both sets.
        let holdout = random() % 5 == 0;
        let letters: Vec<_> = word.chars().collect();
        for kind in 0..6 {
            let i = 1 + random() % (letters.len() - 2);
            let mut input = letters.clone();
            match kind {
                0 => {
                    input.remove(i);
                }
                1 => input.swap(i, i + 1),
                2 => input.insert(i, letters[i]),
                3 => input[i] = char::from_u32('а' as u32 + (random() % 32) as u32).unwrap(),
                4 => input.insert(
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
            let hit = kind != 5 && prediction == word;
            if holdout {
                test.push((hit, base, bin));
            } else {
                size += 1;
                if let Some(i) = bin {
                    train[i].record(hit);
                }
            }
        }
    }
    let model = train.map(|s| u8::from(s.correct >= 120 && s.correct >= 199 * s.wrong));
    let mut old = Stats::default();
    let mut new = Stats::default();
    for &(hit, base, bin) in &test {
        if base {
            old.record(hit);
        }
        if base || bin.is_some_and(|i| model[i] != 0) {
            new.record(hit);
        }
    }
    println!(
        "Ranked train {size}, holdout {}, enabled bins {} / {BINS}",
        test.len(),
        model.iter().filter(|&&b| b != 0).count()
    );
    println!("Baseline {old:?}, trained {new:?}");
    assert!(
        new.correct > old.correct && (new.wrong - old.wrong) * 99 <= new.correct - old.correct,
        "Rejected model: insufficient accuracy on additional edits"
    );
    let path = "app/keyboard-model/ru_confidence.bin";
    if std::fs::read(path).unwrap() != model {
        std::fs::write(path, model).unwrap();
    }
}
