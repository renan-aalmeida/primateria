#!/usr/bin/env bash
# The full measurement: speed in 5 passes, each running the Rust crates and
# the C references, then each cell's median across passes, reliability and the
# report. Run it on an idle machine after fetch.sh and inputs.sh; about 40
# minutes on a 2-core i3. Writes results/*.csv, results/machine.txt and
# results/report.md; each pass's CSVs stay in results/pass-N/.
set -euo pipefail
cd "$(dirname "$0")"
PY=.venv/Scripts/python.exe
[ -x "$PY" ] || PY=.venv/bin/python
SYSPY=${SYSPY:-python} # needs PyYAML with libyaml for the c:libyaml rows
R=${COMPARE_RESULTS:-$PWD/results}
rm -rf "$R"/pass-*
mkdir -p "$R"

cargo build --release -q
cargo build --release -q --example xls
BIN=target/release/primateria-compare
{
    echo "date: $(date -u +%Y-%m-%dT%H:%MZ)"
    echo "cpu: $( (wmic cpu get name 2>/dev/null || lscpu 2>/dev/null | grep -i '^model name') | grep -v -i '^name' | grep -m1 -E '[A-Za-z]' | sed 's/^Model name: *//; s/ *$//')"
    echo "os: $(uname -s -r)"
    echo "rustc: $(rustc --version)"
    echo "python: $("$PY" -c 'import sys, PIL, pillow_heif, soundfile; print(sys.version.split()[0], "Pillow", PIL.__version__, "libheif", pillow_heif.libheif_version(), "soundfile", soundfile.__version__, "libsndfile", soundfile.__libsndfile_version__)')"
    echo "system python: $("$SYSPY" -c 'import sys, yaml; print(sys.version.split()[0], "PyYAML", yaml.__version__, "libyaml", yaml.__with_libyaml__)')"
    echo "crates: $(grep -A1 -E '^name = "(image|resvg|icns|symphonia|hound|flacenc|serde_json|serde_yaml|toml|csv|quick-xml|roxmltree|json5|ical|calamine|pdf-extract|rtf-parser|mobi|mail-parser)"$' Cargo.lock | grep -oE '"[^"]+"' | paste -sd' ' | sed 's/" "/ /g; s/"//g')"
} > "$R/machine.txt"

for p in 1 2 3 4 5; do
    echo "pass $p of 5"
    export COMPARE_RESULTS="$R/pass-$p"
    "$BIN" speed all
    target/release/examples/xls
    "$PY" py/pillow_bench.py
    "$PY" py/soundfile_bench.py
    "$SYSPY" py/pydata_bench.py
done
export COMPARE_RESULTS="$R"
"$BIN" merge "$R"/pass-*
"$BIN" reliability all
{ echo "Measured on:"; echo; sed 's/^/    /' "$R/machine.txt"; "$BIN" report; } > "$R/report.md"
echo "run: done → $R/report.md"
