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
    if std::env::args().nth(1).as_deref() == Some("--compare") {
        return compare(&mut out);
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
        serde_json::to_writer(
            &mut out,
            &(word, best.filter(|(_, auto)| *auto).map(|(w, _)| w), rows),
        )?;
        writeln!(out)?;
    }
    Ok(())
}

fn compare(out: &mut impl Write) -> io::Result<()> {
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
                        let base = russian::best(src)
                            .filter(|p| p.1)
                            .map(|p| p.0)
                            .or_else(|| rerank::contextual::<false>(&words, *i));
                        let combined = rerank::lexical(src)
                            .filter(|p| p.1)
                            .map(|p| p.0)
                            .or_else(|| rerank::contextual_choice(&words, *i));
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
