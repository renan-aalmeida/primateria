# Primateria codec benchmarks

Criterion throughput benchmarks for six of the Primateria image format crates (PNG,
WebP, JPEG, BMP, GIF and TIFF), measured through each crate's public
`Decoder`/`Encoder` API. The audio and data crates have no benches yet. This
crate is not published and its bench targets are never run by `cargo test`;
ordinary CI only compiles them.

These benches track Primateria against itself. To compare it with other libraries,
use [`compare/`](../compare/README.md); results are in
[docs/benchmarks.md](../docs/benchmarks.md).

## Run

```bash
cargo bench -p primateria-benches                # full run, ~8 min
cargo bench -p primateria-benches -- --quick     # ~2 min smoke run
cargo bench -p primateria-benches -- "png/decode"        # one format
cargo bench -p primateria-benches --bench encode -- "webp"  # one direction + format
```

Bench ids are `<format>/<op>/<input>`, for example `jpeg/decode/baseline-444` or
`webp/encode/512x512`. Inputs are either a committed fixture under
`tests/fixtures/` (read-only) or a synthetic image generated in code:
1024×1024 for decode and for png/bmp/tiff/gif/jpeg encode, 512×512 for WebP
encode (VP8L is the slowest path), plus 64×64 for PNG. The synthetic image is a
fixed integer-only gradient with a seeded noise term, identical on every platform
and run.

## Read the numbers

`thrpt` is pixels/s for both directions (Criterion prints it as `M elem/s`).
To convert to compressed MB/s for a given input:

```
MB/s = thrpt (px/s) × input_bytes ÷ pixels_in_image ÷ 1_000_000
```

Fixture byte sizes (`tests/fixtures/`), for copy-pasting that conversion:

| Fixture | Bytes | | Fixture | Bytes |
|---|---:|---|---|---:|
| `baseline-444.jpg` | 1396 | | `gif87a-static.gif` | 51 |
| `baseline-420.jpg` | 1143 | | `gif-animated.gif` | 294 |
| `gray.jpg` | 458 | | `gif89a-interlaced.gif` | 54 |
| `lossless.webp` | 532 | | `gif89a-transparent.gif` | 60 |
| `palette.webp` | 206 | | `tiff-rgb8-lzw.tif` | 3392 |
| `bmp-rgb24.bmp` | 6862 | | `tiff-rgb8-deflate.tif` | 263 |
| `bmp-rgba32.bmp` | 12410 | | `tiff-rgb8-none.tif` | 308 |
| `bmp-palette8.bmp` | 2614 | | `tiff-palette8-none.tif` | 1718 |

Every committed fixture is at most 64×64 px (most TIFFs are 8×6), so the fixture
benches measure fixed per-call overhead as much as throughput; the 1 MP synthetic
bench is the throughput number. That synthetic stream is produced by *our*
encoder (PNG with our filter choice, uncompressed TIFF, 4:4:4 JPEG, VP8L), so decoding our own
output is not identical to decoding a libwebp/libjpeg stream — use the libvips
recipe below as a cross-check.

## A/B a change

```bash
cargo bench -p primateria-benches -- --save-baseline before
# change code
cargo bench -p primateria-benches -- --baseline before
```

Read the `change: [-x% …]` line. Rerun once on an idle machine before believing
anything under 5 %.

## Why ordinary CI does not run these

Shared GitHub runners have 20–40 % noise, a full run takes roughly 8 minutes and
is therefore not part of ordinary CI, and Criterion baselines are machine-specific
and are not committed.
The bench targets are still **compiled** by `cargo clippy --workspace
--all-targets` and `cargo build --workspace --all-targets`, so they cannot rot.
Run them on a quiet machine. The comparison against other libraries runs on
GitHub Actions through the manual `Compare` workflow (see `compare/README.md`).

## External libvips comparison (not a dependency)

Install `libvips` and `hyperfine` outside the repo, then, with the fixture paths
substituted:

```bash
hyperfine --warmup 3 --runs 10 'vips avg tests/fixtures/baseline-444.jpg'      # decode-only path
hyperfine --warmup 3 --runs 10 'vips copy in.png /tmp/out.webp[Q=90]'          # decode+encode
```

Compare MP/s at matched image sizes (generate a 1024×1024 PNG with
`vips black out.png 1024 1024` plus a gradient). Note that libvips is
multi-threaded by default (`VIPS_CONCURRENCY=1` to match our single-threaded
numbers) and that a `vips copy` timing includes both directions.
