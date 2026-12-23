//! Offline candidate features. Never reads desktop or typing history.
#![allow(dead_code)]
#[path = "../app/src/typing/model.rs"]
mod model;
#[path = "../app/src/typing/rerank.rs"]
mod rerank;
#[path = "../app/src/typing/russian.rs"]
mod russian;
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mode = std::env::args().nth(1);
    if matches!(mode.as_deref(), Some("--compare" | "--ablation")) {
        return compare(&mut out, mode.as_deref() == Some("--ablation"));
    }
    for line in io::stdin().lock().lines() {
        let word = line?;
        if !(4..=24).contains(&word.chars().count())
            || !word.chars().all(|c| matches!(c, 'а'..='я' | 'ё'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a Russian word",
            ));
        }
        let best = russian::best(&word);
        let mut candidates = russian::ambiguous_candidates(&word);
        if let Some((w, _)) = best {
            if !candidates.iter().any(|&(c, _)| c == w) {
                candidates.push((w, russian::frequency(w)));
            }
        }
        let rows: Vec<_> = candidates
            .iter()
            .map(|&(w, f)| (w, rerank::features(&word, w, f, best).to_vec()))
            .collect();
        let prior = if mode.as_deref() == Some("--lexical") {
            rerank::lexical(&word)
        } else {
            best
        };
        serde_json::to_writer(&mut out, &(word, prior.filter(|p| p.1).map(|p| p.0), rows))?;
        writeln!(out)?;
    }
    Ok(())
}

fn compare(out: &mut impl Write, ablation: bool) -> io::Result<()> {
    let contexts: Vec<(Vec<String>, usize)> = serde_json::from_reader(io::stdin().lock())?;
    let results = std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(6));
        for batch in contexts.chunks(contexts.len().div_ceil(workers).max(1)) {
            jobs.push(scope.spawn(move || {
                batch
                    .iter()
                    .map(|(tokens, i)| {
                        let words: Vec<_> = tokens.iter().map(String::as_str).collect();
                        let src = words[*i];
                        let lexical = rerank::lexical(src)
                            .filter(|p| p.1)
                            .map(|p| p.0);
                        let base = if ablation {
                            lexical
                        } else {
                            let best = russian::best(src).filter(|p| p.1).map(|p| p.0);
                            #[cfg(feature = "rubert")]
                            let best = best.or_else(|| rerank::contextual::<false>(&words, *i));
                            best
                        };
                        let combined = rerank::spelling(src).filter(|p| p.1).map(|p| p.0)
                            .or_else(|| rerank::contextual_choice(&words, *i).map(str::to_owned));
                        (base, combined)
                    })
                    .collect::<Vec<_>>()
            }));
        }
        jobs.into_iter()
            .flat_map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    serde_json::to_writer(out, &results)?;
    Ok(())
}
