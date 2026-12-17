"""Compares two speed runs: how much each Primateria ÷ other ratio moved.

Usage: python py/stability.py RUN1_DIR RUN2_DIR [THRESHOLD_PERCENT]

Reads every results CSV with the speed header in both folders, pairs each
Primateria row with each other lib's row of the same (format, op, input), and
prints the groups whose ratio changed by more than the threshold (default 5).
Exit code 0 always: this reports, it does not judge.
"""
import csv
import sys
from pathlib import Path

HEADER = "class,format,op,input,file_bytes,work,work_unit,lib,median_ns,runs,peak_bytes,note"


def load(folder):
    rows = {}
    for path in sorted(Path(folder).glob("*.csv")):
        lines = path.read_text(encoding="utf-8").splitlines()
        if not lines or lines[0].strip() != HEADER:
            continue
        for r in csv.DictReader(lines):
            key = (r["class"], r["format"], r["op"], r["input"], r["lib"])
            rows[key] = int(r["median_ns"])
    return rows


def ratios(rows):
    out = {}
    for (cls, fmt, op, inp, lib), ns in rows.items():
        if lib == "primateria":
            continue
        primateria = rows.get((cls, fmt, op, inp, "primateria"))
        if primateria:
            out[(cls, fmt, op, inp, lib)] = ns / primateria  # above 1: Primateria faster
    return out


def main():
    a, b = ratios(load(sys.argv[1])), ratios(load(sys.argv[2]))
    limit = float(sys.argv[3]) if len(sys.argv) > 3 else 5.0
    common = sorted(set(a) & set(b))
    moved = []
    for key in common:
        change = abs(b[key] / a[key] - 1) * 100
        if change > limit:
            moved.append((change, key))
    print(f"{len(common)} ratios in both runs; {len(moved)} moved more than {limit:g}%")
    for change, (cls, fmt, op, inp, lib) in sorted(moved, reverse=True):
        print(f"  {change:5.1f}%  {cls} {fmt} {op} {inp} vs {lib}: "
              f"{a[(cls, fmt, op, inp, lib)]:.2f}x -> {b[(cls, fmt, op, inp, lib)]:.2f}x")
    only = sorted(set(a) ^ set(b))
    if only:
        print(f"{len(only)} ratios in one run only: {only[:5]}")


if __name__ == "__main__":
    main()
