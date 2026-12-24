"""Puts HEVC pictures into HEIC files, in each way the standard allows.

    python heif.py <folder>

`fixtures.sh` runs it on the folder that has the streams it made there. The
.heic files take the names in FILES. The script of AVIF has its boxes from here.
"""

import struct
import sys
from pathlib import Path

FOLDER = Path(sys.argv[1])
ALPHA = b"urn:mpeg:hevc:2015:auxid:1\0"
CICP_ALPHA = b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0"
GAIN = b"urn:com:apple:photo:2020:aux:hdrgainmap\0"


def box(kind, *parts, long=False):
    data = b"".join(parts)
    if long:
        return struct.pack(">I4sQ", 1, kind, len(data) + 16) + data
    return struct.pack(">I4s", len(data) + 8, kind) + data


def full(kind, version, flags, *parts):
    return box(kind, struct.pack(">I", version << 24 | flags), *parts)


def stream(name):
    """The hvcC box and the item data of a stream with start codes."""
    data = (FOLDER / name).read_bytes().replace(b"\0\0\0\1", b"\0\0\1")
    units = [unit for unit in data.split(b"\0\0\1") if unit]
    sets, rest = [], []
    for unit in units:
        kind = unit[0] >> 1 & 63
        if kind in (32, 33, 34):
            sets.append(struct.pack(">BHH", kind, 1, len(unit)) + unit)
        elif kind < 32:
            rest.append(struct.pack(">I", len(unit)) + unit)
    # Nothing but the size of lengths and the sets is read.
    config = b"\1" + bytes(20) + b"\3" + bytes([len(sets)]) + b"".join(sets)
    return box(b"hvcC", config), b"".join(rest)


def size(width, height):
    return full(b"ispe", 0, 0, struct.pack(">II", width, height))


def nclx(primaries, transfer, matrix, is_full):
    return box(b"colr", b"nclx", struct.pack(">HHHB", primaries, transfer, matrix, is_full << 7))


def clap(*numbers):
    return box(b"clap", struct.pack(">8i", *numbers))


def coded(name, *properties, **more):
    config, data = stream(name)
    return dict(kind=b"hvc1", data=data, properties=[config, *properties], **more)


def grid(rows, columns, width, height, tiles, *properties, long=False, **more):
    shape = struct.pack(">BBBB", 0, long, rows - 1, columns - 1)
    shape += struct.pack(">II" if long else ">HH", width, height)
    return dict(kind=b"grid", data=shape, properties=list(properties), references={b"dimg": tiles}, **more)


def exif(orientation, about, before=b""):
    """A TIFF header with an orientation, after `before`."""
    tiff = b"MM\0\x2a\0\0\0\x08" + struct.pack(">HHHIHHI", 1, 0x112, 3, 1, orientation, 0, 0)
    data = struct.pack(">I", len(before)) + before + tiff
    return dict(kind=b"Exif", data=data, properties=[], references={b"cdsc": [about]})


def auxiliary(item, about, kind):
    item["properties"].append(full(b"auxC", 0, 0, kind))
    item["references"] = {b"auxl": [about]}
    return item


def heic(items, primary=1, long=False, split=1, in_idat=(b"grid",), brands=b"mif1heic", essential=(b"hvcC", b"irot", b"imir", b"clap"), major=b"heic"):
    """A file of `items`, numbered from 1. `long` takes the larger version of
    each box, and `split` is the number of pieces the data of an item is in."""
    number = (lambda value: struct.pack(">I", value)) if long else (lambda value: struct.pack(">H", value))
    entries = [
        full(b"infe", 3 if long else 2, 0, number(at), b"\0\0", item["kind"], b"\0")
        for at, item in enumerate(items, 1)
    ]
    references = [
        box(kind, number(at), struct.pack(">H", len(to)), *map(number, to))
        for at, item in enumerate(items, 1)
        for kind, to in item.get("references", {}).items()
    ]
    properties = list(dict.fromkeys(p for item in items for p in item["properties"]))
    links = []
    for at, item in enumerate(items, 1):
        links.append(number(at) + bytes([len(item["properties"])]))
        for p in item["properties"]:
            index = properties.index(p) + 1
            must = p[4:8] in essential
            links.append(struct.pack(">H", index | must << 15) if long else bytes([index | must << 7]))
    idat, pools = b"", []
    for item in items:
        pools.append(item["kind"] in in_idat)
        if pools[-1]:
            idat += item["data"]

    def places(start):
        out, at = [], [start, 0]
        for id, (item, pool) in enumerate(zip(items, pools), 1):
            data = item["data"]
            step = -(-len(data) // split)
            pieces = [data[i : i + step] for i in range(0, len(data), step)]
            base = at[pool]
            out.append(number(id) + struct.pack(">HHIH", pool, 0, base, len(pieces)))
            done = 0
            for piece in pieces:
                # The index is not used, and the size of offsets is another.
                out.append((b"\0\0\0\7" if long else b"") + struct.pack(">QQ" if long else ">II", done, len(piece)))
                done += len(piece)
            at[pool] += done
        head = b"\x88\x44" if long else b"\x44\x40"
        return full(b"iloc", 2 if long else 1, 0, head, number(len(items)), *out)

    def meta(start):
        count = struct.pack(">I" if long else ">H", len(items))
        return full(
            b"meta", 0, 0,
            full(b"hdlr", 0, 0, bytes(4), b"pict", bytes(13)),
            full(b"pitm", long, 0, number(primary)),
            places(start),
            full(b"iinf", long, 0, count, *entries),
            full(b"iref", long, 0, *references) if references else b"",
            box(
                b"iprp",
                box(b"ipco", *properties),
                full(b"ipma", long, long, struct.pack(">I", len(items)), *links),
            ),
            box(b"idat", idat) if idat else b"",
        )

    head = box(b"ftyp", major, bytes(4), brands)
    before = 16 if long else 8
    start = len(head) + len(meta(0)) + before
    data = b"".join(item["data"] for item, pool in zip(items, pools) if not pool)
    return head + meta(start) + box(b"mdat", data, long=long)


PROFILE = bytes(16) + b"RGB " + bytes(108)
TURNED = box(b"irot", b"\3")
TILES = [f"tile-{at}.hevc" for at in range(6)]
ALIKE = size(64, 64)


def tiled(**more):
    """What phones write: tiles, a small copy and a map for HDR screens."""
    return [
        grid(2, 3, 149, 99, [2, 3, 4, 5, 6, 7], box(b"colr", b"prof", PROFILE), size(149, 99), TURNED, **more),
        *(coded(name, ALIKE) for name in TILES),
        auxiliary(coded("gray.hevc", size(70, 50)), 1, GAIN),
        coded("single.hevc", size(70, 50), references={b"thmb": [1]}),
        exif(6, 1, b"Exif\0\0"),
    ]


if __name__ == "__main__":
    FILES = {
        "heic-single": heic([coded("single.hevc", size(70, 50))]),
        "heic-grid": heic(tiled()),
        "heic-long-boxes": heic(tiled(long=True), long=True, split=3),
        "heic-gray": heic([coded("gray.hevc", size(70, 50), box(b"imir", b"\1"))]),
        "heic-alpha": heic([
            coded("bt709.hevc", nclx(1, 13, 1, 0), size(70, 50)),
            auxiliary(coded("gray.hevc", size(70, 50)), 1, ALPHA),
        ]),
        "heic-gray-alpha": heic([
            auxiliary(coded("gray.hevc", size(70, 50)), 2, CICP_ALPHA),
            coded("gray-full.hevc", size(70, 50)),
        ], primary=2),
        "heic-10-bit": heic([coded("bt2020-10.hevc", nclx(9, 14, 9, 1), size(70, 50))], brands=b"mif1heix"),
        # 40 by 30 from (11, 5), then turned left and mirrored left to right.
        "heic-cropped": heic([coded(
            "single.hevc", size(70, 50), clap(40, 1, 30, 1, -4, 1, -5, 1), box(b"irot", b"\1"), box(b"imir", b"\1"),
        )]),
        "unsupported-overlay": heic([
            dict(kind=b"iovl", data=bytes(24), properties=[size(70, 50)], references={b"dimg": [2]}),
            coded("single.hevc", size(70, 50)),
        ]),
        "unsupported-hdr": heic([coded("bt2020-10.hevc", nclx(9, 16, 9, 0), size(70, 50))]),
        "unsupported-premultiplied": heic([
            coded("single.hevc", size(70, 50), references={b"prem": [2]}),
            auxiliary(coded("gray.hevc", size(70, 50)), 1, ALPHA),
        ]),
        "unsupported-property": heic([
            coded("single.hevc", size(70, 50), box(b"new!")),
        ], essential=(b"hvcC", b"new!")),
    }

    for name, data in FILES.items():
        (FOLDER / f"{name}.heic").write_bytes(data)
