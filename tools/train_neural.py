# /// script
# requires-python = ">=3.10"
# dependencies = ["torch", "onnx", "onnxruntime", "onnxscript", "zstandard"]
# ///
"""
Train a compact Russian spelling + punctuation + EN->RU layout Seq2Seq Transformer
on NVIDIA CUDA using a book corpus (e.g. War and Peace) + ru_model.mlm, then export
and benchmark an INT8-quantized ONNX model on CPU.
"""

from __future__ import annotations

import argparse
import io
import json
import math
import random
import struct
import time
from pathlib import Path

import numpy as np
import onnxruntime as ort
import torch
import torch.nn as nn
import zstandard
from onnxruntime.quantization import QuantType, quantize_dynamic

PAD, BOS, EOS, UNK = 0, 1, 2, 3
EN_PUNCT = "[];',.`{}:\"<>~"
ALPHABET = (
    list("абвгдеёжзийклмнопрстуфхцчшщъыьэюя")
    + list("АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ")
    + list("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ")
    + list("0123456789 .,!?;:-—()\"'[]{}`<>~")
)
# Deduplicate while preserving order
ALPHABET = list(dict.fromkeys(ALPHABET))
ITOS = ["<pad>", "<bos>", "<eos>", "<unk>"] + ALPHABET
STOI = {ch: i for i, ch in enumerate(ITOS)}
VOCAB_SIZE = len(ITOS)

EN_LAYOUT = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~@#$^&"
RU_LAYOUT = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ\"№;:?"
RU_TO_EN = dict(zip(RU_LAYOUT, EN_LAYOUT))

RU_ROWS = ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"]
ADJACENT: dict[str, list[str]] = {}
for r, row in enumerate(RU_ROWS):
    for c, ch in enumerate(row):
        ADJACENT.setdefault(ch, [])
        for r2, row2 in enumerate(RU_ROWS):
            for c2, ch2 in enumerate(row2):
                if ch != ch2 and abs(r - r2) <= 1 and abs((c * 2 + r) - (c2 * 2 + r2)) <= 2:
                    ADJACENT[ch].append(ch2)

ORTHO = {
    "о": "а", "а": "о", "е": "и", "и": "е", "з": "с", "с": "з",
    "д": "т", "т": "д", "б": "п", "п": "б", "в": "ф", "ф": "в",
    "г": "к", "к": "г", "ж": "ш", "ш": "ж",
}


def to_en_layout(word: str) -> str:
    return "".join(RU_TO_EN.get(c, c) for c in word)


def load_ru_words(model_path: Path) -> tuple[list[str], list[float]]:
    with zstandard.ZstdDecompressor().stream_reader(io.BytesIO(model_path.read_bytes())) as reader:
        raw = reader.read()
    if raw[:4] != b"MLKM":
        raise RuntimeError("Invalid ru_model.mlm header")
    offset = 5
    (zipf_len,) = struct.unpack_from("<I", raw, offset)
    ru_zipf = raw[offset + 4 : offset + 4 + zipf_len].decode("utf-8")
    words, weights = [], []
    for line in ru_zipf.splitlines():
        parts = line.split()
        if len(parts) < 2:
            continue
        score = int(parts[0])
        if score < 290:
            continue
        w = 10.0 ** ((score - 290) / 180.0)
        for token in parts[1:]:
            if 2 <= len(token) <= 16:
                words.append(token)
                weights.append(w)
    return words, weights


def corrupt_word(word: str, rng: random.Random) -> str:
    chars = list(word)
    edits = 1 if len(chars) < 6 else rng.choice([1, 1, 2, 2])
    for _ in range(edits):
        if len(chars) < 3:
            break
        kind = rng.randrange(6)
        i = rng.randrange(len(chars))
        if kind == 0 and len(chars) > 3:
            chars.pop(i)
        elif kind == 1 and i + 1 < len(chars):
            chars[i], chars[i + 1] = chars[i + 1], chars[i]
        elif kind == 2:
            chars.insert(i, chars[i])
        elif kind == 3 and chars[i].lower() in ADJACENT and ADJACENT[chars[i].lower()]:
            rep = rng.choice(ADJACENT[chars[i].lower()])
            chars[i] = rep.upper() if chars[i].isupper() else rep
        elif kind == 4 and chars[i].lower() in ORTHO:
            rep = ORTHO[chars[i].lower()]
            chars[i] = rep.upper() if chars[i].isupper() else rep
        else:
            chars.insert(i, rng.choice("аеиоуяпрсткнвлм"))
    return "".join(chars)


def corrupt_sentence(clean: str, rng: random.Random, is_corpus: bool = True) -> str:
    tokens = clean.split(" ")
    corrupt_prob = rng.uniform(0.25, 0.55) if is_corpus else 0.75
    layout_span = rng.random() < 0.25
    layout_start = rng.randrange(len(tokens)) if tokens else 0
    layout_len = rng.randint(1, min(3, len(tokens))) if tokens else 0

    out_tokens: list[str] = []
    for idx, tok in enumerate(tokens):
        trailing = ""
        core = tok
        while core and core[-1] in ",.!?;:—-":
            trailing = core[-1] + trailing
            core = core[:-1]

        if len(core) >= 4 and rng.random() < corrupt_prob:
            core = corrupt_word(core, rng)

        if layout_span and layout_start <= idx < layout_start + layout_len and core:
            core = to_en_layout(core)

        # Strip commas 80% of the time and other punctuation 50% of the time
        new_trailing = []
        for ch in trailing:
            if ch == "," and rng.random() < 0.80:
                continue
            if ch in ";:—!?" and rng.random() < 0.50:
                continue
            new_trailing.append(ch)
        out_tokens.append(core + "".join(new_trailing))

    noisy = " ".join(out_tokens)
    if len(noisy) > 7 and " " in noisy and rng.random() < 0.12:
        sp = noisy.find(" ")
        if 2 <= sp < len(noisy) - 3:
            noisy = noisy[:sp] + noisy[sp + 1] + " " + noisy[sp + 2 :]
    return noisy


def make_pair(
    words: list[str],
    cum_weights: list[float],
    train_lines: list[str],
    rng: random.Random,
) -> tuple[str, str]:
    use_corpus = bool(train_lines) and rng.random() < 0.85
    if use_corpus:
        clean = rng.choice(train_lines)
        if rng.random() < 0.15:
            return clean, clean
        return corrupt_sentence(clean, rng, is_corpus=True), clean
    n = rng.choice([1, 1, 2, 2, 3])
    clean = " ".join(rng.choices(words, cum_weights=cum_weights, k=n))
    if rng.random() < 0.15:
        return clean, clean
    return corrupt_sentence(clean, rng, is_corpus=False), clean


def encode_text(text: str, max_len: int, add_bos_eos: bool) -> list[int]:
    ids = [STOI.get(ch, UNK) for ch in text[: max_len - (2 if add_bos_eos else 0)]]
    return ([BOS] + ids + [EOS]) if add_bos_eos else ids


class CharSeq2Seq(nn.Module):
    def __init__(
        self,
        d_model: int = 192,
        nhead: int = 4,
        enc_layers: int = 4,
        dec_layers: int = 3,
        dim_ff: int = 512,
    ):
        super().__init__()
        self.d_model = d_model
        self.emb = nn.Embedding(VOCAB_SIZE, d_model, padding_idx=PAD)
        self.pos = nn.Embedding(160, d_model)
        enc_layer = nn.TransformerEncoderLayer(
            d_model, nhead, dim_ff, dropout=0.1, batch_first=True, norm_first=True
        )
        dec_layer = nn.TransformerDecoderLayer(
            d_model, nhead, dim_ff, dropout=0.1, batch_first=True, norm_first=True
        )
        self.encoder = nn.TransformerEncoder(enc_layer, enc_layers, enable_nested_tensor=False)
        self.decoder = nn.TransformerDecoder(dec_layer, dec_layers)
        self.head = nn.Linear(d_model, VOCAB_SIZE, bias=False)
        self.head.weight = self.emb.weight

    def encode(self, src: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor]:
        pos = torch.arange(src.size(1), device=src.device).unsqueeze(0)
        pad_mask = src == PAD
        x = self.emb(src) * math.sqrt(self.d_model) + self.pos(pos)
        return self.encoder(x, src_key_padding_mask=pad_mask), pad_mask

    def decode_step(
        self, tgt: torch.Tensor, memory: torch.Tensor, mem_pad: torch.Tensor
    ) -> torch.Tensor:
        t = tgt.size(1)
        pos = torch.arange(t, device=tgt.device).unsqueeze(0)
        causal = nn.Transformer.generate_square_subsequent_mask(t, device=tgt.device)
        x = self.emb(tgt) * math.sqrt(self.d_model) + self.pos(pos)
        out = self.decoder(x, memory, tgt_mask=causal, memory_key_padding_mask=mem_pad)
        return self.head(out)

    def forward(self, src: torch.Tensor, tgt_in: torch.Tensor) -> torch.Tensor:
        memory, mem_pad = self.encode(src)
        return self.decode_step(tgt_in, memory, mem_pad)


class EncoderWrap(nn.Module):
    def __init__(self, base: CharSeq2Seq):
        super().__init__()
        self.base = base

    def forward(self, src: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor]:
        return self.base.encode(src)


class DecoderWrap(nn.Module):
    def __init__(self, base: CharSeq2Seq):
        super().__init__()
        self.base = base

    def forward(
        self, tgt: torch.Tensor, memory: torch.Tensor, mem_pad: torch.Tensor
    ) -> torch.Tensor:
        return self.base.decode_step(tgt, memory, mem_pad)


def export_onnx_int8(model: CharSeq2Seq, out_dir: Path) -> tuple[Path, Path]:
    model_cpu = model.to("cpu").eval()
    enc = EncoderWrap(model_cpu)
    dec = DecoderWrap(model_cpu)
    max_len = 120
    dummy_src = torch.ones((1, max_len), dtype=torch.long)
    dummy_tgt = torch.ones((1, max_len), dtype=torch.long)
    dummy_mem = torch.zeros((1, max_len, model_cpu.d_model), dtype=torch.float32)
    dummy_pad = torch.zeros((1, max_len), dtype=torch.bool)

    enc_fp32 = out_dir / "ru_neural_enc.onnx"
    dec_fp32 = out_dir / "ru_neural_dec.onnx"
    enc_int8 = out_dir / "ru_neural_enc_int8.onnx"
    dec_int8 = out_dir / "ru_neural_dec_int8.onnx"

    torch.onnx.export(
        enc,
        (dummy_src,),
        enc_fp32,
        input_names=["src"],
        output_names=["memory", "mem_pad"],
        opset_version=17,
        dynamo=False,
    )
    torch.onnx.export(
        dec,
        (dummy_tgt, dummy_mem, dummy_pad),
        dec_fp32,
        input_names=["tgt", "memory", "mem_pad"],
        output_names=["logits"],
        opset_version=17,
        dynamo=False,
    )
    quantize_dynamic(enc_fp32, enc_int8, weight_type=QuantType.QInt8)
    quantize_dynamic(dec_fp32, dec_int8, weight_type=QuantType.QInt8)
    enc_fp32.unlink(missing_ok=True)
    dec_fp32.unlink(missing_ok=True)
    (out_dir / "ru_neural_vocab.json").write_text(json.dumps(ITOS, ensure_ascii=False), encoding="utf-8")

    enc_kb = enc_int8.stat().st_size // 1024
    dec_kb = dec_int8.stat().st_size // 1024
    zstd_enc = len(zstandard.ZstdCompressor(level=19).compress(enc_int8.read_bytes())) // 1024
    zstd_dec = len(zstandard.ZstdCompressor(level=19).compress(dec_int8.read_bytes())) // 1024
    print(
        f"INT8 ONNX: enc={enc_kb} KB (zstd {zstd_enc} KB), dec={dec_kb} KB (zstd {zstd_dec} KB), "
        f"total={enc_kb + dec_kb} KB (zstd {zstd_enc + zstd_dec} KB)"
    )
    return enc_int8, dec_int8


def run_cpu_decode(
    enc_sess: ort.InferenceSession, dec_sess: ort.InferenceSession, text: str
) -> tuple[str, float]:
    max_len = 120
    t0 = time.perf_counter()
    ids = encode_text(text, max_len, False)
    src = np.full((1, max_len), PAD, dtype=np.int64)
    src[0, : len(ids)] = ids
    memory, mem_pad = enc_sess.run(None, {"src": src})
    tgt_buf = np.full((1, max_len), PAD, dtype=np.int64)
    tgt_buf[0, 0] = BOS
    out_ids: list[int] = []
    for step in range(max_len - 1):
        (logits,) = dec_sess.run(
            None, {"tgt": tgt_buf, "memory": memory, "mem_pad": mem_pad}
        )
        nxt = int(np.argmax(logits[0, step]))
        if nxt == EOS:
            break
        tgt_buf[0, step + 1] = nxt
        out_ids.append(nxt)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    return "".join(ITOS[i] for i in out_ids if i < len(ITOS)), dt_ms


def verify_onnx_cpu(enc_path: Path, dec_path: Path, holdout_lines: list[str]) -> None:
    enc_sess = ort.InferenceSession(str(enc_path), providers=["CPUExecutionProvider"])
    dec_sess = ort.InferenceSession(str(dec_path), providers=["CPUExecutionProvider"])
    rng = random.Random(12345)

    total_ms = 0.0
    count = 0
    if holdout_lines:
        print("\n=== Unseen Book Holdout (5% never trained on) ===")
        for orig in [s for s in holdout_lines if 28 <= len(s) <= 85][:8]:
            corrupted = corrupt_sentence(orig, rng, is_corpus=True)
            restored, dt_ms = run_cpu_decode(enc_sess, dec_sess, corrupted)
            total_ms += dt_ms
            count += 1
            print(f"  [{dt_ms:5.1f} ms]")
            print(f"    Corrupted: {corrupted}")
            print(f"    Restored : {restored}")
            print(f"    Original : {orig}")

    print("\n=== Manual Probes (CPU INT8) ===")
    for text in [
        "услджкнить",
        "препиняиния",
        "gbdtn rfr ltkf",
        "я хочу чтобы работало",
        "не работает потому что сломалось",
    ]:
        restored, dt_ms = run_cpu_decode(enc_sess, dec_sess, text)
        total_ms += dt_ms
        count += 1
        print(f"  [{dt_ms:5.1f} ms] {text!r} -> {restored!r}")

    if count:
        print(f"\nAverage CPU INT8 latency: {total_ms / count:.1f} ms/phrase")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--minutes", type=float, default=10.0)
    parser.add_argument("--batch-size", type=int, default=128)
    parser.add_argument("--corpus", type=str, default="")
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--export-only", action="store_true")
    args = parser.parse_args()

    root = Path(__file__).resolve().parents[1]
    out_dir = root / "tools" / "checkpoints"
    out_dir.mkdir(parents=True, exist_ok=True)

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"Device: {device}" + (f" ({torch.cuda.get_device_name(0)})" if device.type == "cuda" else ""))

    model = CharSeq2Seq().to(device)
    params = sum(p.numel() for p in model.parameters())
    print(f"Model parameters: {params:,} (vocab={VOCAB_SIZE})")

    all_lines: list[str] = []
    if args.corpus and Path(args.corpus).exists():
        all_lines = [
            line.strip()
            for line in Path(args.corpus).read_text(encoding="utf-8", errors="ignore").splitlines()
            if 15 <= len(line.strip()) <= 105
        ]
    split = int(len(all_lines) * 0.95)
    train_lines, holdout_lines = all_lines[:split], all_lines[split:]
    if all_lines:
        print(f"Corpus: {len(all_lines)} sentences -> train={len(train_lines)}, unseen holdout={len(holdout_lines)}")

    ckpt_path = out_dir / "ru_neural_best.pt"
    if args.export_only:
        model.load_state_dict(torch.load(ckpt_path, map_location=device))
        enc_path, dec_path = export_onnx_int8(model, out_dir)
        verify_onnx_cpu(enc_path, dec_path, holdout_lines)
        return

    if args.resume and ckpt_path.exists():
        try:
            model.load_state_dict(torch.load(ckpt_path, map_location=device))
            print(f"Resumed from {ckpt_path}")
        except RuntimeError as exc:
            print(f"Checkpoint incompatible ({exc}), starting fresh.")

    words, weights = load_ru_words(root / "app" / "keyboard-model" / "ru_model.mlm")
    cum_weights = []
    acc = 0.0
    for w in weights:
        acc += w
        cum_weights.append(acc)

    base_lr = 3e-4 if args.resume else 6e-4
    optimizer = torch.optim.AdamW(model.parameters(), lr=base_lr, weight_decay=0.01)
    criterion = nn.CrossEntropyLoss(ignore_index=PAD)
    rng = random.Random(42)

    start = time.time()
    total_sec = max(1.0, args.minutes * 60.0)
    deadline = start + total_sec
    step = 0
    best_loss = float("inf")
    running_loss = 0.0

    while time.time() < deadline:
        progress = min(1.0, (time.time() - start) / total_sec)
        lr_scale = min(1.0, (step + 1) / 400.0) * (0.1 + 0.9 * 0.5 * (1.0 + math.cos(math.pi * progress)))
        for pg in optimizer.param_groups:
            pg["lr"] = base_lr * lr_scale

        model.train()
        batch_src, batch_tgt = [], []
        for _ in range(args.batch_size):
            noisy, clean = make_pair(words, cum_weights, train_lines, rng)
            batch_src.append(encode_text(noisy, 118, False))
            batch_tgt.append(encode_text(clean, 120, True))

        s_len = max(len(x) for x in batch_src)
        t_len = max(len(x) for x in batch_tgt)
        src = torch.tensor([x + [PAD] * (s_len - len(x)) for x in batch_src], dtype=torch.long, device=device)
        tgt = torch.tensor([x + [PAD] * (t_len - len(x)) for x in batch_tgt], dtype=torch.long, device=device)

        optimizer.zero_grad(set_to_none=True)
        with torch.amp.autocast(device.type, dtype=torch.bfloat16, enabled=device.type == "cuda"):
            logits = model(src, tgt[:, :-1])
            loss = criterion(logits.reshape(-1, VOCAB_SIZE), tgt[:, 1:].reshape(-1))
        loss.backward()
        torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
        optimizer.step()

        running_loss += float(loss.item())
        step += 1
        if step % 200 == 0:
            avg = running_loss / 200.0
            running_loss = 0.0
            elapsed = time.time() - start
            print(f"step {step:5d} | {elapsed:6.1f}s | lr {base_lr * lr_scale:.2e} | loss {avg:.4f}")
            if avg < best_loss:
                best_loss = avg
                torch.save(model.state_dict(), ckpt_path)

    if ckpt_path.exists():
        model.load_state_dict(torch.load(ckpt_path, map_location=device))
    enc_path, dec_path = export_onnx_int8(model, out_dir)
    verify_onnx_cpu(enc_path, dec_path, holdout_lines)


if __name__ == "__main__":
    main()
