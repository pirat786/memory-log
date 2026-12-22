# /// script
# requires-python = ">=3.10"
# dependencies = ["wordfreq==3.1.1", "pymorphy3==2.0.6", "pymorphy3-dicts-ru==2.4.417150.4580142"]
# ///
"""Run with uv run tools/build_ru_model.py. No user text is used."""
import math
import re
from collections import defaultdict
from importlib.metadata import distribution
from pathlib import Path

from pymorphy3 import MorphAnalyzer
from wordfreq import get_frequency_dict

out = Path(__file__).resolve().parents[1] / "app" / "keyboard-model"
morph = MorphAnalyzer()
bins = defaultdict(list)
for word, probability in get_frequency_dict("ru", wordlist="large").items():
    if probability >= 1e-7 and re.fullmatch("[а-яё]{1,32}", word) and morph.word_is_known(word):
        bins[round(math.log10(probability * 1e9) * 100)].append(word)

with (out / "ru_zipf.txt").open("w", encoding="utf-8", newline="\n") as model:
    for score in sorted(bins, reverse=True):
        print(score, *sorted(bins[score]), file=model)

# Count letter triples by word form. Code 33 marks either word boundary.
trigrams = bytearray(34 ** 3)
for words in bins.values():
    for word in words:
        letters = [33, *(32 if c == "ё" else ord(c) - ord("а") for c in word), 33]
        for a, b, c in zip(letters, letters[1:], letters[2:]):
            index = (a * 34 + b) * 34 + c
            trigrams[index] = min(255, trigrams[index] + 1)
(out / "ru_trigrams.bin").write_bytes(trigrams)

# Retain attested hyphenated forms with a frequent first component.
frequencies = get_frequency_dict("ru", wordlist="large")
compounds = set()
for form in morph.dictionary.words.iterkeys():
    if "-" in form and re.fullmatch("[а-яё]{2,16}-[а-яё]{3,16}", form):
        first, last = form.split("-")
        if frequencies.get(first, 0) >= 1e-6 and not morph.word_is_known(last):
            compounds.add(form)
(out / "ru_compounds.txt").write_text(
    "\n".join(sorted(compounds)) + "\n", encoding="utf-8", newline="\n"
)
print(len(compounds), "compound forms")

package = distribution("wordfreq")
readme = package.metadata.get_payload().replace("\r\n", "\n")
credits = readme[readme.index("## License"):]
(out / "wordfreq-credits.txt").write_text(
    package.read_text("LICENSE.txt").replace("\r\n", "\n") + "\n" + credits,
    encoding="utf-8", newline="\n"
)
print(sum(map(len, bins.values())), "Russian forms")
