"""
Export pruned 8k-vocab rubert-tiny2 checkpoint (tools/checkpoints/ru_context_best.pt)
to a single zstd-compressed INT8 binary file (app/keyboard-model/ru_neural.mln)
for pure-Rust inference inside memory-log.exe.
"""

from __future__ import annotations

import argparse
import os
import re
import struct
import subprocess
import tempfile
from pathlib import Path


MAGIC = b"MLRN"
VERSION = 1
MAX_POS = 128


def write_qmat(buf: bytearray, t: torch.Tensor, max_q: int = 15) -> None:
    import numpy as np

    arr = t.detach().cpu().float().numpy()
    rows, cols = arr.shape
    scales = np.maximum(np.abs(arr).max(axis=1) / float(max_q), 1e-8).astype("<f4")
    q = np.clip(np.rint(arr / scales[:, None]), -max_q, max_q).astype(np.int8)
    buf.extend(struct.pack("<II", rows, cols))
    buf.extend(scales.tobytes())
    buf.extend(q.tobytes())


def write_f32(buf: bytearray, t: torch.Tensor) -> None:
    arr = t.detach().cpu().float().numpy().astype("<f4")
    buf.extend(arr.tobytes())


def evaluate(root: Path, candidate: Path | None = None) -> tuple[int, int, int]:
    env = os.environ.copy()
    env.pop("ML_TEST_MODEL", None)
    if candidate is not None:
        env["ML_TEST_MODEL"] = str(candidate)
    env["ML_TEST_CORPUS"] = str(root / "tools/checkpoints/ru_modern_corpus.txt")
    check = subprocess.run(
        ["cargo", "test", "--offline", "-p", "ml-neural", "--lib", "--",
         "--include-ignored", "--nocapture", "--test-threads=1"],
        env=env, cwd=root, stdout=subprocess.PIPE, text=True, encoding="utf-8",
    )
    print(check.stdout)
    check.check_returncode()
    metrics = re.search(r"ML_METRICS (\d+) (\d+) (\d+)", check.stdout)
    if not metrics:
        raise RuntimeError("Missing embedded model metrics")
    return tuple(map(int, metrics.groups()))


def spelling() -> tuple[int, int]:
    check = subprocess.run(
        ["cargo", "test", "--offline", "-p", "memory-log", "typing::words::tests::spelling_holdout",
         "--", "--include-ignored", "--nocapture", "--test-threads=1"],
        cwd=Path(__file__).resolve().parents[1], stdout=subprocess.PIPE,
        text=True, encoding="utf-8",
    )
    print(check.stdout)
    check.check_returncode()
    metrics = re.search(r"ML_SPELLING (\d+) (\d+)", check.stdout)
    if not metrics:
        raise RuntimeError("Missing spelling metrics")
    return tuple(map(int, metrics.groups()))


def publish(root: Path, out_path: Path, compressed: bytes) -> None:
    baseline = evaluate(root)
    with tempfile.TemporaryDirectory(dir=out_path.parent) as tmp:
        candidate = Path(tmp) / out_path.name
        candidate.write_bytes(compressed)
        current = evaluate(root, candidate)
        if current[0] < baseline[0] or current[1] > baseline[1] or current[2] > baseline[2]:
            raise RuntimeError(f"Comma regression: {baseline} -> {current}")
        before = spelling()
        original = out_path.read_bytes()
        candidate.replace(out_path)
        try:
            after = spelling()
            if after[0] < before[0] or after[1] > before[1]:
                raise RuntimeError(f"Spelling regression: {before} -> {after}")
        except BaseException:
            candidate.write_bytes(original)
            candidate.replace(out_path)
            raise


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="Validate the shipped MLN without exporting")
    if parser.parse_args().check:
        evaluate(root)
        spelling()
        return

    import torch
    import zstandard

    ckpt_dir = root / "tools" / "checkpoints"
    out_path = root / "app" / "keyboard-model" / "ru_neural.mln"

    sd = torch.load(ckpt_dir / "ru_context_best.pt", map_location="cpu")
    vocab_text = (ckpt_dir / "ru_context_vocab.txt").read_text(encoding="utf-8")
    vocab_lines = [l.rstrip("\n") for l in vocab_text.splitlines() if l]

    vocab_size = len(vocab_lines)
    hidden = 312
    layers = 3
    heads = 12
    ff = 600

    buf = bytearray()
    buf.extend(MAGIC)
    buf.append(VERSION)
    buf.extend(struct.pack("<IIIIII", vocab_size, hidden, layers, heads, ff, MAX_POS))

    vocab_bytes = ("\n".join(vocab_lines) + "\n").encode("utf-8")
    buf.extend(struct.pack("<I", len(vocab_bytes)))
    buf.extend(vocab_bytes)

    # Embeddings (bake token_type_embeddings[0] into position_embeddings[:MAX_POS])
    write_qmat(buf, sd["base.bert.embeddings.word_embeddings.weight"])
    pos = sd["base.bert.embeddings.position_embeddings.weight"][:MAX_POS]
    tt0 = sd["base.bert.embeddings.token_type_embeddings.weight"][0:1]
    write_f32(buf, pos + tt0)
    write_f32(buf, sd["base.bert.embeddings.LayerNorm.weight"])
    write_f32(buf, sd["base.bert.embeddings.LayerNorm.bias"])

    # 3 Transformer encoder layers
    for i in range(layers):
        p = f"base.bert.encoder.layer.{i}"
        for part in ("query", "key", "value"):
            write_qmat(buf, sd[f"{p}.attention.self.{part}.weight"])
            write_f32(buf, sd[f"{p}.attention.self.{part}.bias"])
        write_qmat(buf, sd[f"{p}.attention.output.dense.weight"])
        write_f32(buf, sd[f"{p}.attention.output.dense.bias"])
        write_f32(buf, sd[f"{p}.attention.output.LayerNorm.weight"])
        write_f32(buf, sd[f"{p}.attention.output.LayerNorm.bias"])
        write_qmat(buf, sd[f"{p}.intermediate.dense.weight"])
        write_f32(buf, sd[f"{p}.intermediate.dense.bias"])
        write_qmat(buf, sd[f"{p}.output.dense.weight"])
        write_f32(buf, sd[f"{p}.output.dense.bias"])
        write_f32(buf, sd[f"{p}.output.LayerNorm.weight"])
        write_f32(buf, sd[f"{p}.output.LayerNorm.bias"])

    # Heads
    write_f32(buf, sd["comma_head.weight"])
    write_f32(buf, sd["comma_head.bias"])
    write_qmat(buf, sd["base.cls.predictions.transform.dense.weight"])
    write_f32(buf, sd["base.cls.predictions.transform.dense.bias"])
    write_f32(buf, sd["base.cls.predictions.transform.LayerNorm.weight"])
    write_f32(buf, sd["base.cls.predictions.transform.LayerNorm.bias"])
    write_qmat(buf, sd["base.cls.predictions.decoder.weight"])
    write_f32(buf, sd["base.cls.predictions.decoder.bias"])

    compressed = zstandard.ZstdCompressor(level=19).compress(bytes(buf))
    publish(root, out_path, compressed)
    print(f"Exported {out_path}: {len(compressed) // 1024} KB (raw {len(buf) // 1024} KB)")


if __name__ == "__main__":
    main()
