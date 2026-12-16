"""C-accelerated Python data libraries on the inputs of `speed data`.

Writes $COMPARE_RESULTS/c-python.csv (default compare/results), the columns of
`CSV_HEADER` in src/lib.rs. Usage: python py/pydata_bench.py [--quick]

- c:cpython-json: json.loads / json.dumps (C scanner and encoder; compact,
  like serde_json::to_string).
- c:cpython-csv: csv.reader / csv.writer (the _csv module).
- c:expat: xml.etree.ElementTree.fromstring (expat and the C tree builder).
  Decode only: ElementTree writes XML in pure Python.
- c:libyaml: only when PyYAML has CSafeLoader.
No TOML: tomllib is pure Python.
"""
import csv
import io
import json
import os
import sys
import time
import xml.etree.ElementTree as ET
from pathlib import Path

HEADER = "class,format,op,input,file_bytes,work,work_unit,lib,median_ns,runs,peak_bytes,note"
COMPARE = Path(__file__).resolve().parent.parent
INPUTS = Path(os.environ.get("COMPARE_INPUTS", COMPARE / "inputs"))
RESULTS = Path(os.environ.get("COMPARE_RESULTS", COMPARE / "results"))


def measure(quick, f):
    """(median ns, runs), timed like `measure` in src/lib.rs."""
    warmup, budget, min_runs = (1, 0.2e9, 3) if quick else (1, 0.6e9, 3)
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


def csv_read(b):
    return list(csv.reader(io.StringIO(b.decode("utf-8"), newline="")))


def csv_write(rows):
    buf = io.StringIO()
    csv.writer(buf).writerows(rows)
    return buf.getvalue()


def libs():
    """(format, lib, decode, encode or None, note)."""
    out = [
        ("json", "c:cpython-json", json.loads, lambda t: json.dumps(t, ensure_ascii=False),
         "compact: CPython's C encoder only runs without indent"),
        ("csv", "c:cpython-csv", csv_read, csv_write, ""),
        ("xml", "c:expat", ET.fromstring, None, ""),
    ]
    try:
        import yaml
    except ImportError:
        yaml = None
    if yaml is not None and hasattr(yaml, "CSafeLoader"):
        out.append(("yaml", "c:libyaml",
                    lambda b: yaml.load(b, Loader=yaml.CSafeLoader),
                    lambda t: yaml.dump(t, Dumper=yaml.CSafeDumper, allow_unicode=True, sort_keys=False),
                    "libyaml parses and emits; PyYAML builds the tree in Python"))
    else:
        print("c:libyaml skipped: PyYAML with CSafeLoader not installed", file=sys.stderr)
    return out


def main():
    quick = "--quick" in sys.argv[1:]
    lines = [HEADER]
    cases = libs()
    for name in ["records-1k", "records-50k"]:
        for fmt, lib, decode, encode, note in cases:
            data = (INPUTS / "data" / f"{name}.{fmt}").read_bytes()
            ns, runs = measure(quick, lambda: decode(data))
            lines.append(f"data,{fmt},decode,{name},{len(data)},{len(data)},B,{lib},{ns},{runs},0,{note}")
            if encode is not None:
                tree = decode(data)
                size = len(encode(tree).encode("utf-8"))
                ns, runs = measure(quick, lambda: encode(tree))
                lines.append(f"data,{fmt},encode,{name},{size},{len(data)},B,{lib},{ns},{runs},0,{note}")
    RESULTS.mkdir(parents=True, exist_ok=True)
    path = RESULTS / "c-python.csv"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"{len(lines) - 1} rows -> {path}", file=sys.stderr)


if __name__ == "__main__":
    main()
