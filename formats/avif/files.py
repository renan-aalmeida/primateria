"""Puts AV1 pictures into AVIF files, in each way the standard allows.

    python files.py <folder>

`fixtures.sh` runs it on the folder that has the streams it made there. The
.avif files take the names in FILES.
"""

import sys
from functools import partial
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent.parent / "heic"))
from heif import ALPHA, CICP_ALPHA, FOLDER, GAIN, PROFILE, TURNED, auxiliary, box, clap, exif, grid, heic, nclx, size

avif = partial(heic, brands=b"mif1avif", major=b"avif", essential=(b"av1C", b"irot", b"imir", b"clap"))


def stream(name):
    """The av1C box and the item data of a stream."""
    data = (FOLDER / name).read_bytes()
    headers, rest, at = b"", b"", 0
    while at < len(data):
        length, shift, end = 0, 0, at + 1
        while True:
            byte = data[end]
            length |= (byte & 127) << shift
            shift, end = shift + 7, end + 1
            if byte < 128:
                break
        unit = data[at : end + length]
        kind = unit[0] >> 3 & 15
        if kind == 1:
            headers += unit
        elif kind != 2:
            rest += unit
        at = end + length
    # Nothing but the headers is read.
    return box(b"av1C", b"\x81" + bytes(3) + headers), rest


def coded(name, *properties, **more):
    config, data = stream(name)
    return dict(kind=b"av01", data=data, properties=[config, *properties], **more)


WHOLE = size(70, 50)
ALIKE = size(64, 64)


def tiled(**more):
    return [
        grid(2, 3, 149, 99, [2, 3, 4, 5, 6, 7], box(b"colr", b"prof", PROFILE), size(149, 99), TURNED, **more),
        *(coded(f"tile-{at}.obu", ALIKE) for at in range(6)),
        auxiliary(coded("gray.obu", WHOLE), 1, GAIN),
        coded("single.obu", WHOLE, references={b"thmb": [1]}),
        exif(6, 1, b"Exif\0\0"),
    ]


FILES = {
    "avif-grid": avif(tiled()),
    "avif-long-boxes": avif(tiled(long=True), long=True, split=3),
    "avif-gray": avif([coded("gray.obu", WHOLE, box(b"imir", b"\1"))]),
    "avif-alpha": avif([
        coded("bt709.obu", nclx(1, 13, 1, 0), WHOLE),
        auxiliary(coded("gray-full.obu", WHOLE), 1, ALPHA),
    ]),
    "avif-gray-alpha": avif([
        auxiliary(coded("gray-full.obu", WHOLE), 2, CICP_ALPHA),
        coded("gray.obu", WHOLE),
    ], primary=2),
    "avif-premultiplied": avif([
        coded("bt709.obu", nclx(1, 13, 1, 0), WHOLE, references={b"prem": [2]}),
        auxiliary(coded("gray-full.obu", WHOLE), 1, CICP_ALPHA),
    ]),
    "avif-10-bit": avif([coded("bt2020-10.obu", nclx(9, 14, 9, 1), WHOLE)]),
    "avif-422-12-bit": avif([coded("422.obu", WHOLE)]),
    "avif-444": avif([coded("444.obu", WHOLE)]),
    "avif-rgb": avif([coded("rgb.obu", WHOLE)]),
    "avif-corner": avif([coded("corner.obu", WHOLE)]),
    # 40 by 30 from (11, 5), then turned left and mirrored left to right.
    "avif-cropped": avif([coded(
        "single.obu", WHOLE, clap(40, 1, 30, 1, -4, 1, -5, 1), box(b"irot", b"\1"), box(b"imir", b"\1"),
    )]),
    "unsupported-overlay": avif([
        dict(kind=b"iovl", data=bytes(24), properties=[WHOLE], references={b"dimg": [2]}),
        coded("single.obu", WHOLE),
    ]),
    "unsupported-hdr": avif([coded("bt2020-10.obu", nclx(9, 16, 9, 0), WHOLE)]),
    "unsupported-property": avif([
        coded("single.obu", WHOLE, box(b"a1op", b"\1")),
    ], essential=(b"av1C", b"a1op")),
    "unsupported-layers": avif([coded("two.obu", WHOLE)]),
}

for name, data in FILES.items():
    (FOLDER / f"{name}.avif").write_bytes(data)
