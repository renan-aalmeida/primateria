"""Writes the same book as pdf, rtf, mobi and eml, and drawing.svg.

Seeded, so every run writes the same bytes. No library made these files: each
is written here from its format's specification. Usage: python gen_documents.py
DOCUMENTS_DIR IMAGES_DIR
"""
import quopri
import random
import struct
import sys
import zlib
from pathlib import Path

WORDS = ("alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike "
         "november oscar papa São Paulo chão médico até você manhã").split()
TITLE = "The book of words"


def book(rng):
    """1500 paragraphs of 20 to 80 words: a list of words each, one of them bold."""
    return [[rng.choice(WORDS) for _ in range(rng.randint(20, 80))] for _ in range(1500)]


def pdf(paragraphs):
    """A4 pages of 11-point Helvetica in WinAnsi, a line per Tj, streams deflated."""
    lines = []
    for words in paragraphs:
        line = ""
        for word in words:
            if len(line) + len(word) > 84:
                lines.append(line)
                line = ""
            line += (" " if line else "") + word
        lines += [line, None]
    pages = [lines[at:at + 50] for at in range(0, len(lines), 50)]
    objects = [b"<</Type/Catalog/Pages 2 0 R>>", None,
               b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"]
    kids = []
    for page in pages:
        text = [b"BT /F1 11 Tf 14 TL 56 780 Td"]
        for line in page:
            text.append(b"T*" if line is None else b"(" + line.encode("cp1252") + b") Tj T*")
        data = zlib.compress(b"\n".join(text) + b"\nET", 6)
        objects.append(b"<</Length %d/Filter/FlateDecode>>stream\n%s\nendstream" % (len(data), data))
        objects.append(b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents %d 0 R"
                       b"/Resources<</Font<</F1 3 0 R>>>>>>" % len(objects))
        kids.append(b"%d 0 R" % len(objects))
    objects[1] = b"<</Type/Pages/Count %d/Kids[%s]>>" % (len(kids), b" ".join(kids))
    out, places = bytearray(b"%PDF-1.4\n"), []
    for number, body in enumerate(objects, 1):
        places.append(len(out))
        out += b"%d 0 obj%s\nendobj\n" % (number, body)
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % place for place in places)
    out += b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


def rtf(paragraphs):
    def text(word):
        return "".join(c if ord(c) < 128 else f"\\'{c.encode('cp1252').hex()}" for c in word)
    out = [r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\fswiss Arial;}}\f0\fs22"]
    for words in paragraphs:
        words = [text(word) for word in words]
        out.append(r"\pard\sa120 {\b %s} %s\par" % (words[0], " ".join(words[1:])))
    return ("\n".join(out) + "}").encode("ascii")


def palmdoc(data):
    """PalmDOC compression of a record: copies of 3 to 10 bytes from up to 2047 back.

    None before the record has shrunk: the `mobi` crate ends a record there.
    """
    out, at = bytearray(), 0
    while at < len(data):
        length = min(10, len(data) - at)
        while length > 2 and (found := data.rfind(data[at:at + length], max(0, at - 2047), at)) < 0:
            length -= 1
        if length > 2 and len(out) + 1 < at:
            out += struct.pack(">H", 0x8000 | (at - found) << 3 | length - 3)
            at += length
        elif data[at] == 32 and 64 <= data[at + 1:at + 2].ljust(1, b"\0")[0] < 128:
            out.append(data[at + 1] ^ 0x80)
            at += 2
        elif data[at] < 128:
            out.append(data[at])
            at += 1
        else:
            out += bytes([1, data[at]])
            at += 1
    return bytes(out)


def mobi(paragraphs):
    body = "".join(f"<p><b>{words[0]}</b> {' '.join(words[1:])}</p>" for words in paragraphs)
    text = f"<html><head></head><body>{body}</body></html>".encode("cp1252")
    texts = [palmdoc(text[at:at + 4096]) for at in range(0, len(text), 4096)]
    title = TITLE.encode()
    head = bytearray(248)
    struct.pack_into(">HHIHHHH", head, 0, 2, 0, len(text), len(texts), 4096, 0, 0)
    head[16:20] = b"MOBI"
    struct.pack_into(">IIII", head, 20, 232, 2, 1252, 1)  # length, a book, its code page and id
    struct.pack_into(">I", head, 36, 6)  # version
    struct.pack_into(">I", head, 80, len(texts) + 2)  # the first record that is not of the book
    struct.pack_into(">II", head, 84, len(head), len(title))
    struct.pack_into(">I", head, 104, 6)
    struct.pack_into(">HH", head, 192, 1, len(texts))  # the first and last records of the book
    # The text ends in a record of padding, as in the files of kindlegen.
    records = [bytes(head) + title + bytes(2)] + texts + [bytes(2), b"\xe9\x8e\r\n"]
    out = bytearray(b"book".ljust(32, b"\0") + bytes(28) + b"BOOKMOBI")
    out += struct.pack(">IIH", 0, 0, len(records))
    at = len(out) + 8 * len(records) + 2
    for number, record in enumerate(records):
        out += struct.pack(">II", at, number)
        at += len(record)
    return bytes(out) + bytes(2) + b"".join(records)


def eml(paragraphs):
    text = "\n\n".join(" ".join(words) for words in paragraphs) + "\n"
    body = quopri.encodestring(text.encode("utf-8")).replace(b"\n", b"\r\n")
    head = [f"Subject: {TITLE}", "From: A <a@example.com>", "To: B <b@example.com>",
            "Date: Fri, 02 Jan 2026 10:00:00 +0000", "Message-ID: <1@example.com>", "MIME-Version: 1.0",
            "Content-Type: text/plain; charset=utf-8", "Content-Transfer-Encoding: quoted-printable"]
    return "\r\n".join(head).encode() + b"\r\n\r\n" + body


def svg(rng):
    """1200 shapes on white: paths, circles, strokes, gradients, opacity and turns."""
    def color():
        return f"#{rng.randrange(1 << 24):06x}"

    def spot():
        return f"{rng.uniform(0, 1024):.1f} {rng.uniform(0, 768):.1f}"
    out = ['<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="768" viewBox="0 0 1024 768">', "<defs>"]
    for n in range(20):
        out.append(f'<linearGradient id="g{n}" x2="1" y2="1"><stop offset="0" stop-color="{color()}"/>'
                   f'<stop offset="1" stop-color="{color()}" stop-opacity="0.4"/></linearGradient>')
    out += ["</defs>", '<rect width="1024" height="768" fill="#fff"/>']
    for n in range(1200):
        paint = f'fill="url(#g{rng.randrange(20)})"' if n % 4 == 0 else f'fill="{color()}"'
        paint += f' opacity="{rng.uniform(0.3, 1):.2f}"'
        x, y, r = rng.uniform(0, 1024), rng.uniform(0, 768), rng.uniform(5, 60)
        if n % 3 == 0:
            out.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{r:.1f}" {paint}/>')
        elif n % 3 == 1:
            curve = " ".join(f"{rng.uniform(-r, r):.1f} {rng.uniform(-r, r):.1f}" for _ in range(6))
            out.append(f'<path transform="translate({x:.1f} {y:.1f}) rotate({rng.randrange(360)})" '
                       f'd="M0 0c{curve}z" {paint}/>')
        else:
            out.append(f'<path d="M{spot()}L{spot()}Q{spot()} {spot()}" fill="none" stroke="{color()}" '
                       f'stroke-width="{rng.uniform(0.5, 6):.1f}" stroke-linejoin="round" opacity="0.7"/>')
    return "\n".join(out + ["</svg>", ""]).encode()


def main(documents, images):
    documents, images = Path(documents), Path(images)
    documents.mkdir(parents=True, exist_ok=True)
    paragraphs = book(random.Random(1))
    for write in (pdf, rtf, mobi, eml):
        (documents / f"book.{write.__name__}").write_bytes(write(paragraphs))
    (images / "drawing.svg").write_bytes(svg(random.Random(2)))


if __name__ == "__main__":
    main(*sys.argv[1:3])
