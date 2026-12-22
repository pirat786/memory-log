# /// script
# requires-python = ">=3.10"
# dependencies = ["pymorphy3==2.0.6", "pymorphy3-dicts-ru==2.4.417150.4580142", "zstandard>=0.23"]
# ///
"""Compile Russian-only OpenCorpora membership without tags or personal data."""
import functools
import struct
from pathlib import Path

import pymorphy3
import zstandard


def compile_index():
    words = pymorphy3.MorphAnalyzer().dictionary.words
    alphabet = {letter.encode(): i for i, letter in enumerate("абвгдеёжзийклмнопрстуфхцчшщъыьэюя")}
    states = {}
    arcs = []

    def children(node):
        label = words.guide.child(node)
        while label:
            target = words.dct.follow_char(label, node)
            yield label, target
            label = words.guide.sibling(target)

    @functools.cache
    def visit(node):
        terminal = False
        edges = []
        for first, mid in children(node):
            if first == words._payload_separator[0]:
                terminal = True
            if first not in (208, 209):
                continue
            for second, target in children(mid):
                label = alphabet.get(bytes([first, second]))
                if label is not None:
                    dest, final = visit(target)
                    if dest or final:
                        edges.append((dest << 8) | (final << 6) | label)
        if not edges:
            return 0, terminal
        # Merge identical suffixes. Offset zero is the leaf sentinel.
        key = tuple(sorted(edges, key=lambda x: x & 63))
        if key not in states:
            states[key] = len(arcs) + 1
            arcs.extend(key)
            arcs[-1] |= 128
        return states[key], terminal

    root, _ = visit(0)
    print(f"{len(states)} states, {len(arcs)} transitions")
    return struct.pack(f"<{len(arcs) + 1}I", root, *arcs)


if __name__ == "__main__":
    path = Path(__file__).resolve().parents[1] / "app/keyboard-model/ru_morph.zst"
    blob = zstandard.ZstdCompressor(level=19).compress(compile_index())
    path.write_bytes(blob)
    print(f"{path.name}: {len(blob)} bytes")
