# midas-compare

Midas against the libraries people already use: speed, reliability and
footprint. Manual only: not part of the workspace, never run by CI. Results
are published in [docs/benchmarks.md](../docs/benchmarks.md).

## Set up (once)

```bash
compare/fetch.sh    # Kodak photos, PngSuite, JSONTestSuite, toml-test, yaml-test-suite, Python venv
compare/inputs.sh   # images, audio and data inputs made from them (ffmpeg, python)
```

Both write only to gitignored folders: `inputs/`, `suites/`, `.venv/`.
`COMPARE_INPUTS`, `COMPARE_SUITES` and `COMPARE_RESULTS` override the folders.

## Run

`compare/run.sh` runs everything below in order on an idle machine (about
40 minutes on a 2-core i3) and writes `results/report.md` with the machine,
tool and crate versions on top. Step by step:

```bash
cd compare
cargo run --release -- speed all            # results/speed-*.csv
.venv/Scripts/python py/pillow_bench.py     # results/c-pillow.csv (C references)
.venv/Scripts/python py/soundfile_bench.py  # results/c-libsndfile.csv
python py/pydata_bench.py                   # results/c-python.csv; the system Python, whose PyYAML has libyaml
cargo run --release -- reliability all      # results/suites.csv, results/hostile.csv
cargo run --release -- report               # markdown from every results/*.csv
```

Add `--quick` to check that the code runs. Never publish `--quick` numbers,
and never publish numbers measured while anything else was running.

## Rules

- Same input bytes, one thread, release build, for every library.
- Before timing, each case checks that both libraries produce the same output
  (pixels, samples or values) and records the difference in the row's note.
- A case slower than 1 s per run gets no warmup and 3 timed runs (`SLOW` in `src/lib.rs`).
- Lib names: `midas`; a popular Rust crate by its crate name; a C library
  reached through Python prefixed `c:` (`c:pillow`, `c:libsndfile`).
- The row format is `Row` in `src/lib.rs`; the Python scripts write the same
  CSV columns.
