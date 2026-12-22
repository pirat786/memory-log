# /// script
# requires-python = ">=3.10"
# dependencies = ["torch", "onnx", "onnxruntime", "zstandard"]
# ///
"""
Train a compact Russian spelling + punctuation Seq2Seq Transformer on NVIDIA CUDA
using the local ru_model.mlm dictionary (and optional --corpus text), then export
INT8-quantized ONNX encoder/decoder artifacts for CPU/DirectML inference.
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

import torch
import torch.nn as nn
import zstandard
from onnxruntime.quantization import QuantType, quantize_dynamic

PAD, BOS, EOS, UNK = 0, 1, 2, 3
ALPHABET = (
    list("абвгдеёжзийклмнопрстуфхцчшщъыьэюя")
    + list("АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ")
    + list("0123456789 .,!?;:-—()\"'")
)
ITOS = ["<pad>", "<bos>", "<eos>", "<unk>"] + ALPHABET
STOI = {ch: i for i, ch in enumerate(ITOS)}
VOCAB_SIZE = len(ITOS)

RU_ROWS = ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"]
ADJACENT: dict[str, list[str]] = {}
for r, row in enumerate(RU_ROWS):
    for c, ch in enumerate(row):
        pos = (r, c * 2 + r)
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

CONJUNCTIONS = [
    "чтобы", "но", "однако", "хотя", "потому что", "если", "когда", "который",
]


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
        if score < 280:
            continue
        w = 10.0 ** ((score - 280) / 200.0)
        for token in parts[1:]:
            if 2 <= len(token) <= 16:
                words.append(token)
                weights.append(w)
    return words, weights


def corrupt_word(word: str, rng: random.Random) -> str:
    chars = list(word)
    edits = 1 if len(chars) < 6 else rng.choice([1, 1, 2, 2, 3])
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
        elif kind == 3 and chars[i] in ADJACENT and ADJACENT[chars[i]]:
            chars[i] = rng.choice(ADJACENT[chars[i]])
        elif kind == 4 and chars[i] in ORTHO:
            chars[i] = ORTHO[chars[i]]
        else:
            chars.insert(i, rng.choice("аеиоуяпрсткнвлм"))
    return "".join(chars)


def make_pair(
    words: list[str],
    cum_weights: list[float],
    corpus_lines: list[str],
    rng: random.Random,
) -> tuple[str, str]:
    if corpus_lines and rng.random() < 0.5:
        clean = rng.choice(corpus_lines)[:96]
    else:
        n = rng.randint(2, 6)
        chosen = rng.choices(words, cum_weights=cum_weights, k=n)
        if n >= 4 and rng.random() < 0.35:
            pos = rng.randint(1, n - 2)
            conj = rng.choice(CONJUNCTIONS)
            chosen[pos] = f", {conj}"
            clean = " ".join(chosen).replace(" , ", ", ")
        else:
            clean = " ".join(chosen)

    if rng.random() < 0.15:
        return clean, clean

    out_tokens = []
    for tok in clean.split(" "):
        if tok == ",":
            continue
        has_comma = tok.endswith(",")
        core = tok[:-1] if has_comma else tok
        if len(core) >= 4 and rng.random() < 0.55:
            core = corrupt_word(core, rng)
        if has_comma and rng.random() < 0.8:
            out_tokens.append(core)
        elif has_comma:
            out_tokens.append(core + ",")
        else:
            out_tokens.append(core)
    noisy = " ".join(out_tokens)
    # Occasional space-shift corruption
    if len(noisy) > 6 and " " in noisy and rng.random() < 0.12:
        sp = noisy.find(" ")
        if 2 <= sp < len(noisy) - 3:
            noisy = noisy[:sp] + noisy[sp + 1] + " " + noisy[sp + 2 :]
    return noisy, clean


def encode_text(text: str, max_len: int, add_bos_eos: bool) -> list[int]:
    ids = [STOI.get(ch, UNK) for ch in text[: max_len - (2 if add_bos_eos else 0)]]
    return ([BOS] + ids + [EOS]) if add_bos_eos else ids


class CharSeq2Seq(nn.Module):
    def __init__(self, d_model: int = 256, nhead: int = 4, layers: int = 4, dim_ff: int = 768):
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
        self.encoder = nn.TransformerEncoder(enc_layer, layers)
        self.decoder = nn.TransformerDecoder(dec_layer, layers)
        self.head = nn.Linear(d_model, VOCAB_SIZE)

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
        return self.base.decode_step(tgt, memory, mem_pad)[:, -1, :]


@torch.no_grad()
def greedy_decode(model: CharSeq2Seq, text: str, device: torch.device, max_len: int = 110) -> str:
    model.eval()
    src = torch.tensor([encode_text(text, 110, False)], dtype=torch.long, device=device)
    memory, mem_pad = model.encode(src)
    tgt = torch.tensor([[BOS]], dtype=torch.long, device=device)
    for _ in range(max_len):
        logits = model.decode_step(tgt, memory, mem_pad)[:, -1, :]
        nxt = int(logits.argmax(dim=-1).item())
        if nxt == EOS:
            break
        tgt = torch.cat([tgt, torch.tensor([[nxt]], device=device)], dim=1)
    return "".join(ITOS[i] for i in tgt[0, 1:].tolist() if i < len(ITOS))


def export_onnx_int8(model: CharSeq2Seq, out_dir: Path) -> None:
    model_cpu = model.to("cpu").eval()
    enc = EncoderWrap(model_cpu)
    dec = DecoderWrap(model_cpu)
    dummy_src = torch.ones((1, 24), dtype=torch.long)
    dummy_tgt = torch.ones((1, 6), dtype=torch.long)
    dummy_mem = torch.zeros((1, 24, model_cpu.d_model), dtype=torch.float32)
    dummy_pad = torch.zeros((1, 24), dtype=torch.bool)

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
        dynamic_axes={"src": {0: "b", 1: "s"}, "memory": {0: "b", 1: "s"}, "mem_pad": {0: "b", 1: "s"}},
        opset_version=17,
    )
    torch.onnx.export(
        dec,
        (dummy_tgt, dummy_mem, dummy_pad),
        dec_fp32,
        input_names=["tgt", "memory", "mem_pad"],
        output_names=["logits"],
        dynamic_axes={
            "tgt": {0: "b", 1: "t"},
            "memory": {0: "b", 1: "s"},
            "mem_pad": {0: "b", 1: "s"},
            "logits": {0: "b"},
        },
        opset_version=17,
    )
    quantize_dynamic(enc_fp32, enc_int8, weight_type=QuantType.QInt8)
    quantize_dynamic(dec_fp32, dec_int8, weight_type=QuantType.QInt8)
    (out_dir / "ru_neural_vocab.json").write_text(json.dumps(ITOS, ensure_ascii=False), encoding="utf-8")
    print(f"Exported INT8 ONNX: {enc_int8} ({enc_int8.stat().st_size // 1024} KB), {dec_int8} ({dec_int8.stat().st_size // 1024} KB)")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--minutes", type=float, default=10.0)
    parser.add_argument("--batch-size", type=int, default=128)
    parser.add_argument("--corpus", type=str, default="")
    args = parser.parse_args()

    root = Path(__file__).resolve().parents[1]
    out_dir = root / "tools" / "checkpoints"
    out_dir.mkdir(parents=True, exist_ok=True)

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"Device: {device}" + (f" ({torch.cuda.get_device_name(0)})" if device.type == "cuda" else ""))

    words, weights = load_ru_words(root / "app" / "keyboard-model" / "ru_model.mlm")
    cum_weights = []
    acc = 0.0
    for w in weights:
        acc += w
        cum_weights.append(acc)

    corpus_lines: list[str] = []
    if args.corpus and Path(args.corpus).exists():
        corpus_lines = [
            line.strip()
            for line in Path(args.corpus).read_text(encoding="utf-8", errors="ignore").splitlines()
            if 12 <= len(line.strip()) <= 110
        ]
        print(f"Loaded {len(corpus_lines)} corpus lines from {args.corpus}")

    model = CharSeq2Seq().to(device)
    optimizer = torch.optim.AdamW(model.parameters(), lr=4e-4, weight_decay=0.01)
    criterion = nn.CrossEntropyLoss(ignore_index=PAD)
    rng = random.Random(42)

    start = time.time()
    deadline = start + args.minutes * 60.0
    step = 0
    best_loss = float("inf")
    running_loss = 0.0

    while time.time() < deadline:
        model.train()
        batch_src, batch_tgt = [], []
        for _ in range(args.batch_size):
            noisy, clean = make_pair(words, cum_weights, corpus_lines, rng)
            batch_src.append(encode_text(noisy, 110, False))
            batch_tgt.append(encode_text(clean, 112, True))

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
        if step % 100 == 0:
            avg = running_loss / 100.0
            running_loss = 0.0
            elapsed = time.time() - start
            print(f"step {step:5d} | {elapsed:6.1f}s | loss {avg:.4f}")
            if avg < best_loss:
                best_loss = avg
                torch.save(model.state_dict(), out_dir / "ru_neural_best.pt")

    if (out_dir / "ru_neural_best.pt").exists():
        model.load_state_dict(torch.load(out_dir / "ru_neural_best.pt", map_location=device))
    for sample in ["услджкнить", "препиняиния", "запусить", "я хочу чтобы работало"]:
        print(f"  {sample!r} -> {greedy_decode(model, sample, device)!r}")
    export_onnx_int8(model, out_dir)


if __name__ == "__main__":
    main()
