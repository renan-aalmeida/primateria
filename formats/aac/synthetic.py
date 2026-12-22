"""Writes AAC streams that use what encoders rarely do: every codebook and
escape length, pulses, TNS in both directions, intensity and mid/side stereo,
every grouping of short windows and any order of window shapes, at any rate.

Two things are left out because decoders do not agree on them: pulses where a
band has no values, which the standard does not foresee, and noise in both
channels under a stereo mask, where ffmpeg does not draw the same noise twice
as the standard asks.

    python synthetic.py <out.aac> <seed> <rate index> <channels: 1, 2 or 6> <frames>

`fixtures.sh` runs it. The tables come from src/tables.rs.
"""

import math
import random
import re
import sys
from pathlib import Path

SOURCE = (Path(__file__).parent / "src/tables.rs").read_text(encoding="utf-8")
TABLES = {
    name: [int(v, 0) for v in re.findall(r"0x[0-9a-f]+|\d+", body)]
    for name, body in re.findall(r"const (\w+): \[u\d+; \d+\] = \[(.*?)\];", SOURCE, re.S)
}
LONG, SHORT = (
    re.findall(r"&(\w+)", re.search(rf"const {n}_BANDS.*?= \[(.*?)\];", SOURCE, re.S)[1])
    for n in ("LONG", "SHORT")
)
# Values in a codeword, how many each can take, what is subtracted.
SHAPES = [(4, 3, 1)] * 2 + [(4, 3, 0)] * 2 + [(2, 9, 4)] * 2 + [(2, 8, 0)] * 2 + [(2, 13, 0)] * 2 + [(2, 17, 0)]


class Bits:
    def __init__(self):
        self.text = []

    def put(self, value, count):
        assert 0 <= value < 1 << count
        self.text.append(format(value, f"0{count}b"))

    def code(self, book, index):
        self.put(TABLES[f"CODES_{book}"][index], TABLES[f"LENS_{book}"][index])

    def bytes(self):
        text = "".join(self.text)
        text += "0" * (-len(text) % 8)
        return int(text, 2).to_bytes(len(text) // 8, "big")


def layout(rng, rate, previous):
    """Window sequences mostly in the order the standard asks for."""
    follows = {0: [0, 0, 1], 1: [2], 2: [2, 3], 3: [0, 1]}[previous]
    sequence = rng.choice(follows) if rng.random() < 0.9 else rng.randrange(4)
    offsets = TABLES[(SHORT if sequence == 2 else LONG)[rate]]
    bands = rng.choice([len(offsets) - 1, rng.randrange(len(offsets))])
    groups = [1]
    if sequence == 2:
        for _ in range(7):
            if rng.random() < 0.5:
                groups[-1] += 1
            else:
                groups.append(1)
    return sequence, rng.randrange(2), bands, groups, offsets


def put_layout(bits, info):
    sequence, shape, bands, groups, _ = info
    bits.put(0, 1)
    bits.put(sequence, 2)
    bits.put(shape, 1)
    if sequence == 2:
        bits.put(bands, 4)
        # One bit for each window but the first: whether it joins the group.
        joins = [i > 0 for size in groups for i in range(size)]
        for join in joins[1:]:
            bits.put(int(join), 1)
    else:
        bits.put(bands, 6)
        bits.put(0, 1)


def channel(bits, rng, info, shared, intensity=False, noise=True):
    sequence, _, bands, groups, offsets = info
    # A codebook for each band of each group.
    allowed = list(range(12)) + [13] * noise + [14, 15] * intensity
    books = []
    for _ in groups:
        row = []
        while len(row) < bands:
            row += [rng.choice(allowed)] * rng.choice([1, 1, 2, 3, 5, 40])
        books.append(row[:bands])
    # Scale factors that keep the loudest value of a book near 20000.
    loudest = [0, 1, 1, 2, 2, 4, 4, 7, 7, 12, 12]
    factors = []
    for row in books:
        for book in row:
            top = loudest[book] if book < 11 else rng.choice([16, 100, 1000, 8191])
            factors.append(round(100 + 4 * math.log2(20000 / max(top, 1) ** (4 / 3))) + rng.randrange(-12, 4))
    kinds = [book for row in books for book in row]
    coded = [f for f, book in zip(factors, kinds) if 0 < book < 12]
    level = coded[0] if coded else 100
    bits.put(level, 8)
    if not shared:
        put_layout(bits, info)
    width = 3 if sequence == 2 else 5
    for row in books:
        at = 0
        while at < bands:
            end = at
            while end < bands and row[end] == row[at]:
                end += 1
            bits.put(row[at], 4)
            left = end - at
            while left >= (1 << width) - 1:
                bits.put((1 << width) - 1, width)
                left -= (1 << width) - 1
            bits.put(left, width)
            at = end
    noise, position, first = level - 90, 0, True
    for factor, book in zip(factors, kinds):
        if book == 0:
            continue
        if book == 13:
            wanted = rng.randrange(20, 50)
            if first:
                bits.put(wanted - noise + 256, 9)
                first, noise = False, wanted
                continue
            difference = wanted - noise
            noise = wanted
        elif book > 13:
            difference = rng.randrange(-10, 11)
            position += difference
        else:
            difference = max(-60, min(60, factor - level))
            level += difference
        bits.code("SF", difference + 60)
    start = rng.randrange(min(len(offsets) - 1, 30))
    steps = [rng.randrange(32) for _ in range(rng.randrange(1, 5))]
    places = [offsets[start] + sum(steps[: i + 1]) for i in range(len(steps))]
    full = [k for i, book in enumerate(books[0]) if 0 < book < 12 for k in range(offsets[i], offsets[i + 1])]
    pulses = sequence != 2 and set(places) <= set(full)
    bits.put(int(pulses), 1)
    if pulses:
        bits.put(len(steps) - 1, 2)
        bits.put(start, 6)
        for step in steps:
            bits.put(step, 5)
            bits.put(rng.randrange(16), 4)
    shaped = rng.random() < 0.5
    bits.put(int(shaped), 1)
    if shaped:
        counts, lengths, orders = (1, 4, 3) if sequence == 2 else (2, 6, 5)
        for _ in range(8 if sequence == 2 else 1):
            count = rng.randrange(1 << counts)
            bits.put(count, counts)
            if count:
                fine = rng.randrange(2)
                bits.put(fine, 1)
            for _ in range(count):
                bits.put(rng.randrange(1 << lengths), lengths)
                order = rng.choice([0, 1, 2, 4, 7 if sequence == 2 else 12])
                bits.put(order, orders)
                if order:
                    bits.put(rng.randrange(2), 1)
                    small = rng.randrange(2)
                    bits.put(small, 1)
                    size = 3 + fine - small
                    for _ in range(order):
                        # High orders with many or large values pass 2^31,
                        # where ffmpeg loses the sign.
                        few = rng.choice([-1, 0, 0, 0, 0, 1])
                        value = few if order > 2 else rng.randrange(-(1 << size - 1), 1 << size - 1)
                        bits.put(value % (1 << size), size)
    bits.put(0, 1)
    for size, row in zip(groups, books):
        for band, book in enumerate(row):
            if not 0 < book < 12:
                continue
            count, base, offset = SHAPES[book - 1]
            for _ in range(size * (offsets[band + 1] - offsets[band]) // count):
                values = [rng.randrange(base) for _ in range(count)]
                index = 0
                for value in values:
                    index = index * base + value
                bits.code(book, index)
                if offset:
                    continue
                for value in values:
                    if value:
                        bits.put(rng.randrange(2), 1)
                for value in values:
                    if book == 11 and value == 16:
                        more = rng.randrange(9) if rng.random() < 0.2 else 0
                        bits.put((1 << more) - 1 << 1, more + 1)
                        bits.put(rng.randrange(1 << more + 4), more + 4)


def frame(rng, rate, channels, previous):
    bits = Bits()
    if rng.random() < 0.3:
        # Data for others, then filling.
        bits.put(4, 3)
        bits.put(0, 5)
        bits.put(3, 8)
        bits.put(rng.randrange(1 << 24), 24)
        bits.put(6, 3)
        bits.put(15, 4)
        bits.put(4, 8)
        bits.put(rng.randrange(1 << 20), 8 * 18)
    for tag, element in enumerate({1: [0], 2: [1], 6: [0, 1, 1, 3]}[channels]):
        bits.put(element, 3)
        bits.put(tag, 4)
        if element != 1:
            info = layout(rng, rate, previous.get(tag, 0)) if element == 0 else (0, 0, 3, [1], TABLES[LONG[rate]])
            previous[tag] = info[0]
            channel(bits, rng, info, False)
            continue
        shared = rng.random() < 0.8
        mask = 0
        bits.put(int(shared), 1)
        info = layout(rng, rate, previous.get(tag, 0))
        previous[tag] = info[0]
        if shared:
            put_layout(bits, info)
            mask = rng.randrange(3)
            bits.put(mask, 2)
            if mask == 1:
                for _ in range(len(info[3]) * info[2]):
                    bits.put(rng.randrange(2), 1)
        channel(bits, rng, info, shared)
        # Intensity stereo under a mask of all bands is read in two ways.
        channel(bits, rng, info, shared, shared and mask != 2, mask == 0)
    bits.put(7, 3)
    return bits.bytes()


def main(out, seed, rate, channels, frames):
    rng = random.Random(seed)
    previous = {}
    stream = b""
    while frames:
        before = dict(previous)
        payload = frame(rng, rate, channels, previous)
        size = len(payload) + 7
        if size > 768 * channels:
            previous = before
            continue
        header = 0xFFF1 << 40 | 1 << 38 | rate << 34 | channels << 30 | size << 13 | 0x7FF << 2
        stream += header.to_bytes(7, "big") + payload
        frames -= 1
    Path(out).write_bytes(stream)


if __name__ == "__main__":
    main(sys.argv[1], *map(int, sys.argv[2:]))
