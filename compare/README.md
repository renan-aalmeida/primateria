# primateria-compare

Primateria against the libraries people already use: speed, reliability and
footprint. Manual only: not part of the workspace, and CI never runs it on a
push or a pull request. Results are published in
[docs/benchmarks.md](../docs/benchmarks.md).

## Set up (once)

```bash
compare/fetch.sh    # Kodak photos, PngSuite, JSONTestSuite, toml-test, yaml-test-suite, Python venv
compare/inputs.sh   # image, audio, data and document inputs (ffmpeg, python, the venv's Pillow)
```

Both write only to gitignored folders: `inputs/`, `suites/`, `.venv/`.
`COMPARE_INPUTS`, `COMPARE_SUITES` and `COMPARE_RESULTS` override the folders.

## Run

`compare/run.sh` runs everything below on an idle machine (about 40 minutes
on a 2-core i3) and writes `results/report.md` with the machine, tool and
crate versions on top. It measures speed in 5 passes, each running every
Rust crate and every C reference, into `results/pass-N/`, then
`merge results/pass-*` keeps each cell's median across passes. One pass,
step by step:

```bash
cd compare
cargo run --release -- speed all            # results/speed-*.csv
cargo run --release --example xls           # results/speed-xls.csv, on its own because of calamine
.venv/Scripts/python py/pillow_bench.py     # results/c-pillow.csv (C references)
.venv/Scripts/python py/soundfile_bench.py  # results/c-libsndfile.csv
python py/pydata_bench.py                   # results/c-python.csv; the system Python, whose PyYAML has libyaml
cargo run --release -- reliability all      # results/suites.csv, results/hostile.csv
cargo run --release -- report               # markdown from every results/*.csv
```

Add `--quick` to check that the code runs. Never publish `--quick` numbers,
and never publish numbers measured while anything else was running.

## On GitHub Actions

The `Compare` workflow (Actions → Compare → Run workflow) runs `fetch.sh`,
`inputs.sh` and `run.sh` on `ubuntu-24.04`, in about an hour. The report is in
the run summary, and `results/` is the `compare-results` artifact. Shared
runners are noisy too: run it twice on the same commit and compare the two
artifacts before publishing a number:

```bash
python py/stability.py run1/ run2/ 10   # groups whose ratio moved more than 10%
```

## Rules

- Same input bytes, one thread, release build, for every library.
- Before timing, each case checks that both libraries produce the same output
  (pixels, samples or values) and records the difference in the row's note.
- Within a pass a case runs for 0.6 s and at least 3 times; a case slower than
  1 s per run gets 1 timed run (`SLOW` in `src/lib.rs`). Passes, not one long
  window per library, because a burst of background load on a 2-core machine
  then moves one pass for every library instead of one library's result.
- Lib names: `primateria`; a popular Rust crate by its crate name; a C library
  reached through Python prefixed `c:` (`c:pillow`, `c:libheif`, `c:libsndfile`).
- The row format is `Row` in `src/lib.rs`; the Python scripts write the same
  CSV columns.
- A new library must not change the older ones: Cargo joins the features of
  every crate in a program. Check with `cargo tree -e features`; one that does
  gets a program of its own, as `examples/xls.rs`.

## Not measured

- Reading DOC, PPTX, ODP, Jupyter, AsciiDoc and ASS, and writing PDF, RTF and
  AsciiDoc: no popular library was found that does the same work.
- Reading and writing DOCX, ODT, EPUB, XLSX, ODS, Markdown and HTML, writing
  MP3 and M4A, and JSON Lines, MessagePack, CBOR, BSON, plist, INI, SRT, WebVTT,
  AU, PCX and PSD: not done yet.
