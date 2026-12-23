"""Fit a lightweight spelling fallback on train-only examples and local word counts."""

import argparse
import json
import math
import re
from collections import Counter

import numpy as np
import zstandard

from train_pairs import OUT, ROOT, datasets, features, logistic_weights

CACHE = OUT / "compact_samples.json"
COUNTS = OUT / "compact_counts.json"


def build_training_data():
    neighbors = {}
    splits = datasets(training_contexts=neighbors)
    groups = ("train", "real", "synthetic", "validation", "calibration")
    words = {a for group in groups for a, _ in splits[group]}
    lookup = features(words, lexical=True)
    samples = {}
    for group in groups:
        rows = []
        for src, dst in splits[group]:
            prior, candidates = lookup[src]
            if not prior and candidates and not candidates[0][1][22]:
                rows.append((src, dst, neighbors[src, dst], candidates))
        samples[group] = rows
        print(group, len(rows), sum(s != t for s, t, _, _ in rows))
    CACHE.write_text(json.dumps(samples, ensure_ascii=False), encoding="utf-8")


def build_counts():
    freq = Counter()
    suffixes = Counter()
    with (ROOT / "tools/checkpoints/ru_modern_corpus.txt").open(encoding="utf-8") as f:
        lines = [line.lower() for line in f if line.strip()]
    for line in lines[:int(0.94 * len(lines))]:
        tokens = re.findall(r"\b[а-яё]+\b", line)
        freq.update(tokens)
        freq.update(a + " " + b for a, b in zip(tokens, tokens[1:]))
        suffixes.update(a + " *" + b[-2:] for a, b in zip(tokens, tokens[1:]) if len(b) >= 5)
    freq.update({k: v for k, v in suffixes.items() if v >= 8 and v >= 0.08 * freq[k.split()[0]]})
    print("Corpus entries by minimum frequency:", [(n, sum(v >= n for v in freq.values()))
                                                    for n in (1, 2, 3, 5)])
    COUNTS.write_text(json.dumps({k: v for k, v in freq.items() if v >= 2},
                                 ensure_ascii=False), encoding="utf-8")


def key(text):
    value = 14695981039346656037
    for byte in text.encode("utf-8"):
        value = ((value ^ byte) * 1099511628211) & ((1 << 64) - 1)
    return value >> 8


def bucket(count):
    return round(12 * math.log1p(count))


def export(counts, weights, threshold):
    # One 56-bit fingerprint and one logarithmic count per entry.
    entries = sorted((key(k) << 8) | bucket(v) for k, v in counts.items())
    if any(a >> 8 == b >> 8 for a, b in zip(entries, entries[1:])):
        raise ValueError("Duplicate context fingerprint")
    data = np.asarray(entries, dtype="<u8").tobytes()
    model = ROOT / "app/keyboard-model"
    (model / "ru_context.zst").write_bytes(zstandard.ZstdCompressor(level=12).compress(data))
    config = dict(weights=weights.tolist(), threshold=threshold)
    (model / "ru_context.json").write_text(json.dumps(config, indent=2)+"\n", encoding="utf-8")


def matrix(samples, counts):
    def freq(text):
        return bucket(counts.get(text, 0)) / 12
    rows = []
    for src, dst, (left, right), candidates in samples:
        for word, x in candidates:
            support = freq(left + " " + word) + freq(word + " " + right)
            if not support and len(right) >= 5:
                support = min(1.5, freq(word + " *" + right[-2:]))
            gap = x[2] - max((other[2] for w, other in candidates if w != word), default=x[2])
            values = x + [len(candidates) == 1, gap, freq(src), freq(word),
                          support > 0, min(support, 4)]
            rows.append((values, word == dst))
    x, y = zip(*rows)
    return np.array(x), np.array(y)


def fit(samples, counts):
    batches = []
    for group, mass in (("train", 0.55), ("real", 0.10), ("synthetic", 0.35)):
        x, y = matrix(samples[group], counts)
        batches.append((x, y, np.full(len(y), 3000 * mass / len(y))))
    x, y, mass = [np.concatenate(arrays) for arrays in zip(*batches)]
    weights = logistic_weights(x, y, mass, 3)
    # Sparse typo labels underweight direct evidence from repeated word sequences.
    weights[-2] += 1.3
    weights[-1] += 0.9
    return weights


def evaluate(samples, counts, weights):
    x, y = matrix(samples, counts)
    scores = x @ weights
    offset = 0
    choices = []
    for src, dst, (left, _), candidates in samples:
        idx = range(offset, offset+len(candidates))
        offset += len(candidates)
        best = max(idx, key=scores.__getitem__)
        second = max((scores[i] for i in idx if i != best), default=-100)
        f = x[best]
        word = candidates[best-idx.start][0]
        reliable = (not f[27] and (len(src) >= 5 or f[6])
                    and (not f[7] or f[23] or (bucket(counts.get(left, 0))/12 <= 6.92
                         and counts.get(left + " " + word, 0)))
                    and (not f[8] or f[10] or f[11] or f[-1] >= 3)
                    and (f[-1] or f[18] or f[9] or f[24] or f[11]))
        if reliable and scores[best] - second >= 0.65 and not (f[14] or f[15]):
            choices.append((scores[best], y[best], src == dst))
    for threshold in np.arange(0, 2.6, 0.2):
        accepted = [(ok, clean) for s, ok, clean in choices if s >= threshold]
        hits = sum(int(ok) for ok, _ in accepted)
        print(f"{threshold:.1f}: {hits} correct, {len(accepted)-hits} wrong, "
              f"{sum(clean for _, clean in accepted)} broken")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cached", action="store_true")
    parser.add_argument("--export", type=float, metavar="THRESHOLD")
    args = parser.parse_args()
    if args.export is not None and not math.isfinite(args.export):
        parser.error("threshold must be finite")
    OUT.mkdir(parents=True, exist_ok=True)
    if not args.cached:
        build_counts()
        build_training_data()
    samples = json.loads(CACHE.read_text(encoding="utf-8"))
    counts = json.loads(COUNTS.read_text(encoding="utf-8"))
    weights = fit(samples, counts)
    evaluate(samples["validation"] + samples["calibration"], counts, weights)
    if args.export is not None:
        export(counts, weights, args.export)


if __name__ == "__main__":
    main()
