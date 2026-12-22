"""libsndfile (through soundfile) speed rows for the audio class.

Writes $COMPARE_RESULTS/c-libsndfile.csv with the columns of CSV_HEADER in
src/lib.rs, for the cases of src/speed/audio.rs, with the timing rule of
`measure`. --quick only checks that the code runs: never publish its numbers.
"""

import io
import os
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf

COMPARE = Path(__file__).resolve().parent.parent
INPUTS = Path(os.environ.get("COMPARE_INPUTS", COMPARE / "inputs"))
RESULTS = Path(os.environ.get("COMPARE_RESULTS", COMPARE / "results"))
CSV_HEADER = "class,format,op,input,file_bytes,work,work_unit,lib,median_ns,runs,peak_bytes,note"
LIB = "c:libsndfile"
INPUT = "music"
# (file extension, Primateria format name)
DECODE = [("wav", "wav"), ("aiff", "aiff"), ("flac", "flac"), ("mp3", "mp3"), ("ogg", "vorbis"), ("opus", "opus")]
ENCODE = [("wav", "WAV"), ("flac", "FLAC"), ("aiff", "AIFF")]


def measure(quick, f):
    """(median ns, runs): warmup, then runs until the budget and the minimum count are met."""
    warmup, budget, min_runs = (1, 0.2, 3) if quick else (1, 0.6, 3)
    t0 = time.perf_counter_ns()
    f()
    if time.perf_counter_ns() - t0 > 1e9:  # slow case: no more warmup, 1 run (SLOW in src/lib.rs)
        warmup, min_runs = 0, 1
    for _ in range(warmup - 1):
        f()
    times = []
    start = time.perf_counter()
    while len(times) < 500 and (len(times) < min_runs or time.perf_counter() - start < budget):
        t = time.perf_counter_ns()
        f()
        times.append(time.perf_counter_ns() - t)
    times.sort()
    return times[len(times) // 2], len(times)


def decode(data):
    return sf.read(io.BytesIO(data), dtype="int16")[0]


def encode(pcm, rate, fmt):
    out = io.BytesIO()
    sf.write(out, pcm, rate, format=fmt, subtype="PCM_16")
    return out


def row(fmt, op, file_bytes, work, timing, note=""):
    median, runs = timing
    note = note.replace(",", ";")
    return f"audio,{fmt},{op},{INPUT},{file_bytes},{work},samples,{LIB},{median},{runs},0,{note}"


def main():
    quick = "--quick" in sys.argv[1:]
    rows = []
    wav = (INPUTS / "audio" / f"{INPUT}.wav").read_bytes()
    source, rate = sf.read(io.BytesIO(wav), dtype="int16")

    for ext, fmt in DECODE:
        data = (INPUTS / "audio" / f"{INPUT}.{ext}").read_bytes()
        try:
            pcm = decode(data)
        except sf.LibsndfileError as e:
            print(f"{ext}: libsndfile cannot read it ({e}); skipped", file=sys.stderr)
            continue
        if fmt == "opus":
            note = f"libsndfile frames {pcm.shape[0]} at 48 kHz"
        elif fmt in ("mp3", "vorbis"):
            note = f"libsndfile frames {pcm.shape[0]} vs wav {source.shape[0]}"
        elif fmt != "wav":
            note = "libsndfile exact vs wav" if np.array_equal(pcm, source) else "libsndfile MISMATCH vs wav"
        else:
            note = ""
        rows.append(row(fmt, "decode", len(data), pcm.size, measure(quick, lambda: decode(data)), note))

    for ext, sf_format in ENCODE:
        out = encode(source, rate, sf_format).getvalue()
        back = decode(out)
        note = "libsndfile round trip " + ("exact" if np.array_equal(back, source) else "MISMATCH")
        timing = measure(quick, lambda: encode(source, rate, sf_format))
        rows.append(row(ext, "encode", len(out), source.size, timing, note))

    RESULTS.mkdir(parents=True, exist_ok=True)
    path = RESULTS / "c-libsndfile.csv"
    path.write_text(CSV_HEADER + "\n" + "".join(r + "\n" for r in rows), encoding="utf-8")
    print(f"audio: {len(rows)} rows -> {path}", file=sys.stderr)


if __name__ == "__main__":
    main()
