"""Makes ttf-letters.ttf and woff-letters.woff with Python alone, from outlines of Liberation Sans and Noto Sans
Math in ../../../pdf/src/glyphs.bin (see OFL.txt). It is a modified version of them, with a name of its own.

    python build.py

woff2-letters.woff2 is that font as another encoder writes it, with the transform of hmtx too:

    node -e "require('wawoff2').compress(fs.readFileSync('ttf-letters.ttf')).then(f => fs.writeFileSync('woff2-letters.woff2', f))"
"""

import struct
import zlib
from pathlib import Path

HERE = Path(__file__).parent
LETTERS = " ΔΩЖДфя∑"
TRUETYPE = b"\0\1\0\0"


def outlines():
    """The width and the glyf record of each character that glyphs.bin has."""
    data = zlib.decompress((HERE / "../../../pdf/src/glyphs.bin").read_bytes())
    (count,) = struct.unpack_from("<H", data)
    chars = struct.unpack_from(f"<{count}I", data, 2)
    widths = struct.unpack_from(f"<{count}H", data, 2 + 4 * count)
    lengths = struct.unpack_from(f"<{4 * count}H", data, 2 + 6 * count)
    records, at = [b""] * count, 2 + 14 * count
    for i, length in enumerate(lengths):
        records[i % count] += data[at : at + length]
        at += length
    return {chr(c): (w, r) for c, w, r in zip(chars, widths, records)}


def simple(record, code=b"", overlap=False, box=None):
    """A record with instructions, with its first flag saying that contours overlap, or with another box."""
    contours = struct.unpack_from(">h", record)[0]
    ends = 10 + 2 * contours
    head = bytearray(record[:ends])
    if box:
        head[2:10] = struct.pack(">4h", *box)
    points = bytearray(record[ends + 2 :])
    points[0] |= 64 if overlap else 0
    return bytes(head) + struct.pack(">H", len(code)) + code + bytes(points)


def checksum(data):
    data += bytes(-len(data) % 4)
    return sum(struct.unpack(f">{len(data) // 4}I", data)) & 0xFFFFFFFF


def build():
    source = outlines()
    source.setdefault(" ", (278, b""))
    push_and_pop = bytes([0xB0, 0, 0x21])
    glyphs = [(500, b"")]
    for c in LETTERS:
        width, record = source[c]
        if c == "Δ":
            record = simple(record, code=push_and_pop)
        elif c == "Ω":
            record = simple(record, overlap=True)
        elif c == "Ж":
            # One unit wider than its points on the right.
            x0, y0, x1, y1 = struct.unpack_from(">4h", record, 2)
            record = simple(record, box=(x0, y0, x1 + 1, y1))
        glyphs.append((width, record))
    # Two letters as one glyph, the second at half size, with instructions.
    first, second = 1 + LETTERS.index("Д"), 1 + LETTERS.index("я")
    boxes = [struct.unpack_from(">4h", glyphs[i][1], 2) for i in (first, second)]
    shift = glyphs[first][0]
    a, b = boxes[0], [v // 2 + d for v, d in zip(boxes[1], (shift, 0, shift, 0))]
    box = (min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3]))
    composite = struct.pack(">h4h", -1, *box)
    composite += struct.pack(">HHbb", 0x0002 | 0x0020, first, 0, 0)
    composite += struct.pack(">HHhhh", 0x0001 | 0x0002 | 0x0008 | 0x0100, second, shift, 0, 0x2000)
    composite += struct.pack(">H", len(push_and_pop)) + push_and_pop
    glyphs.append((shift, composite))
    # The same width to the end, so that hmtx gives it once.
    glyphs += [(shift, glyphs[second][1])]

    glyf, loca = b"", [0]
    for _, record in glyphs:
        glyf += record + bytes(-len(record) % 2)
        loca.append(len(glyf) // 2)
    lefts = [struct.unpack_from(">h", r, 2)[0] if r else 0 for _, r in glyphs]
    long = len(glyphs) - 1
    hmtx = b"".join(struct.pack(">Hh", w, x) for (w, _), x in zip(glyphs[:long], lefts))
    hmtx += struct.pack(">h", lefts[-1])
    contours = [struct.unpack_from(">h", r)[0] if r else 0 for _, r in glyphs]
    points = [struct.unpack_from(">H", r, 8 + 2 * n)[0] + 1 if n > 0 else 0 for (_, r), n in zip(glyphs, contours)]
    records = [struct.unpack_from(">4h", r, 2) for _, r in glyphs if r]
    bounds = [f(column) for f, column in zip((min, min, max, max), zip(*records))]

    codes = sorted([(ord(c), i + 1) for i, c in enumerate(LETTERS)] + [(0xE000, len(LETTERS) + 1), (0xE001, len(LETTERS) + 2)])
    codes.append((0xFFFF, 0))
    power = len(codes).bit_length() - 1
    cmap = struct.pack(f">HHHHI", 0, 1, 3, 1, 12)
    segments = [c for c, _ in codes]
    body = struct.pack(">HHHH", 2 * len(codes), 2 << power, power, 2 * len(codes) - (2 << power))
    body += struct.pack(f">{len(codes)}H", *segments) + bytes(2) + struct.pack(f">{len(codes)}H", *segments)
    body += struct.pack(f">{len(codes)}H", *((g - c) & 0xFFFF for c, g in codes)) + bytes(2 * len(codes))
    cmap += struct.pack(">HHH", 4, len(body) + 6, 0) + body

    names = {1: "Primateria Letters", 2: "Regular", 4: "Primateria Letters", 6: "PrimateriaLetters", 13: "SIL Open Font License 1.1"}
    strings, name = b"", b""
    for number, text in names.items():
        text = text.encode("utf-16-be")
        name += struct.pack(">6H", 3, 1, 0x409, number, len(text), len(strings))
        strings += text
    name = struct.pack(">HHH", 0, len(names), 6 + len(name)) + name + strings

    widest = max(w for w, _ in glyphs)
    os2 = struct.pack(">HhHHH", 4, 500, 400, 5, 0) + struct.pack(">11h", *[0] * 11) + bytes(10) + bytes(16)
    os2 += b"NONE" + struct.pack(">HHH", 0x40, 0x20, 0xE001) + struct.pack(">hhhHH", 800, -200, 0, 1000, 300)
    os2 += bytes(8) + struct.pack(">hhHHH", 500, 700, 0, 0x20, 2)
    tables = {
        b"OS/2": os2,
        b"cmap": cmap,
        b"glyf": glyf,
        b"head": struct.pack(">IIIIHHQQ4hHHhhh", 0x10000, 0x10000, 0, 0x5F0F3CF5, 3, 1000, 0, 0, *bounds, 0, 8, 2, 0, 0),
        b"hhea": struct.pack(">I3hH3h3h4hhH", 0x10000, 1000, -300, 0, widest, min(lefts), 0, bounds[2], 1, 0, 0, 0, 0, 0, 0, 0, long),
        b"hmtx": hmtx,
        b"loca": struct.pack(f">{len(loca)}H", *loca),
        b"maxp": struct.pack(">I14H", 0x10000, len(glyphs), max(points), max(contours), 200, 20, 1, 0, 0, 0, 0, 1, 16, 2, 1),
        b"name": name,
        b"post": struct.pack(">IIhhIIIII", 0x30000, 0, -100, 50, 0, 0, 0, 0, 0),
        # A signature without signers, as fontTools makes to please old programs.
        b"DSIG": struct.pack(">IHH", 1, 0, 0),
    }
    return dict(sorted(tables.items()))


def sfnt(tables):
    power = len(tables).bit_length() - 1
    head = TRUETYPE + struct.pack(">4H", len(tables), 16 << power, power, 16 * len(tables) - (16 << power))
    body, at = b"", 12 + 16 * len(tables)
    for tag, table in tables.items():
        head += struct.pack(">4sIII", tag, checksum(table), at + len(body), len(table))
        body += table + bytes(-len(table) % 4)
    file = bytearray(head + body)
    where = at + sum(len(t) + -len(t) % 4 for tag, t in tables.items() if tag < b"head")
    file[where + 8 : where + 12] = struct.pack(">I", (0xB1B0AFBA - checksum(bytes(file))) & 0xFFFFFFFF)
    tables[b"head"] = bytes(file[where : where + 54])
    return bytes(file)


def woff(tables, size):
    entries, body, start = b"", b"", 44 + 20 * len(tables)
    for tag, table in tables.items():
        packed = min(table, zlib.compress(table, 9), key=len)
        plain = table[:8] + bytes(4) + table[12:] if tag == b"head" else table
        entries += struct.pack(">4s4I", tag, start + len(body), len(packed), len(table), checksum(plain))
        body += packed + bytes(-len(packed) % 4)
    metadata = zlib.compress(b'<?xml version="1.0"?><metadata version="1.0"/>')
    head = struct.pack(">4s4sIHHIHH", b"wOFF", TRUETYPE, start + len(body) + len(metadata), len(tables), 0, size, 1, 0)
    head += struct.pack(">5I", start + len(body), len(metadata), 46, 0, 0)
    return head + entries + body + metadata


tables = build()
ttf = sfnt(tables)
(HERE / "ttf-letters.ttf").write_bytes(ttf)
(HERE / "woff-letters.woff").write_bytes(woff(tables, len(ttf)))
