"""Compare lexical corrections with the selected context model on fixed test data."""

import argparse
import json
import random
import re
from collections import Counter

from train_pairs import OUT, benchmark_rows

ROOT = OUT.parent
ROWS = ("йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю")
KEYS = {ch: (row, col * 2 + row) for row, keys in enumerate(ROWS)
        for col, ch in enumerate(keys)}
ADJACENT = {ch: [other for other, (r, c) in KEYS.items()
                 if ch != other and abs(row-r) <= 1 and abs(col-c) <= 2]
            for ch, (row, col) in KEYS.items()}


def corrupt(word, rng):
    # Preserve the original random sequence so old and new reports remain comparable.
    if rng.random() < 0.4:
        return word
    i = rng.randrange(len(word))
    c = word[i]
    left, right = word[:i], word[i+1:]
    kind = rng.randrange(5)
    if kind == 0:
        return left + right
    if kind == 1 and right and right[0] != c:
        return left + right[0] + c + right[1:]
    extra = c if kind == 2 else rng.choice(ADJACENT.get(c, "е"))
    return left + extra + (c if kind in (2, 3) else "") + right


def held_out_lines():
    with (ROOT / "ru_modern_corpus.txt").open(encoding="utf-8") as corpus:
        lines = [line.lower() for line in corpus if line.strip()]
    return lines[int(0.95 * len(lines)):]


def holdout(count=20000):
    rng = random.Random(202612)
    # Keep both versions of the same word in the exact same five-word context.
    pool = []
    for line in held_out_lines():
        tokens = re.findall(r"\b[а-яё]+\b", line)
        if len(tokens) > 1:
            pool.extend((tokens, i) for i, w in enumerate(tokens) if 5 <= len(w) <= 23)
    rng.shuffle(pool)
    clean, noisy = [], []
    seen = set()
    for tokens, i in pool:
        context = tokens[max(0, i-5):i+6]
        pos = min(i, 5)
        key = (tuple(context), pos)
        if key in seen:
            continue
        seen.add(key)
        gold = tokens[i]
        src = gold
        while src == gold:
            src = corrupt(gold, rng)
        clean.append((gold, gold, (context, pos)))
        modified = context.copy()
        modified[pos] = src
        noisy.append((src, gold, (modified, pos)))
        if len(clean) == count:
            break
    print(f"Additional matched contexts: {len(clean)}")
    return {"synthetic": noisy, "clean": clean}


def difficult_cases():
    """Keep the original benchmark intact and measure each new edit type separately."""
    rng = random.Random(177)
    buckets = {k: {} for k in ("missing-space", "double-slip", "triple-key")}
    for line in held_out_lines():
        words = line.split()
        for i, raw in enumerate(words):
            gold = raw.strip('.,?!:;«»"()')
            if not re.fullmatch("[а-яё]{3,18}", gold):
                continue
            start = max(i - 5, 0)
            pos = i - start

            def add(group, src, dst, width=1):
                context = words[start:i] + [src] + words[i+width:i+width+5]
                key = (tuple(context), pos)
                buckets[group][key] = (src, dst, (context, pos))

            if i + 1 < len(words) and raw.endswith(gold):
                right = words[i+1].rstrip('.,?!:;«»"()')
                if re.fullmatch("[а-яё]{3,18}", right) and len(gold + right) <= 24:
                    add("missing-space", gold + right, gold + " " + right, 2)
            if 6 <= len(gold) <= 12:
                swaps = [j for j in range(1, len(gold)-1) if gold[j] != gold[j+1]]
                for j in rng.sample(swaps, min(3, len(swaps))):
                    indices = [k for k in range(1, len(gold)-1) if k not in (j, j+1)]
                    k = rng.choice(indices)
                    chars = list(gold)
                    chars[j], chars[j+1] = chars[j+1], chars[j]
                    chars[k] = rng.choice(ADJACENT.get(chars[k], "е"))
                    add("double-slip", "".join(chars), gold)
            for j in range(1, len(gold)-1):
                if gold[j] not in "аеёиоуыэюя" and gold[j] not in (gold[j-1], gold[j+1]):
                    add("triple-key", gold[:j] + gold[j]*3 + gold[j+1:], gold)
    return {name: rng.sample(list(items.values()), min(len(items), 60000))
            for name, items in buckets.items()}


def measure(rows, choices):
    stats = {name: Counter(correct=0, wrong=0, broken=0, missed=0)
             for name in ("lexical", "shipped")}
    for (word, gold, _), (lexical, shipped) in zip(rows, choices, strict=True):
        edits = {"lexical": lexical, "shipped": shipped}
        for name, pred in edits.items():
            if pred and pred != word:
                stats[name]["correct" if pred == gold else "wrong"] += 1
                stats[name]["broken"] += int(word == gold)
            elif word != gold:
                stats[name]["missed"] += 1
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rubert", action="store_true", help="Benchmark the previous INT8 model")
    parser.add_argument("--difficult", action="store_true", help="Include merged words and multiple slips")
    parser.add_argument("--context-only", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    timings = {}
    report = {}
    official = {}
    extra = holdout()
    if args.difficult:
        extra.update(difficult_cases())
    for key, rows, choices in benchmark_rows(ablation=True, extra=extra,
                                             compact=not args.rubert, timings=timings):
        print(key, len(rows), "evaluated", flush=True)
        stats = measure(rows, choices)
        report[key] = dict(total=len(rows), errors=sum(a != b for a, b, _ in rows), models=stats)
        if key.endswith("-test"):
            for name, values in stats.items():
                official.setdefault(name, Counter()).update(values)
        else:
            print(key, stats)
    print("Official totals", official)
    print("Total cases", sum(row["total"] for row in report.values()))
    print("Benchmark seconds (excluding build):", round(sum(timings.values()), 3))
    name = "rubert" if args.rubert else "compact"
    (ROOT / f"typing_context_{name}.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
