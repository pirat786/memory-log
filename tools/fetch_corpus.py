"""
Build a unified modern Russian sentence corpus in tools/checkpoints/ru_modern_corpus.txt
from UD_Russian-SynTagRus (GitHub), Tatoeba Russian everyday sentences,
and local tools/checkpoints/ru_book.txt.
"""

from __future__ import annotations

import bz2
import random
import re
import shutil
import subprocess
import tempfile
import urllib.request
from pathlib import Path

VALID_CHARS = set(
    "абвгдеёжзийклмнопрстуфхцчшщъыьэюя"
    "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ"
    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
    "0123456789 .,!?;:-—()\"'"
)
RU_WORD = re.compile(r"[а-яёА-ЯЁ]{2,}")

SYNTAGRUS_REPO = "https://github.com/UniversalDependencies/UD_Russian-SynTagRus.git"
TATOEBA_RU_URL = "https://downloads.tatoeba.org/exports/per_language/rus/rus_sentences.tsv.bz2"


def clean_sentence(raw: str) -> str | None:
    s = " ".join(raw.replace("\u00a0", " ").split()).strip(" \t\r\n«»")
    if not (15 <= len(s) <= 105):
        return None
    if not all(ch in VALID_CHARS for ch in s):
        return None
    if len(RU_WORD.findall(s)) < 3:
        return None
    return s


def load_syntagrus_git(seen: set[str]) -> list[str]:
    out: list[str] = []
    tmp = Path(tempfile.mkdtemp(prefix="syntagrus_"))
    try:
        subprocess.run(
            ["git", "clone", "--depth", "1", SYNTAGRUS_REPO, str(tmp)],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=90,
        )
        for p in sorted(tmp.glob("*.conllu")):
            for line in p.read_text(encoding="utf-8", errors="ignore").splitlines():
                if line.startswith("# text = "):
                    s = clean_sentence(line[9:])
                    if s and s not in seen:
                        seen.add(s)
                        out.append(s)
    except Exception as exc:
        print(f"  SynTagRus git clone failed: {exc}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return out


def load_tatoeba(seen: set[str], limit: int = 200_000) -> list[str]:
    out: list[str] = []
    try:
        req = urllib.request.Request(TATOEBA_RU_URL, headers={"User-Agent": "memory-log-corpus/1.0"})
        with urllib.request.urlopen(req, timeout=60) as resp:
            compressed = resp.read()
        raw_tsv = bz2.decompress(compressed).decode("utf-8", errors="ignore")
        for row in raw_tsv.splitlines():
            parts = row.split("\t", 2)
            if len(parts) < 3:
                continue
            s = clean_sentence(parts[2])
            if s and s not in seen:
                seen.add(s)
                out.append(s)
                if len(out) >= limit:
                    break
    except Exception as exc:
        print(f"  Tatoeba failed: {exc}")
    return out


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    ckpt_dir = root / "tools" / "checkpoints"
    ckpt_dir.mkdir(parents=True, exist_ok=True)

    seen: set[str] = set()

    print("1/3 Cloning UD_Russian-SynTagRus...")
    syntagrus = load_syntagrus_git(seen)
    print(f"  UD_Russian-SynTagRus: {len(syntagrus)} sentences")

    print("2/3 Downloading Tatoeba Russian everyday sentences...")
    tatoeba = load_tatoeba(seen, limit=200_000)
    print(f"  Tatoeba RU: {len(tatoeba)} sentences")

    book_file = ckpt_dir / "ru_book.txt"
    book: list[str] = []
    if book_file.exists():
        for line in book_file.read_text(encoding="utf-8", errors="ignore").splitlines():
            s = clean_sentence(line)
            if s and s not in seen:
                seen.add(s)
                book.append(s)
    print(f"3/3 Local book (ru_book.txt): {len(book)} sentences")

    combined = syntagrus + tatoeba + book
    random.Random(42).shuffle(combined)

    out_path = ckpt_dir / "ru_modern_corpus.txt"
    out_path.write_text("\n".join(combined) + "\n", encoding="utf-8")
    print(f"\nTotal unified corpus: {len(combined)} sentences -> {out_path}")
    for sample in combined[:5]:
        print(f"  SAMPLE: {sample}")


if __name__ == "__main__":
    main()
