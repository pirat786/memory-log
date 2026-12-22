# /// script
# requires-python = ">=3.10"
# dependencies = ["torch", "transformers", "tokenizers", "onnx", "onnxruntime", "onnxscript", "zstandard"]
# ///
"""
Fine-tune cointegrated/rubert-tiny2 on RTX 4060 for:
  1. Contextual Russian comma placement (token-level binary head; never alters words/numbers/English)
  2. Contextual candidate disambiguation via the pretrained MLM head
Then prune vocabulary to 16,384 tokens, export to ONNX INT8, and benchmark on CPU
including the real records from components_inventory.sqlite3.
"""

from __future__ import annotations

import argparse
import math
import random
import re
import sqlite3
import time
from collections import Counter
from pathlib import Path

import numpy as np
import onnxruntime as ort
import torch
import torch.nn as nn
import zstandard
from onnxruntime.quantization import QuantType, quantize_dynamic
from tokenizers import Tokenizer
from tokenizers.models import WordPiece
from tokenizers.pre_tokenizers import BertPreTokenizer
from transformers import AutoModelForMaskedLM, AutoTokenizer

MODEL_NAME = "cointegrated/rubert-tiny2"
PRUNED_VOCAB = 16_384


class RuContextModel(nn.Module):
    def __init__(self, base_mlm: nn.Module):
        super().__init__()
        self.base = base_mlm
        hidden = base_mlm.config.hidden_size
        self.comma_head = nn.Linear(hidden, 2)

    def forward(
        self, input_ids: torch.Tensor, attention_mask: torch.Tensor
    ) -> tuple[torch.Tensor, torch.Tensor]:
        seq_out = self.base.bert(
            input_ids=input_ids, attention_mask=attention_mask, return_dict=False
        )[0]
        return self.comma_head(seq_out), self.base.cls(seq_out)


def parse_comma_words(sentence: str, rng: random.Random, drop_end_punct: bool) -> tuple[list[str], list[int]]:
    if drop_end_punct and sentence.endswith((".", "!", "?")) and rng.random() < 0.50:
        sentence = sentence[:-1].rstrip()
    words: list[str] = []
    labels: list[int] = []
    for raw in sentence.split():
        if raw == ",":
            if labels:
                labels[-1] = 1
            continue
        has_comma = raw.endswith(",")
        w = raw[:-1] if has_comma else raw
        if not w:
            continue
        words.append(w)
        labels.append(1 if has_comma else 0)
    return words, labels


def encode_words(
    tokenizer, words: list[str], word_labels: list[int], max_len: int = 96
) -> tuple[list[int], list[int], list[tuple[int, str]]]:
    cls_id = tokenizer.cls_token_id
    sep_id = tokenizer.sep_token_id
    ids = [cls_id]
    labels = [-100]
    spans: list[tuple[int, str]] = []
    for w, lbl in zip(words, word_labels):
        sub = tokenizer.encode(w, add_special_tokens=False)
        if not sub:
            continue
        if len(ids) + len(sub) + 1 > max_len:
            break
        ids.extend(sub)
        labels.extend([-100] * (len(sub) - 1) + [lbl])
        spans.append((len(ids) - 1, w))
    ids.append(sep_id)
    labels.append(-100)
    return ids, labels, spans


class PrunedTokenizer:
    def __init__(self, vocab_tokens: list[str]):
        vocab = {tok: i for i, tok in enumerate(vocab_tokens)}
        self.wt = Tokenizer(WordPiece(vocab, unk_token="[UNK]"))
        self.wt.pre_tokenizer = BertPreTokenizer()
        self.pad_token_id = vocab["[PAD]"]
        self.unk_token_id = vocab["[UNK]"]
        self.cls_token_id = vocab["[CLS]"]
        self.sep_token_id = vocab["[SEP]"]
        self.mask_token_id = vocab["[MASK]"]

    def encode(self, text: str, add_special_tokens: bool = True) -> list[int]:
        if "[MASK]" in text:
            ids: list[int] = []
            parts = text.split("[MASK]")
            for idx, part in enumerate(parts):
                if part:
                    ids.extend(self.wt.encode(part).ids)
                if idx + 1 < len(parts):
                    ids.append(self.mask_token_id)
        else:
            ids = self.wt.encode(text).ids
        if add_special_tokens:
            return [self.cls_token_id] + ids + [self.sep_token_id]
        return ids

    def __call__(self, text: str, return_tensors: str = "np") -> dict[str, np.ndarray]:
        ids = self.encode(text, add_special_tokens=True)
        arr = np.array([ids], dtype=np.int64)
        return {"input_ids": arr, "attention_mask": np.ones_like(arr)}


def prune_vocab(
    base_mlm: nn.Module,
    tokenizer,
    corpus_lines: list[str],
    out_dir: Path,
    keep: int = PRUNED_VOCAB,
) -> PrunedTokenizer:
    counts: Counter[int] = Counter()
    for line in corpus_lines[:40_000]:
        for tid in tokenizer.encode(line, add_special_tokens=False):
            counts[tid] += 1

    # Always keep special tokens 0..5 ([PAD]=0, [UNK]=1, [CLS]=2, [SEP]=3, [MASK]=4) in exact order
    kept_set: list[int] = []
    seen: set[int] = set()
    for tid in [
        tokenizer.pad_token_id,
        tokenizer.unk_token_id,
        tokenizer.cls_token_id,
        tokenizer.sep_token_id,
        tokenizer.mask_token_id,
    ]:
        if tid is not None and tid not in seen:
            seen.add(tid)
            kept_set.append(tid)

    vocab_inv = {v: k for k, v in tokenizer.get_vocab().items()}
    for tid, tok in vocab_inv.items():
        if len(tok) == 1 and tid not in seen:
            seen.add(tid)
            kept_set.append(tid)

    for tid, _ in counts.most_common():
        if len(kept_set) >= keep:
            break
        if tid not in seen:
            seen.add(tid)
            kept_set.append(tid)

    for tid in range(tokenizer.vocab_size):
        if len(kept_set) >= keep:
            break
        if tid not in seen:
            seen.add(tid)
            kept_set.append(tid)

    idx_t = torch.tensor(kept_set, dtype=torch.long)
    old_emb = base_mlm.bert.embeddings.word_embeddings
    new_emb = nn.Embedding(keep, old_emb.embedding_dim, padding_idx=0)
    new_emb.weight.data.copy_(old_emb.weight.data[idx_t])
    base_mlm.bert.embeddings.word_embeddings = new_emb

    old_dec = base_mlm.cls.predictions.decoder
    new_dec = nn.Linear(old_dec.in_features, keep, bias=True)
    new_dec.weight.data.copy_(old_dec.weight.data[idx_t])
    new_dec.bias.data.copy_(old_dec.bias.data[idx_t])
    base_mlm.cls.predictions.decoder = new_dec
    base_mlm.cls.predictions.bias = new_dec.bias
    base_mlm.config.vocab_size = keep

    vocab_path = out_dir / "ru_context_vocab.txt"
    vocab_tokens = [vocab_inv[tid] for tid in kept_set]
    vocab_path.write_text("\n".join(vocab_tokens) + "\n", encoding="utf-8")
    print(f"Pruned vocab: {len(vocab_inv)} -> {keep} tokens ({vocab_path})")
    return PrunedTokenizer(vocab_tokens)


def export_onnx_int8(model: RuContextModel, out_dir: Path) -> Path:
    model_cpu = model.to("cpu").eval()
    dummy_ids = torch.ones((1, 24), dtype=torch.long)
    dummy_mask = torch.ones((1, 24), dtype=torch.long)
    fp32_path = out_dir / "ru_context_fp32.onnx"
    int8_path = out_dir / "ru_context_int8.onnx"

    torch.onnx.export(
        model_cpu,
        (dummy_ids, dummy_mask),
        fp32_path,
        input_names=["input_ids", "attention_mask"],
        output_names=["comma_logits", "mlm_logits"],
        dynamic_axes={
            "input_ids": {0: "b", 1: "s"},
            "attention_mask": {0: "b", 1: "s"},
            "comma_logits": {0: "b", 1: "s"},
            "mlm_logits": {0: "b", 1: "s"},
        },
        opset_version=17,
        dynamo=False,
    )
    quantize_dynamic(fp32_path, int8_path, weight_type=QuantType.QInt8)
    fp32_path.unlink(missing_ok=True)
    raw_kb = int8_path.stat().st_size // 1024
    zstd_kb = len(zstandard.ZstdCompressor(level=19).compress(int8_path.read_bytes())) // 1024
    print(f"Exported ONNX INT8: {int8_path} ({raw_kb} KB, zstd {zstd_kb} KB)")
    return int8_path


def apply_commas(
    sess: ort.InferenceSession,
    tokenizer,
    text: str,
    threshold: float = 0.70,
) -> tuple[str, float]:
    t0 = time.perf_counter()
    words = text.split()
    if len(words) < 3:
        return text, (time.perf_counter() - t0) * 1000.0
    ids, _, spans = encode_words(tokenizer, words, [0] * len(words), max_len=96)
    inp = np.array([ids], dtype=np.int64)
    mask = np.ones_like(inp)
    comma_logits, _ = sess.run(None, {"input_ids": inp, "attention_mask": mask})
    dt_ms = (time.perf_counter() - t0) * 1000.0

    logits = comma_logits[0]
    exp = np.exp(logits - logits.max(axis=-1, keepdims=True))
    probs = exp[:, 1] / exp.sum(axis=-1)

    out_words: list[str] = []
    for idx, (pos, w) in enumerate(spans):
        p = float(probs[pos])
        if idx + 1 < len(spans) and p >= threshold and not w.endswith((",", ".", "!", "?", ":", ";", "-")):
            out_words.append(w + ",")
        else:
            out_words.append(w)
    if len(words) > len(spans):
        out_words.extend(words[len(spans) :])
    return " ".join(out_words), dt_ms


def disambiguate(
    sess: ort.InferenceSession,
    tokenizer,
    template: str,
    candidates: list[str],
) -> tuple[str, list[tuple[str, float]]]:
    encoded = tokenizer(template, return_tensors="np")
    mask_pos = int(np.where(encoded["input_ids"][0] == tokenizer.mask_token_id)[0][0])
    _, mlm_logits = sess.run(
        None,
        {
            "input_ids": encoded["input_ids"].astype(np.int64),
            "attention_mask": encoded["attention_mask"].astype(np.int64),
        },
    )
    scores = mlm_logits[0, mask_pos]
    scored: list[tuple[str, float]] = []
    for cand in candidates:
        sub = tokenizer.encode(cand, add_special_tokens=False)
        val = float(scores[sub[0]]) if len(sub) == 1 else -999.0
        scored.append((cand, val))
    scored.sort(key=lambda x: x[1], reverse=True)
    return scored[0][0], scored


def evaluate_cpu(onnx_path: Path, tokenizer, holdout_lines: list[str]) -> None:
    sess = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])
    rng = random.Random(123)

    # 1. Comma F1 sweep on 500 unseen holdout sentences
    thresholds = [0.70, 0.80, 0.85, 0.90, 0.92, 0.95]
    counts = {th: [0, 0, 0] for th in thresholds}
    latencies: list[float] = []
    for sent in holdout_lines[:500]:
        words, gold = parse_comma_words(sent, rng, drop_end_punct=False)
        if len(words) < 3:
            continue
        ids, _, spans = encode_words(tokenizer, words, gold, max_len=96)
        t0 = time.perf_counter()
        inp = np.array([ids], dtype=np.int64)
        mask = np.ones_like(inp)
        comma_logits, _ = sess.run(None, {"input_ids": inp, "attention_mask": mask})
        latencies.append((time.perf_counter() - t0) * 1000.0)
        logits = comma_logits[0]
        exp = np.exp(logits - logits.max(axis=-1, keepdims=True))
        probs = exp[:, 1] / exp.sum(axis=-1)
        for idx, (pos, _) in enumerate(spans):
            if idx + 1 >= len(spans):
                continue
            g = gold[idx]
            p = float(probs[pos])
            for th in thresholds:
                pred = int(p >= th)
                if pred == 1 and g == 1:
                    counts[th][0] += 1
                elif pred == 1 and g == 0:
                    counts[th][1] += 1
                elif pred == 0 and g == 1:
                    counts[th][2] += 1

    print(f"\n=== Unseen Holdout Comma Sweep ({len(latencies)} sentences, avg {sum(latencies)/len(latencies):.1f} ms) ===")
    calibrated_th = 0.95
    for th in thresholds:
        tp, fp, fn = counts[th]
        prec = tp / max(1, tp + fp)
        rec = tp / max(1, tp + fn)
        f1 = 2 * prec * rec / max(1e-9, prec + rec)
        print(f"  p>={th:.2f}: Precision={prec*100:5.2f}%, Recall={rec*100:5.2f}%, F1={f1*100:5.2f}% (TP={tp}, FP={fp}, FN={fn})")
        if prec >= 0.98 and calibrated_th == 0.95:
            calibrated_th = th
    print(f"  -> Selected calibrated threshold: p>={calibrated_th:.2f}")

    # 2. Contextual candidate disambiguation
    print("\n=== Contextual Candidate Disambiguation (MLM) ===")
    for tmpl, cands in [
        ("он [MASK] цену", ["назвал", "назад"]),
        ("сделал шаг [MASK]", ["назвал", "назад"]),
        ("он [MASK] код на ноутбуке", ["привет", "пишет", "живет"]),
        ("[MASK] как у тебя дела", ["привет", "пишет", "живет"]),
    ]:
        best, all_s = disambiguate(sess, tokenizer, tmpl, cands)
        print(f"  {tmpl!r} -> {best!r} {[(c, round(s, 2)) for c, s in all_s]}")

    # 3. Real DB check (read-only)
    db_path = Path(r"c:\RABOTA\Cods\data\components_inventory.sqlite3")
    if db_path.exists():
        con = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
        cur = con.cursor()
        ru_re = re.compile(r"[а-яёА-ЯЁ]{2,}")
        queries = [
            ("tasks.name", "SELECT name FROM tasks WHERE name IS NOT NULL"),
            ("tasks.desc", "SELECT description FROM tasks WHERE description IS NOT NULL"),
            ("task_comments", "SELECT content FROM task_comments WHERE content IS NOT NULL"),
            ("messages", "SELECT content FROM messages WHERE content IS NOT NULL AND COALESCE(deleted,0)=0"),
            ("group_messages", "SELECT content FROM group_messages WHERE content IS NOT NULL AND COALESCE(deleted,0)=0"),
        ]
        samples = []
        seen = set()
        for src_name, sql in queries:
            picked = 0
            for (txt,) in cur.execute(sql).fetchall():
                s = " ".join(str(txt).split())
                if not (15 <= len(s) <= 95):
                    continue
                if "http://" in s or "https://" in s or "@" in s or "{" in s or "<" in s:
                    continue
                if len(ru_re.findall(s)) < 2:
                    continue
                if s not in seen:
                    seen.add(s)
                    samples.append((src_name, s))
                    picked += 1
                    if picked >= 7:
                        break
        print(f"\n=== Real DB Check ({len(samples)} samples from components_inventory.sqlite3) ===")
        changed = 0
        db_ms = 0.0
        for src_name, s in samples:
            out, dt = apply_commas(sess, tokenizer, s, threshold=calibrated_th)
            db_ms += dt
            if out != s:
                changed += 1
                print(f"  [{src_name} | {dt:4.1f} ms]")
                print(f"    DB : {s}")
                print(f"    AI : {out}")
        print(
            f"Unchanged: {len(samples) - changed}/{len(samples)}, "
            f"Commas added: {changed}/{len(samples)}, Avg CPU latency: {db_ms / max(1, len(samples)):.1f} ms"
        )


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--minutes", type=float, default=5.0)
    parser.add_argument("--batch-size", type=int, default=128)
    parser.add_argument("--corpus", type=str, default="tools/checkpoints/ru_modern_corpus.txt")
    parser.add_argument("--vocab-size", type=int, default=8192)
    parser.add_argument("--eval-only", action="store_true")
    args = parser.parse_args()

    root = Path(__file__).resolve().parents[1]
    out_dir = root / "tools" / "checkpoints"
    out_dir.mkdir(parents=True, exist_ok=True)

    corpus_file = root / args.corpus if not Path(args.corpus).is_absolute() else Path(args.corpus)
    all_lines = [l.strip() for l in corpus_file.read_text(encoding="utf-8").splitlines() if l.strip()]
    split = int(len(all_lines) * 0.95)
    train_lines, holdout_lines = all_lines[:split], all_lines[split:]
    print(f"Corpus: {len(all_lines)} sentences -> train={len(train_lines)}, unseen holdout={len(holdout_lines)}")

    if args.eval_only:
        vocab_tokens = [l.rstrip("\n") for l in (out_dir / "ru_context_vocab.txt").read_text(encoding="utf-8").splitlines()]
        tokenizer = PrunedTokenizer(vocab_tokens)
        evaluate_cpu(out_dir / "ru_context_int8.onnx", tokenizer, holdout_lines)
        return

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"Device: {device}" + (f" ({torch.cuda.get_device_name(0)})" if device.type == "cuda" else ""))

    orig_tok = AutoTokenizer.from_pretrained(MODEL_NAME)
    base_mlm = AutoModelForMaskedLM.from_pretrained(MODEL_NAME)
    tokenizer = prune_vocab(base_mlm, orig_tok, train_lines, out_dir, keep=args.vocab_size)
    model = RuContextModel(base_mlm).to(device)
    print(f"Pruned RuContextModel parameters: {sum(p.numel() for p in model.parameters()):,}")

    base_lr = 5e-5
    optimizer = torch.optim.AdamW(model.parameters(), lr=base_lr, weight_decay=0.01)
    comma_crit = nn.CrossEntropyLoss(ignore_index=-100)
    mlm_crit = nn.CrossEntropyLoss(ignore_index=-100)
    rng = random.Random(42)
    mask_id = tokenizer.mask_token_id
    pad_id = tokenizer.pad_token_id

    start = time.time()
    total_sec = max(1.0, args.minutes * 60.0)
    deadline = start + total_sec
    step = 0
    running_loss = 0.0

    while time.time() < deadline:
        progress = min(1.0, (time.time() - start) / total_sec)
        lr_scale = min(1.0, (step + 1) / 200.0) * (0.1 + 0.9 * 0.5 * (1.0 + math.cos(math.pi * progress)))
        for pg in optimizer.param_groups:
            pg["lr"] = base_lr * lr_scale

        model.train()
        batch_ids, batch_lbls = [], []
        for _ in range(args.batch_size):
            sent = rng.choice(train_lines)
            words, w_lbls = parse_comma_words(sent, rng, drop_end_punct=True)
            ids, lbls, _ = encode_words(tokenizer, words, w_lbls, max_len=96)
            batch_ids.append(ids)
            batch_lbls.append(lbls)

        max_l = max(len(x) for x in batch_ids)
        input_ids = torch.tensor([x + [pad_id] * (max_l - len(x)) for x in batch_ids], dtype=torch.long, device=device)
        attention_mask = (input_ids != pad_id).long()
        comma_targets = torch.tensor([y + [-100] * (max_l - len(y)) for y in batch_lbls], dtype=torch.long, device=device)

        # Light MLM regularization on 15% of non-special tokens so candidate reranking stays sharp
        mlm_inputs = input_ids.clone()
        mlm_targets = torch.full_like(input_ids, -100)
        prob = torch.rand(input_ids.shape, device=device)
        cand_mask = (prob < 0.12) & (input_ids > 4)
        mlm_targets[cand_mask] = input_ids[cand_mask]
        mlm_inputs[cand_mask] = mask_id

        optimizer.zero_grad(set_to_none=True)
        with torch.amp.autocast(device.type, dtype=torch.bfloat16, enabled=device.type == "cuda"):
            comma_logits, _ = model(input_ids, attention_mask)
            loss = comma_crit(comma_logits.view(-1, 2), comma_targets.view(-1))
            if (mlm_targets != -100).any():
                _, mlm_logits = model(mlm_inputs, attention_mask)
                loss_m = mlm_crit(mlm_logits.view(-1, args.vocab_size), mlm_targets.view(-1))
                loss = loss + 0.20 * loss_m
        if not torch.isfinite(loss):
            continue
        loss.backward()
        torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
        optimizer.step()

        running_loss += float(loss.item())
        step += 1
        if step % 100 == 0:
            avg = running_loss / 100.0
            running_loss = 0.0
            elapsed = time.time() - start
            print(f"step {step:5d} | {elapsed:6.1f}s | lr {base_lr * lr_scale:.2e} | loss {avg:.4f}")

    torch.save(model.state_dict(), out_dir / "ru_context_best.pt")
    onnx_path = export_onnx_int8(model, out_dir)
    evaluate_cpu(onnx_path, tokenizer, holdout_lines)


if __name__ == "__main__":
    main()
