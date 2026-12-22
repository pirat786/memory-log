"""
Benchmark Baseline (Zipf-only) vs Hybrid (SymSpell + pruned rubert-tiny2 ONNX INT8 MLM)
on real Russian human typos (RUSpellRU from ai-forever/sage), 200 unseen holdout sentences,
and live contextual typo probes on CPU.
"""

from __future__ import annotations

import io
import random
import re
import struct
import time
from collections import defaultdict
from pathlib import Path

import numpy as np
import onnxruntime as ort
import zstandard
from tokenizers import Tokenizer
from tokenizers.models import WordPiece
from tokenizers.pre_tokenizers import BertPreTokenizer

RU_WORD_RE = re.compile(r"^[а-яёА-ЯЁ]+$")
RU_ROWS = ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"]
ADJACENT: dict[str, set[str]] = defaultdict(set)
for r, row in enumerate(RU_ROWS):
    for c, ch in enumerate(row):
        for r2, row2 in enumerate(RU_ROWS):
            for c2, ch2 in enumerate(row2):
                if ch != ch2 and abs(r - r2) <= 1 and abs((c * 2 + r) - (c2 * 2 + r2)) <= 2:
                    ADJACENT[ch].add(ch2)


def damerau_levenshtein(a: str, b: str) -> int:
    n, m = len(a), len(b)
    if abs(n - m) > 2:
        return 3
    dp = [[0] * (m + 1) for _ in range(n + 1)]
    for i in range(n + 1):
        dp[i][0] = i
    for j in range(m + 1):
        dp[0][j] = j
    for i in range(1, n + 1):
        for j in range(1, m + 1):
            cost = 0 if a[i - 1] == b[j - 1] else 1
            v = min(dp[i - 1][j] + 1, dp[i][j - 1] + 1, dp[i - 1][j - 1] + cost)
            if i > 1 and j > 1 and a[i - 1] == b[j - 2] and a[i - 2] == b[j - 1]:
                v = min(v, dp[i - 2][j - 2] + 1)
            dp[i][j] = v
    return dp[n][m]


def load_dictionary(model_path: Path) -> dict[str, int]:
    with zstandard.ZstdDecompressor().stream_reader(io.BytesIO(model_path.read_bytes())) as reader:
        raw = reader.read()
    (zipf_len,) = struct.unpack_from("<I", raw, 5)
    ru_zipf = raw[9 : 9 + zipf_len].decode("utf-8")
    d: dict[str, int] = {}
    for line in ru_zipf.splitlines():
        parts = line.split()
        if len(parts) < 2:
            continue
        score = int(parts[0])
        for w in parts[1:]:
            d[w] = score
    return d


def build_symspell(d: dict[str, int]) -> dict[str, list[str]]:
    entries = sorted(((freq, w) for w, freq in d.items() if freq >= 280 and 4 <= len(w) <= 18), reverse=True)
    index: dict[str, list[str]] = {}
    for _, w in entries:
        for i in range(len(w)):
            k1 = w[:i] + w[i + 1 :]
            b1 = index.setdefault(k1, [])
            if len(b1) < 6 and w not in b1:
                b1.append(w)
            if len(w) >= 6:
                for j in range(i + 1, len(w)):
                    k2 = w[:i] + w[i + 1 : j] + w[j + 1 :]
                    b2 = index.setdefault(k2, [])
                    if len(b2) < 4 and w not in b2:
                        b2.append(w)
    return index


def get_candidates(word: str, d: dict[str, int], sym: dict[str, list[str]]) -> list[tuple[str, int, int, bool]]:
    seen: set[str] = set()
    cands: list[tuple[str, int, int, bool]] = []
    keys = [word]
    for i in range(len(word)):
        keys.append(word[:i] + word[i + 1 :])
        if len(word) >= 6:
            for j in range(i + 1, len(word)):
                keys.append(word[:i] + word[i + 1 : j] + word[j + 1 :])
    for k in keys:
        for entry in sym.get(k, ()):
            if entry in seen:
                continue
            seen.add(entry)
            dist = damerau_levenshtein(word, entry)
            if dist in (1, 2):
                adj = any(a != b and b in ADJACENT[a] for a, b in zip(word, entry))
                cands.append((entry, dist, d[entry], adj))
    # Sort by Zipf + adj - dist penalty, keep top 10
    cands.sort(key=lambda x: x[2] + (45 if x[3] else 0) - 180 * (x[1] - 1), reverse=True)
    return cands[:10]


class ContextReranker:
    def __init__(self, onnx_path: Path, vocab_path: Path):
        toks = [l.rstrip("\n") for l in vocab_path.read_text(encoding="utf-8").splitlines()]
        self.vocab = {t: i for i, t in enumerate(toks)}
        self.wt = Tokenizer(WordPiece(self.vocab, unk_token="[UNK]"))
        self.wt.pre_tokenizer = BertPreTokenizer()
        self.cls_id = self.vocab["[CLS]"]
        self.sep_id = self.vocab["[SEP]"]
        self.mask_id = self.vocab["[MASK]"]
        self.sess = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])

    def mlm_scores(self, tokens: list[str], mask_idx: int, candidates: list[str]) -> dict[str, float]:
        ids = [self.cls_id]
        mask_pos = -1
        for i, tok in enumerate(tokens):
            if i == mask_idx:
                mask_pos = len(ids)
                ids.append(self.mask_id)
            else:
                ids.extend(self.wt.encode(tok).ids)
        ids.append(self.sep_id)
        if mask_pos < 0 or len(ids) > 128:
            return {}
        arr = np.array([ids], dtype=np.int64)
        _, mlm_logits = self.sess.run(None, {"input_ids": arr, "attention_mask": np.ones_like(arr)})
        logits = mlm_logits[0, mask_pos]
        out: dict[str, float] = {}
        for c in candidates:
            sub = self.wt.encode(c).ids
            if sub:
                # Use exact token score if single subword, or discounted first-subword score
                out[c] = float(logits[sub[0]]) - (2.0 if len(sub) > 1 else 0.0)
        return out


def fix_sentence(
    text: str,
    d: dict[str, int],
    sym: dict[str, list[str]],
    reranker: ContextReranker | None,
    real_word_check: bool = False,
) -> str:
    raw_tokens = text.split()
    clean_tokens = [t.strip(".,!?;:—-\"()«»") for t in raw_tokens]
    out_tokens = list(raw_tokens)

    for idx, raw in enumerate(raw_tokens):
        core = clean_tokens[idx]
        if len(core) < 4 or not RU_WORD_RE.match(core):
            continue
        lower = core.lower()
        in_dict = lower in d or ("ё" in lower and lower.replace("ё", "е") in d)
        if in_dict:
            if real_word_check and reranker is not None and len(clean_tokens) >= 3:
                cands = get_candidates(lower, d, sym)
                cands_1 = [c for c in cands if c[1] == 1 and c[2] >= 420]
                if cands_1:
                    names = [lower] + [c[0] for c in cands_1[:5]]
                    scores = reranker.mlm_scores(clean_tokens, idx, names)
                    orig_s = scores.get(lower, -99.0)
                    best_c, best_s = max(((c[0], scores.get(c[0], -99.0)) for c in cands_1[:5]), key=lambda x: x[1])
                    if best_s - orig_s >= 7.0:
                        fixed = best_c.capitalize() if core[0].isupper() else best_c
                        out_tokens[idx] = raw.replace(core, fixed, 1)
            continue

        cands = get_candidates(lower, d, sym)
        if not cands:
            continue
        if reranker is None or len(cands) < 2:
            best_w = cands[0][0]
        else:
            s0 = cands[0][2] + (45 if cands[0][3] else 0) - 180 * (cands[0][1] - 1)
            s1 = cands[1][2] + (45 if cands[1][3] else 0) - 180 * (cands[1][1] - 1)
            top_single = [
                c
                for c in cands
                if c[1] == cands[0][1]
                and (s0 - (c[2] + (45 if c[3] else 0) - 180 * (c[1] - 1))) <= 180
                and len(reranker.wt.encode(c[0]).ids) == 1
            ]
            if len(top_single) >= 2 and s0 - s1 <= 180:
                scores = reranker.mlm_scores(clean_tokens, idx, [c[0] for c in top_single])
                best_w = max(
                    top_single,
                    key=lambda c: scores.get(c[0], -15.0) + 0.015 * c[2] + (0.8 if c[3] else 0.0),
                )[0]
            else:
                best_w = cands[0][0]
        fixed = best_w.capitalize() if core[0].isupper() else best_w
        out_tokens[idx] = raw.replace(core, fixed, 1)
    return " ".join(out_tokens)


def eval_pair_set(
    pairs: list[tuple[str, str]],
    label: str,
    d: dict[str, int],
    sym: dict[str, list[str]],
    reranker: ContextReranker,
) -> None:
    base_ok = hyb_ok = total_words = 0
    base_fp = hyb_fp = 0
    t0 = time.perf_counter()
    for src, gold in pairs:
        b_out = fix_sentence(src, d, sym, None)
        h_out = fix_sentence(src, d, sym, reranker)
        s_toks = [t.strip(".,!?;:—-\"()«»").lower() for t in src.split()]
        g_toks = [t.strip(".,!?;:—-\"()«»").lower() for t in gold.split()]
        b_toks = [t.strip(".,!?;:—-\"()«»").lower() for t in b_out.split()]
        h_toks = [t.strip(".,!?;:—-\"()«»").lower() for t in h_out.split()]
        if not (len(s_toks) == len(g_toks) == len(b_toks) == len(h_toks)):
            continue
        for s_w, g_w, b_w, h_w in zip(s_toks, g_toks, b_toks, h_toks):
            if s_w != g_w:
                total_words += 1
                if b_w == g_w:
                    base_ok += 1
                if h_w == g_w:
                    hyb_ok += 1
            else:
                if b_w != g_w:
                    base_fp += 1
                if h_w != g_w:
                    hyb_fp += 1
    dt = (time.perf_counter() - t0) * 1000.0 / max(1, len(pairs))
    print(f"\n=== {label} ({len(pairs)} sentences, {total_words} target typos, avg {dt:.1f} ms/sent) ===")
    print(f"  Baseline (Zipf-only)        : {base_ok}/{total_words} ({base_ok*100/max(1,total_words):.1f}%), false changes: {base_fp}")
    print(f"  Hybrid (+ rubert-tiny2 MLM) : {hyb_ok}/{total_words} ({hyb_ok*100/max(1,total_words):.1f}%), false changes: {hyb_fp}")


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    d = load_dictionary(root / "app" / "keyboard-model" / "ru_model.mlm")
    sym = build_symspell(d)
    reranker = ContextReranker(
        root / "tools" / "checkpoints" / "ru_context_int8.onnx",
        root / "tools" / "checkpoints" / "ru_context_vocab.txt",
    )

    # 1. RUSpellRU human-typo dataset from ai-forever/sage
    sage_src = root / "tools/checkpoints/benchmarks/sage/data/example_data/RUSpellRU/sources.txt"
    sage_dst = root / "tools/checkpoints/benchmarks/sage/data/example_data/RUSpellRU/corrections.txt"
    if sage_src.exists() and sage_dst.exists():
        srcs = sage_src.read_text(encoding="utf-8").splitlines()
        dsts = sage_dst.read_text(encoding="utf-8").splitlines()
        eval_pair_set(list(zip(srcs, dsts)), "RUSpellRU (real human typos)", d, sym, reranker)

    # 2. 200 unseen holdout sentences from ru_modern_corpus.txt with 1-2 edit typos
    corpus_file = root / "tools/checkpoints/ru_modern_corpus.txt"
    if corpus_file.exists():
        lines = corpus_file.read_text(encoding="utf-8").splitlines()
        holdout = lines[int(len(lines) * 0.95) : int(len(lines) * 0.95) + 200]
        rng = random.Random(99)
        pairs: list[tuple[str, str]] = []
        for sent in holdout:
            toks = sent.split()
            corrupted = []
            for tok in toks:
                core = tok.strip(".,!?;:—-\"()«»")
                if len(core) >= 5 and RU_WORD_RE.match(core) and rng.random() < 0.35:
                    ch = list(core)
                    i = rng.randrange(1, len(ch) - 1)
                    k = rng.randrange(3)
                    if k == 0:
                        ch.pop(i)
                    elif k == 1:
                        ch[i], ch[i + 1] = ch[i + 1], ch[i]
                    else:
                        ch.insert(i, ch[i])
                    corrupted.append(tok.replace(core, "".join(ch), 1))
                else:
                    corrupted.append(tok)
            pairs.append((" ".join(corrupted), sent))
        eval_pair_set(pairs, "Unseen Modern Russian Holdout", d, sym, reranker)

    # 3. Live probes
    print("\n=== Live Contextual Spelling Probes ===")
    for probe in [
        "ну занятые то ладно но именно проверка на оишкби как работает",
        "услджкнить",
        "препиняиния",
        "он назвад цену",
        "сделал шаг назвад",
        "он пивет код на ноутбуке",
        "пивет как дела",
        "изменить id на профиль а сборке при выборе компонента",
    ]:
        t0 = time.perf_counter()
        fixed = fix_sentence(probe, d, sym, reranker, real_word_check=True)
        dt = (time.perf_counter() - t0) * 1000.0
        print(f"  [{dt:4.1f} ms] {probe!r} -> {fixed!r}")


if __name__ == "__main__":
    main()
