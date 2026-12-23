"""Train a candidate lexical reranker or check the embedded version with --compare.

Source: Martynov et al., https://huggingface.co/datasets/ai-forever/spellcheck_benchmark
Run with Python 3.10+ and numpy. Downloads only pinned, checksum-verified JSONL.
Training writes only to tools/checkpoints. Review the candidate before embedding.
"""
import hashlib
import json
import re
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

import numpy as np
import extra_pairs

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "tools/checkpoints/spell-pairs"
REV = "3395aa540689e4393c3e18d063e73a5b99d7f047"
FILES = {
    "GitHubTypoCorpusRu-test": "d4164a611083ae915da2fe39b6e47cd6bff5bb3882a34518111fbce05147ac90",
    "MultidomainGold-test": "2c47560599de3ac3e2d644abd40d413c9d5480837ebbf9b7c4c2c064029427c0",
    "RUSpellRU-test": "e6435c9b0d0b78efea114856f9ba3ea7f89e3733d293e247edbb407b5f64d9c9",
    "RUSpellRU-train": "fb0eee97d0a4c6fe5d807ffe3888554bc6e88396b2acec3272b11884dd57e90b",
    "MultidomainGold-train": "e9317ef8b96b050df7dc9b6d40c921aca498b7cf6e41727fcbb21683baabe7c5",
}
WORD = re.compile("[а-яё]{4,24}")
EDGE = ".,?!:;«»()[]\"'…—"


def read_rows(key):
    expected = FILES[key]
    path = OUT / (key + ".json")
    if path.exists():
        data = path.read_bytes()
    else:
        name = key.replace("-", "/")
        url = f"https://huggingface.co/datasets/ai-forever/spellcheck_benchmark/resolve/{REV}/data/{name}.json"
        with urllib.request.urlopen(url, timeout=60) as response:
            data = response.read(12_000_000)
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"Dataset checksum mismatch: {key}")
    if not path.exists():
        path.write_bytes(data)
    for line in data.splitlines():
        obj = json.loads(line)
        yield obj["source"].lower(), obj["correction"].lower()


def datasets(contexts=None, training_contexts=None):
    # Reserve test documents first, then the legacy SAGE fixture (RUSpellRU train).
    docs, reserved, splits = set(), set(), {}
    for key in FILES:
        pairs = set()
        kept = 0
        for source, gold in read_rows(key):
            keys = {re.sub("[^а-яё]", "", s) for s in (source, gold)}
            if "" in keys or keys & docs:
                continue
            docs.update(keys)
            kept += 1
            left, right = source.split(), gold.split()
            if len(left) != len(right):
                continue
            for i, (a, b) in enumerate(zip(left, right)):
                a, b = a.strip(EDGE), b.strip(EDGE)
                if WORD.fullmatch(a) and WORD.fullmatch(b):
                    pairs.add((a, b))
                    if training_contexts is not None and key.endswith("-train"):
                        training_contexts.setdefault((a, b), extra_pairs.neighbors(left, i, EDGE))
                    if contexts is not None and key.endswith("-test"):
                        start = max(i - 5, 0)
                        words = [token.strip(EDGE) for token in left[start:i+6]]
                        contexts.setdefault((key, a, b), (words, i - start))
        print(f"{key}: {kept} distinct documents, {len(pairs)} token pairs")
        if training_contexts is not None and key == "RUSpellRU-train":
            splits["calibration"] = sorted((w, t) for w, t in pairs if w not in reserved)
        if key == "MultidomainGold-train":
            splits["train"], splits["validation"] = [], []
            for word, target in sorted(pairs):
                if word not in reserved:
                    bucket = hashlib.sha256(word.encode()).digest()[0] % 5
                    splits["train" if bucket else "validation"].append((word, target))
        else:
            reserved.update(word for word, _ in pairs)
            if key.endswith("-test"):
                splits[key] = sorted(pairs)
    extra_pairs.extend(OUT, docs, reserved, splits, WORD, EDGE, contexts, training_contexts)
    return splits


def build(*, compact=True):
    flags = ["--no-default-features"] if compact else ["--features", "rubert"]
    subprocess.run(["cargo", "build", "--release", "--offline", "-p", "memory-log",
                    "--example", "spell_features", *flags], cwd=ROOT, check=True)
    exe = ROOT / "target/release/examples/spell_features"
    if sys.platform == "win32":
        exe = exe.with_suffix(".exe")
    return exe


def features(words, *, lexical=False):
    exe = build()
    args = [exe, "--lexical"] if lexical else [exe]
    output = subprocess.run(args, input="\n".join(sorted(words)) + "\n", encoding="utf-8",
                            stdout=subprocess.PIPE, check=True).stdout
    return {word: (base, rows) for word, base, rows in map(json.loads, output.splitlines())}


def benchmark_rows(model_path=ROOT / "app/keyboard-model/ru_neural.mln", *, ablation=False,
                   extra=None, compact=True, timings=None):
    """Yield the actual embedded decisions in each official test context."""
    contexts = {}
    datasets(contexts)
    exe = build(compact=compact)
    # Restoring a model with its old mtime can leave Cargo's include_bytes! stale.
    binary = exe.read_bytes()
    if compact:
        if model_path.read_bytes() in binary:
            raise RuntimeError("Compact benchmark unexpectedly includes RuBERT")
        model_path = ROOT / "app/keyboard-model/ru_context.zst"
        if model_path.with_suffix(".json").read_bytes() not in binary:
            raise RuntimeError("Stale embedded context coefficients")
    weights = model_path.read_bytes()
    if not weights or weights not in binary:
        raise RuntimeError(f"Stale embedded weights: touch {model_path} and rebuild spell_features")
    tests = {key: [(a, b, ctx) for (k, a, b), ctx in contexts.items() if k == key]
             for key in (*FILES, "GEC-test") if key.endswith("-test")}
    if extra:
        tests.update(extra)
    for key, rows in tests.items():
        data = json.dumps([ctx for _, _, ctx in rows])
        started = time.perf_counter()
        choices = json.loads(subprocess.run([exe, "--ablation" if ablation else "--compare"], input=data,
                            encoding="utf-8", stdout=subprocess.PIPE, check=True).stdout)
        assert len(rows) == len(choices)
        if timings is not None:
            timings[key] = time.perf_counter() - started
        yield key, rows, choices


def compare(model_path=ROOT / "app/keyboard-model/ru_neural.mln"):
    """Compare embedded word decisions in the same source contexts, without Windows UI."""
    report = {}
    for key, rows, choices in benchmark_rows(model_path):
        report[key] = {}
        for idx, name in enumerate(("before", "combined")):
            edits = [(a, b, pair[idx]) for (a, b, _), pair in zip(rows, choices) if pair[idx]]
            correct = sum(pred == b for a, b, pred in edits)
            report[key][name] = dict(correct=correct, wrong=len(edits)-correct,
                                    changed_clean=sum(a == b for a, b, pred in edits))
        transitions = [(old == b, new == b) for (_, b, _), (old, new) in zip(rows, choices)]
        report[key]["gained"] = transitions.count((False, True))
        report[key]["lost"] = transitions.count((True, False))
        print(key, len(rows), report[key], flush=True)
    (OUT / "comparison.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    correct = sum(row["combined"]["correct"] for row in report.values())
    wrong = sum(row["combined"]["wrong"] for row in report.values())
    print(f"Precision: {correct}/{correct + wrong} = {correct / max(1, correct + wrong):.2%}")
    for metric in ("correct", "wrong", "changed_clean"):
        delta = sum(r["combined"][metric] - r["before"][metric] for r in report.values())
        if (metric == "correct" and delta < 0) or (metric != "correct" and delta > 0):
            raise SystemExit(f"Aggregate regression: {metric} changed by {delta}")


def fit(batches):
    # Regularized logistic regression on candidate correctness, no word IDs.
    x, y, mass = zip(*[(values, int(word == gold), weight / len(batches[group]))
                       for group, weight in (("train", 0.60), ("real", 0.20), ("synthetic", 0.20))
                       for gold, _, rows in batches[group] for word, values in rows])
    x, y, mass = np.asarray(x), np.asarray(y), 5000 * np.asarray(mass)
    return logistic_weights(x, y, mass, 2)


def logistic_weights(x, y, mass, regularization):
    w = np.zeros(x.shape[1])
    penalty = np.eye(len(w)) * regularization
    penalty[0, 0] = 0
    for _ in range(25):
        p = 1 / (1 + np.exp(-x @ w))
        hessian = (x.T * (mass * p * (1 - p))) @ x + penalty
        delta = np.linalg.solve(hessian, x.T @ (mass * (p - y)) + penalty @ w)
        w -= delta
        if np.linalg.norm(delta) < 1e-7:
            break
    return w


def score(samples, weights, threshold, limit=None):
    good = bad = false_edits = 0
    predictions = []
    for gold, base, rows in samples:
        choice = base
        value = 0
        if weights is not None:
            value, word = max((np.dot(x, weights), w) for w, x in rows)
            choice = word if value >= threshold else None
        if choice:
            predictions.append((value, choice, gold))
    # Stable ties preserve input order, never sort on the reference label.
    predictions.sort(key=lambda row: row[0], reverse=True)
    for _, choice, gold in predictions[:limit]:
        good += choice == gold
        bad += choice != gold
        false_edits += gold is None
    return dict(correct=good, wrong=bad, changed_clean=false_edits)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    if sys.argv[1:] == ["--compare"]:
        compare()
        return
    splits = datasets()
    lookup = features({a for pairs in splits.values() for a, _ in pairs})
    batches = {key: [(b if a != b else None, *lookup[a]) for a, b in pairs if lookup[a][1]]
               for key, pairs in splits.items()}
    w = fit(batches)
    val = batches["validation"]
    # Prefer correct high-confidence replacements and penalize silent mistakes.
    def utility(t):
        result = score(val, w, t)
        return result["correct"] - 10 * result["wrong"], -result["wrong"], t
    threshold = max([i / 10 for i in range(0, 101)], key=utility)
    # Freeze a second threshold at the baseline replacement volume on validation only.
    volume = sum(base is not None for _, base, _ in val)
    ranked = sorted((max(np.dot(x, w) for _, x in rows) for _, _, rows in val), reverse=True)
    balanced = (ranked[volume - 1] + ranked[volume]) / 2
    report = {}
    for key, batch in batches.items():
        base = score(batch, None, 0)
        limit = base["correct"] + base["wrong"]
        report[key] = dict(examples=len(batch), baseline=base, candidate=score(batch, w, threshold),
                           balanced=score(batch, w, balanced),
                           matched_count=score(batch, w, -np.inf, limit))
        print(key, report[key])
    # Pin ln(3) for reproducible exports across platform math libraries.
    candidate = dict(revision=REV, extra_revision=extra_pairs.REVISION,
                     weights=w.tolist(), threshold=threshold, min_logit=1.0986122886681096)
    (OUT / "ru_pairs.json").write_text(json.dumps(candidate, indent=2) + "\n", encoding="utf-8")
    artifact = dict(candidate, balanced_threshold=balanced, metrics=report)
    (OUT / "experimental.json").write_text(json.dumps(artifact, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
