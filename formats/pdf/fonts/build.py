"""Makes ../src/glyphs.bin, the glyphs the PDF encoder draws where the fonts that every
reader has end. Run it with fontTools 4.53 and a folder that holds these files:

LiberationSans-Regular.ttf, LiberationMono-Regular.ttf   2.1.4, github.com/liberationfonts
NotoSans-Regular.ttf                                      2.012, github.com/notofonts
NotoSansJP-Regular.otf                                    2.002, github.com/notofonts
NotoEmoji[wght].ttf                                       3.002, github.com/google/fonts
NotoSansMath-Regular.ttf                                  3.000, github.com/notofonts
NotoSansSymbols2-Regular.ttf                              2.008, github.com/notofonts

    python build.py path/to/that/folder

The file is compressed (zlib) and little-endian: the number of glyphs (u16), and then for
all of them their characters (u32), their widths (u16), the lengths of the four parts of
their outlines (four times u16), and those parts. Together, the parts are an outline as in
a TrueType `glyf` table, 1000 units to the em, without hints or composite glyphs: its head,
its points' flags, their x and their y. Apart, they compress better.
"""

import struct
import sys
import unicodedata
import zlib
from pathlib import Path

from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

EM = 1000


def span(*ranges):
    return {c for first, last in ranges for c in range(first, last + 1)}


WINDOWS_1252 = {
    ord(bytes([b]).decode("cp1252")) for b in range(256) if b not in (0x81, 0x8D, 0x8F, 0x90, 0x9D)
}
# No script whose letters join, or that runs from right to left: the encoder does neither.
LETTERS = span((0x100, 0x52F), (0x1D00, 0x1FFF), (0x2000, 0x200A), (0x2010, 0x2027))
LETTERS |= span((0x202F, 0x205F), (0x2070, 0x218F), (0x2C60, 0x2C7F), (0xA720, 0xA7FF))
LETTERS |= span((0xFB00, 0xFB06), (0xFFFD, 0xFFFD))
SYMBOLS = span((0x20D0, 0x20FF), (0x2190, 0x2BFF), (0x1F100, 0x1F1FF), (0x1F300, 0x1FAFF))
MATH = LETTERS | SYMBOLS | span((0x1D400, 0x1D7FF))

# The first font that has a character gives its glyph, with points on a grid of so many
# units. The symbols of the fixed-width font come before those of the other: trees drawn
# in code keep their columns.
SOURCES = [
    ("LiberationMono-Regular.ttf", span((0x2190, 0x25FF)), 1),
    ("LiberationSans-Regular.ttf", LETTERS | SYMBOLS, 1),
    ("NotoSans-Regular.ttf", LETTERS, 1),
    ("NotoEmoji[wght].ttf", SYMBOLS, 8),
    ("NotoSansMath-Regular.ttf", MATH, 4),
    ("NotoSansSymbols2-Regular.ttf", SYMBOLS, 4),
    # Numbers in circles and Roman ones, and kana, whose tsu is the face of a shrug.
    ("NotoSansJP-Regular.otf", LETTERS | SYMBOLS | span((0x3041, 0x30FF)), 4),
]

# Joiners, marks of direction, variation selectors and the tags of flags show nothing.
UNSEEN = span((0x200B, 0x200F), (0x202A, 0x202E), (0x2060, 0x2064), (0x2066, 0x206F))
UNSEEN |= span((0xFE00, 0xFE0F), (0xFEFF, 0xFEFF), (0xE0020, 0xE007F))
# Spaces and a hyphen that no font here has, by width or by the character they look like.
SPACES = {0x2000: 500, 0x2001: 1000, 0x2002: 500, 0x2003: 1000, 0x2004: 333, 0x2005: 250}
SPACES |= {0x2006: 167, 0x2007: 556, 0x2008: 278, 0x2009: 200, 0x200A: 100, 0x202F: 200}
SPACES |= {0x205F: 222, 0x3000: 1000}
ALIKE = {0x2011: 0x2010, 0x2126: 0x3A9, 0x212A: ord("K"), 0x212B: ord("Å")}


def outline(shapes, name, grid):
    shape = DecomposingRecordingPen(shapes)
    shapes[name].draw(shape)
    pen = TTGlyphPen(None)
    scale = EM / shapes.font["head"].unitsPerEm
    # Only the Japanese font has cubic curves.
    shape.replay(TransformPen(Cu2QuPen(pen, max_err=1), (scale, 0, 0, scale, 0, 0)))
    glyph = pen.glyph()
    if not glyph.numberOfContours:
        return b"", b"", b"", b""
    for i, (x, y) in enumerate(glyph.coordinates):
        glyph.coordinates[i] = round(x / grid) * grid, round(y / grid) * grid
    glyph.recalcBounds(None)
    data = glyph.compile(None, recalcBBoxes=False)
    contours, points = glyph.numberOfContours, len(glyph.coordinates)
    flags = at = 10 + 2 * contours + 2
    across = down = 0
    while points:
        flag, repeat = data[at], 1
        at += 1
        if flag & 8:
            repeat += data[at]
            at += 1
        points -= repeat
        across += repeat * (1 if flag & 2 else 0 if flag & 16 else 2)
        down += repeat * (1 if flag & 4 else 0 if flag & 32 else 2)
    # What is left is padding.
    return data[:flags], data[flags:at], data[at : at + across], data[at + across :][:down]


def main(folder):
    glyphs = [(char, 0, (b"",) * 4) for char in sorted(UNSEEN)]
    glyphs += [(char, width, (b"",) * 4) for char, width in SPACES.items()]
    seen = WINDOWS_1252 | {char for char, *_ in glyphs}
    for name, wanted, grid in SOURCES:
        font = TTFont(folder / name)
        if "fvar" in font:
            font = instantiateVariableFont(font, {"wght": 400})
        shapes = font.getGlyphSet()
        cmap = font.getBestCmap()
        cmap.update({char: cmap[like] for char, like in ALIKE.items() if like in cmap})
        # Letters that look alike are next to each other, which compresses better.
        near = lambda char: (unicodedata.normalize("NFKD", chr(char))[0], char)
        chars = sorted((cmap.keys() & wanted) - seen, key=near)
        seen.update(chars)
        for char in chars:
            width = round(shapes[cmap[char]].width * EM / font["head"].unitsPerEm)
            glyphs.append((char, width, outline(shapes, cmap[char], grid)))
        print(f"{name}: {len(chars)} characters")
    chars, widths, outlines = zip(*glyphs)
    data = struct.pack("<H", len(glyphs))
    data += struct.pack(f"<{len(glyphs)}I", *chars) + struct.pack(f"<{len(glyphs)}H", *widths)
    parts = list(zip(*outlines))
    for part in parts:
        data += struct.pack(f"<{len(glyphs)}H", *map(len, part))
    data += b"".join(b"".join(part) for part in parts)
    packed = zlib.compress(data, 9)
    (Path(__file__).parent.parent / "src" / "glyphs.bin").write_bytes(packed)
    print(f"{len(glyphs)} glyphs, {len(data)} bytes, compressed {len(packed)}")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
