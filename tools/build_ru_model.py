# /// script
# requires-python = ">=3.10"
# dependencies = ["wordfreq==3.1.1", "pymorphy3==2.0.6", "pymorphy3-dicts-ru==2.4.417150.4580142", "zstandard>=0.23"]
# ///
"""Run with uv run tools/build_ru_model.py. No user text is used."""
import io
import math
import re
import struct
from collections import defaultdict
from pathlib import Path

import zstandard
from pymorphy3 import MorphAnalyzer
from wordfreq import get_frequency_dict

MAGIC = b"MLKM"
VERSION = 1


def decode_existing(path: Path) -> tuple[bytes, bytes]:
    if not path.exists():
        return b"", bytes(432)
    with zstandard.ZstdDecompressor().stream_reader(io.BytesIO(path.read_bytes())) as reader:
        raw = reader.read()
    if len(raw) < 5 or raw[:4] != MAGIC or raw[4] != VERSION:
        return b"", bytes(432)
    offset = 5
    sections = []
    for _ in range(5):
        (length,) = struct.unpack_from("<I", raw, offset)
        offset += 4
        sections.append(raw[offset : offset + length])
        offset += length
    return sections[3], sections[4]


out = Path(__file__).resolve().parents[1] / "app" / "keyboard-model" / "ru_model.mlm"
en_words, ru_confidence = decode_existing(out)

morph = MorphAnalyzer()
bins = defaultdict(list)
for word, probability in get_frequency_dict("ru", wordlist="large").items():
    if probability >= 1e-7 and re.fullmatch("[а-яё]{1,32}", word) and morph.word_is_known(word):
        bins[round(math.log10(probability * 1e9) * 100)].append(word)

ru_zipf = "\n".join(f"{score} {' '.join(sorted(bins[score]))}" for score in sorted(bins, reverse=True)) + "\n"

# Count letter triples by word form. Code 33 marks either word boundary.
trigrams = bytearray(34 ** 3)
for words in bins.values():
    for word in words:
        letters = [33, *(32 if c == "ё" else ord(c) - ord("а") for c in word), 33]
        for a, b, c in zip(letters, letters[1:], letters[2:]):
            index = (a * 34 + b) * 34 + c
            trigrams[index] = min(255, trigrams[index] + 1)

# Retain attested hyphenated forms with a frequent first component.
frequencies = get_frequency_dict("ru", wordlist="large")
compounds = set()
for form in morph.dictionary.words.iterkeys():
    if "-" in form and re.fullmatch("[а-яё]{2,16}-[а-яё]{3,16}", form):
        first, last = form.split("-")
        if frequencies.get(first, 0) >= 1e-6 and not morph.word_is_known(last):
            compounds.add(form)
ru_compounds = "\n".join(sorted(compounds)) + "\n"

# A prefixed action noun can attest a verb family missing from wordfreq.
# Keep these inferred forms separate because they have no measured frequency.
known = {word for words in bins.values() for word in words}
derived = set()
for noun in morph.dictionary.words.iterkeys():
    if not noun.endswith(("ение", "ание")) or not re.fullmatch("[а-яё]{8,24}", noun):
        continue
    for prefix in ("до", "пере", "недо"):
        if not noun.startswith(prefix):
            continue
        base = noun[len(prefix):]
        if len(base) < 8 or base not in known:
            continue
        verb = base[:-4] + ("ить" if base.endswith("ение") else "ать")
        if verb not in known:
            continue
        for parsed in morph.parse(verb):
            if parsed.tag.POS != "INFN" or parsed.tag.aspect != "perf":
                continue
            for form in parsed.lexeme:
                word = prefix + form.word
                if (form.tag.POS in ("VERB", "INFN") and form.word in known
                        and any(p.normal_form == prefix + verb for p in morph.parse(word))):
                    derived.add(word)
ru_derived = "\n".join(sorted(derived - known)) + "\n"
print(len(derived - known), "derived forms")

raw = bytearray(MAGIC + bytes([VERSION]))
for section in (ru_zipf.encode("utf-8"), bytes(trigrams), ru_compounds.encode("utf-8"),
                en_words, ru_confidence, ru_derived.encode("utf-8")):
    raw.extend(struct.pack("<I", len(section)))
    raw.extend(section)

out.write_bytes(zstandard.ZstdCompressor(level=19).compress(bytes(raw)))
print(len(compounds), "compound forms")
print(sum(map(len, bins.values())), "Russian forms ->", out)
