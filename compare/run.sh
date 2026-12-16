#!/usr/bin/env bash
# The full measurement, in order: speed, C references, reliability, report.
# Run it on an idle machine after fetch.sh and inputs.sh; about 40 minutes on
# a 2-core i3. Writes results/*.csv, results/machine.txt and results/report.md.
set -euo pipefail
cd "$(dirname "$0")"
PY=.venv/Scripts/python.exe
[ -x "$PY" ] || PY=.venv/bin/python
SYSPY=${SYSPY:-python} # needs PyYAML with libyaml for the c:libyaml rows
mkdir -p results

cargo build --release -q
BIN=target/release/midas-compare
{
    echo "date: $(date -u +%Y-%m-%dT%H:%MZ)"
    echo "cpu: $( (wmic cpu get name 2>/dev/null || lscpu 2>/dev/null) | grep -v -i '^name' | grep -m1 -E '[A-Za-z]' | sed 's/^Model name: *//; s/ *$//')"
    echo "os: $(uname -s -r)"
    echo "rustc: $(rustc --version)"
    echo "python: $("$PY" -c 'import sys, PIL, soundfile; print(sys.version.split()[0], "Pillow", PIL.__version__, "soundfile", soundfile.__version__, "libsndfile", soundfile.__libsndfile_version__)')"
    echo "system python: $("$SYSPY" -c 'import sys, yaml; print(sys.version.split()[0], "PyYAML", yaml.__version__, "libyaml", yaml.__with_libyaml__)')"
    echo "crates: $(grep -A1 -E '^name = "(image|symphonia|hound|flacenc|serde_json|serde_yaml|toml|csv|quick-xml|roxmltree)"$' Cargo.lock | grep -oE '"[^"]+"' | paste -sd' ' | sed 's/" "/ /g; s/"//g')"
} > results/machine.txt

"$BIN" speed all
"$PY" py/pillow_bench.py
"$PY" py/soundfile_bench.py
"$SYSPY" py/pydata_bench.py
"$BIN" reliability all
{ echo "Measured on:"; echo; sed 's/^/    /' results/machine.txt; "$BIN" report; } > results/report.md
echo "run: done → results/report.md"
