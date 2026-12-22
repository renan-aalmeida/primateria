"""Pillow image speed, the C reference for `primateria-compare speed images`, and
libheif for HEIC, through pillow-heif.

Same cases as src/speed/images.rs; writes $COMPARE_RESULTS/c-pillow.csv
(default compare/results) with the Row columns of src/lib.rs, peak_bytes 0.
Timing follows `measure` there. --quick only checks that the code runs:
never publish its numbers.

Encode notes say whether Pillow decodes its own lossless output back to the
source pixels (this script has no `image` crate to check with).
"""

import io
import os
import sys
import time
from pathlib import Path

import pillow_heif
from PIL import Image, ImageChops, ImageStat

COMPARE = Path(__file__).resolve().parent.parent
INPUTS = Path(os.environ.get("COMPARE_INPUTS", COMPARE / "inputs")) / "images"
RESULTS = Path(os.environ.get("COMPARE_RESULTS", COMPARE / "results"))
HEADER = "class,format,op,input,file_bytes,work,work_unit,lib,median_ns,runs,peak_bytes,note"
QUICK = "--quick" in sys.argv
pillow_heif.register_heif_opener(decode_threads=1, thumbnails=False)

NAMES = ["kodim01", "kodim05", "kodim23", "large"]
# Pillow's QOI codec is pure Python (QoiImagePlugin's PyDecoder and PyEncoder),
# not C, and takes minutes per large image: no QOI rows here.

# File suffix in inputs/images/, Primateria format name.
FILES = [
    ("png", "png"),
    ("jpg", "jpeg"),
    ("lossy.webp", "webp"),
    ("lossless.webp", "webp"),
    ("bmp", "bmp"),
    ("gif", "gif"),
    ("tif", "tiff"),
    ("tga", "tga"),
    ("ppm", "pnm"),
    ("heic", "heic"),
]
# Primateria format name, Pillow format, save options, lossless, what the defaults do.
ENCODES = [
    ("png", "PNG", {}, True, "zlib level 6 / adaptive filter"),
    ("jpeg", "JPEG", {"quality": 90}, False, "q90 4:2:0"),
    ("webp", "WEBP", {"lossless": True}, True, "libwebp method 4"),
    ("bmp", "BMP", {}, True, "24 bpp"),
    ("tiff", "TIFF", {}, True, "uncompressed"),
    ("tga", "TGA", {}, True, "uncompressed"),
    ("pnm", "PPM", {}, True, "P6"),
]


def measure(f):
    """(median ns, runs): warmup, then runs until the budget and the minimum count are met."""
    warmup, budget, min_runs = (1, 200_000_000, 3) if QUICK else (1, 600_000_000, 3)
    t0 = time.perf_counter_ns()
    f()
    if time.perf_counter_ns() - t0 > 1e9:  # slow case: no more warmup, 1 run (SLOW in src/lib.rs)
        warmup, min_runs = 0, 1
    for _ in range(warmup - 1):
        f()
    times = []
    start = time.perf_counter_ns()
    while len(times) < 500 and (len(times) < min_runs or time.perf_counter_ns() - start < budget):
        t = time.perf_counter_ns()
        f()
        times.append(time.perf_counter_ns() - t)
    times.sort()
    return times[len(times) // 2], len(times)


def row(fmt, op, name, file_bytes, size, f, note=""):
    median, runs = measure(f)
    work = size[0] * size[1]
    note = note.replace(",", ";")
    lib = "c:libheif" if fmt == "heic" else "c:pillow"
    return f"image,{fmt},{op},{name},{file_bytes},{work},px,{lib},{median},{runs},0,{note}"


def decode(data):
    im = Image.open(io.BytesIO(data))
    im.load()
    return im


def encode(im, fmt, opts):
    out = io.BytesIO()
    im.save(out, format=fmt, **opts)
    return out.getvalue()


def round_trip(out, source):
    """"round trip exact", or how `out` decoded by Pillow differs from `source` (RGBA)."""
    back = decode(out).convert("RGBA")
    if back.size != source.size:
        return f"round trip MISMATCH size {back.size} vs {source.size}"
    diff = ImageChops.difference(back, source)
    top = max(hi for _, hi in diff.getextrema())
    if top == 0:
        return "round trip exact"
    mean = sum(ImageStat.Stat(diff).mean) / 4
    return f"round trip MISMATCH max diff {top} mean {mean:.3f}"


def main():
    rows = []
    for name in NAMES:
        for suffix, fmt in FILES:
            data = (INPUTS / f"{name}.{suffix}").read_bytes()
            kind, _, _ = suffix.rpartition(".")
            input_name = f"{name}.{kind}" if kind else name
            size = decode(data).size
            rows.append(row(fmt, "decode", input_name, len(data), size, lambda: decode(data)))
    for name in ["kodim23", "large"]:
        im = decode((INPUTS / f"{name}.png").read_bytes())
        source = im.convert("RGBA")
        for fmt, pil_fmt, opts, lossless, setting in ENCODES:
            out = encode(im, pil_fmt, opts)
            check = round_trip(out, source) if lossless else ""
            if lossless and check != "round trip exact":
                print(f"encode {fmt} {name}: {check}", file=sys.stderr)
            note = "c:pillow: " + " / ".join(p for p in (check, setting) if p)
            rows.append(row(fmt, "encode", name, len(out), im.size, lambda: encode(im, pil_fmt, opts), note))
        opts = {"quality": 80}
        size = len(encode(im, "WEBP", opts))
        note = f"c:pillow: q80; libwebp method 4 / {size} bytes"
        rows.append(row("webp", "encode", f"{name}.lossy", size, im.size, lambda: encode(im, "WEBP", opts), note))
    RESULTS.mkdir(parents=True, exist_ok=True)
    path = RESULTS / "c-pillow.csv"
    path.write_text(HEADER + "\n" + "".join(r + "\n" for r in rows), newline="\n")
    print(f"pillow: {len(rows)} rows -> {path}", file=sys.stderr)


if __name__ == "__main__":
    main()
