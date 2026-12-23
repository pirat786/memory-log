"""Additional spelling pairs, pinned to melsmm/spell-correction-ru on Hugging Face."""
import csv
import hashlib
import io
import re
import urllib.request

REVISION = "403eb959f72bf6b240c8a67a16772dd43d744ae2"
FILES = (
    ("spell_correction_30k.csv", "spell_correction_30k.csv", 10_379_660,
     "1e240441dd9d80286d9b853ef7c277cc19272c6690a1d7709893f0915ec9d114", "russian_gec_dataset"),
    ("synth-48m.csv", "synth_spell_correction_1m.csv", 48 * 1024**2,
     "6275ad116f87d6637337bc0ed572acefb81788c33475da4d85573ed637e06b7c", "mixed_raw"),
)


def examples(folder):
    for filename, remote, size, digest, source in FILES:
        path = folder / filename
        if path.exists():
            data = path.read_bytes()
        else:
            url = f"https://huggingface.co/datasets/melsmm/spell-correction-ru/resolve/{REVISION}/{remote}"
            request = urllib.request.Request(url, headers={"Range": f"bytes=0-{size-1}"})
            with urllib.request.urlopen(request, timeout=90) as response:
                data = response.read(size)
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"Dataset checksum mismatch: {filename}")
        if not path.exists():
            path.write_bytes(data)
        if remote != filename:
            # Drop a partial CSV record at the byte-range boundary.
            data = data[:data.rfind(b"\n") + 1]
        for row in csv.DictReader(io.StringIO(data.decode("utf-8"))):
            if row["source"] == source:
                yield source, row["text_corrupt"].lower(), row["text"].lower()


def neighbors(words, i, edge):
    return (words[i-1].strip(edge) if i else "",
            words[i+1].strip(edge) if i+1 < len(words) else "")


def extend(folder, docs, reserved, splits, word_pattern, edge, contexts, training_contexts=None):
    groups = {"real": set(), "synthetic": set(), "fresh": set()}
    for source, noisy, clean in examples(folder):
        keys = {re.sub("[^а-яё]", "", s) for s in (noisy, clean)}
        if "" in keys or keys & docs:
            continue
        docs.update(keys)
        a, b = noisy.split(), clean.split()
        if len(a) != len(b):
            continue
        group = "synthetic" if source == "mixed_raw" else "real"
        if group == "real" and hashlib.sha256(clean.encode()).digest()[0] % 5 == 0:
            group = "fresh"
        for i, (src, dst) in enumerate(zip(a, b)):
            src, dst = src.strip(edge), dst.strip(edge)
            if word_pattern.fullmatch(src) and word_pattern.fullmatch(dst):
                groups[group].add((src, dst))
                if training_contexts is not None and group != "fresh":
                    training_contexts.setdefault((src, dst), neighbors(a, i, edge))
                if group == "fresh" and contexts is not None:
                    start = max(i-5, 0)
                    ctx = [token.strip(edge) for token in a[start:i+6]]
                    contexts.setdefault(("GEC-test", src, dst), (ctx, i-start))
    splits["GEC-test"] = sorted(groups.pop("fresh"))
    reserved.update(w for w, _ in splits["GEC-test"])
    splits["train"] = [(w, t) for w, t in splits["train"] if w not in reserved]
    reserved.update(w for w, _ in splits["train"] + splits["validation"])
    for group, pairs in groups.items():
        splits[group] = sorted((w, t) for w, t in pairs if w not in reserved)
        reserved.update(w for w, _ in splits[group])
    print("Unique token pairs:", {k: len(v) for k, v in splits.items()})
