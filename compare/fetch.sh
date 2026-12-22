#!/usr/bin/env bash
# Downloads what primateria-compare needs from outside the repo. Data only: nothing
# downloaded here is executed. Everything lands in gitignored folders.
#   inputs/kodak/   3 Kodak photos (r0k.us), ~2 MB
#   suites/         PngSuite (schaik.com), JSONTestSuite, toml-test, yaml-test-suite (GitHub)
#   .venv/          Pillow, pillow-heif, soundfile and numpy for the C references (PyPI)
set -euo pipefail
cd "$(dirname "$0")"
IN=${COMPARE_INPUTS:-inputs}
SU=${COMPARE_SUITES:-suites}
mkdir -p "$IN/kodak" "$SU"

for n in 01 05 23; do
    f="$IN/kodak/kodim$n.png"
    [ -s "$f" ] || curl -fsSL -o "$f" "https://r0k.us/graphics/kodak/kodak/kodim$n.png"
done

if [ ! -d "$SU/pngsuite" ]; then
    mkdir -p "$SU/pngsuite"
    curl -fsSL http://www.schaik.com/pngsuite/PngSuite-2017jul19.tgz | tar -xz -C "$SU/pngsuite"
fi

# shallow clone of one branch, only the listed paths (all paths if none),
# bytes as committed (no CRLF conversion on Windows)
clone() {
    local dir=$1 url=$2 branch=$3
    shift 3
    [ -d "$SU/$dir" ] && return
    if [ $# -eq 0 ]; then
        git clone -q -c core.autocrlf=false --depth 1 -b "$branch" "$url" "$SU/$dir"
    else
        git clone -q -c core.autocrlf=false --depth 1 --filter=blob:none --sparse -b "$branch" "$url" "$SU/$dir"
        git -C "$SU/$dir" sparse-checkout set "$@"
    fi
}
clone JSONTestSuite https://github.com/nst/JSONTestSuite master test_parsing
clone toml-test https://github.com/toml-lang/toml-test main tests
clone yaml-test-suite https://github.com/yaml/yaml-test-suite data

if [ ! -d .venv ]; then
    python -m venv .venv
    PY=.venv/bin/python
    [ -x "$PY" ] || PY=.venv/Scripts/python.exe
    "$PY" -m pip install -q pillow pillow-heif soundfile numpy
fi
echo "fetch: done"
