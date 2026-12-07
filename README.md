# Midas

A file-conversion engine in Rust that decodes to one canonical IR and encodes from it, with its own readers and writers.

## Goal

Midas is meant to be the conversion backbone other projects embed: a desktop app, a service, a WASM front-end, a CLI. It implements format readers and writers itself instead of wrapping existing codecs.

Conversion is one pipeline:

```
decode → canonical IR → (transform) → encode
```

One IR, N decoders and M encoders. No pairwise converters, so no N×M matrix of conversions to maintain. A format crate owns its bitstream end to end and depends on `midas-core` only for the IR types and the `Probe`/`Decoder`/`Encoder` traits — never on the registry or on another format crate at runtime. `Object` is an enum from day one — `Object::Image` today — so audio, video and document classes can be added later without changing the pipeline signature.

Rust is chosen for the work, not the fashion: a converter is a parser farm running on untrusted input, so memory safety is the product; the hot path should not pay for a garbage collector; and one codebase covers native and WASM.

"Universal" is the destination, not the current state. See below for what exists.

## Current state

Four crates in a Cargo workspace, version `0.1.0`, edition 2021, `rust-version = "1.88"`. Manifests declare `license = "MIT OR Apache-2.0"`. Workspace runtime dependencies are `miniz_oxide` 0.9 and `thiserror` 2; `image` 0.25 is dev-only (differential oracle). No C libraries. Every crate carries `#![deny(unsafe_code)]`.

The working conversions today are **lossless WebP (`VP8L`) → PNG (RGBA8)**, **PNG (8-bit) → lossless WebP (`VP8L`)**, and PNG → PNG as a side effect. Metadata is not preserved.

### `midas-core` (`core/`)

The IR: `Object::Image(Image { buffer, color, meta })`, `ImageBuffer { width, height, format, data }`, `PixelFormat::{Rgba8, Rgb8, Gray8, GrayAlpha8}`, `ColorSpace::{Srgb, LinearSrgb, Gray}`, `Metadata { icc, exif, dpi }`. Plus `FormatId` (`Png`, `Webp`, `Jpeg`, `Bmp`, `Gif`, `Tiff`), the `Probe` / `Decoder` / `Encoder` traits, `Registry`, `Limits` and `Error`.

`Registry::convert` checks the input length limit, probes the input, decodes, then encodes; any missing probe, decoder or encoder is `Error::UnsupportedFormat`. Limits default to 64 MiB input, 16 384 pixels per axis and 64 Mi pixels, and are checked before allocation. `EncodeOptions` is empty and `#[non_exhaustive]`.

The registry is populated by the caller. There is no `with_defaults()` and no facade crate yet.

### `midas-format-webp` (`formats/webp/`)

Decode and encode. `WebpProbe` matches `RIFF....WEBP` in the first 12 bytes. `WebpDecoder` walks the RIFF chunks, skips the others such as `ICCP`/`EXIF`/`XMP `/`ALPH`, returns the `VP8L` payload and decodes it in full: LSB-first bit reader, canonical Huffman (simple and normal form, meta-prefix code groups, at most 8 192 Huffman groups), LZ77 backward references with the 120-entry distance map, colour cache from 1 to 11 bits, and the four inverse transforms (predictor, cross-colour, subtract-green, colour-indexing). `WebpEncoder` writes `VP8L` from any `PixelFormat`, expanding `Rgb8`, `Gray8` and `GrayAlpha8` to RGBA: literals, greedy LZ77 matches from a hash chain (depth 8, 1M-position ring, distances capped at 1 048 456) and an 8-bit colour cache, with no transforms and no meta-Huffman groups. Encoding is deterministic; photographs may grow because there are no transforms. Decoder output is `PixelFormat::Rgba8`. `VP8 ` returns `UnsupportedFeature("webp: lossy VP8")`; `VP8X` returns `UnsupportedFeature("webp: extended VP8X")`.

### `midas-format-png` (`formats/png/`)

Decode and encode. `PngProbe` recognises the 8-byte PNG signature. `PngDecoder` handles non-interlaced 8-bit PNGs of every colour type — 0 gray, 2 RGB, 3 palette, 4 gray+alpha, 6 RGBA — and always emits `Rgba8` (gray expanded, palette expanded, `tRNS` alpha applied). Validation is strict: CRC per chunk, IHDR first and unique, PLTE/tRNS before IDAT, contiguous IDAT, IEND required, unknown critical chunks rejected, unknown ancillary chunks skipped, bytes after IEND ignored. 16-bit, 1/2/4-bit and Adam7 are `UnsupportedFeature`. `PngEncoder` accepts `Rgba8` and writes 8-bit RGBA, non-interlaced, filter 0 rows, a single `IDAT` (zlib via `miniz_oxide`) and `IEND`, with a `const` CRC-32 table. Any other pixel format is `UnsupportedFeature("png: only Rgba8 input is supported")`.

### `midas-cli` (`cli/`)

Binary `midas`, with `convert`, `probe`, `formats` and `help`. The target format comes from `--to` or the output file extension. Exit codes: 0 ok, 1 any runtime error (I/O, decode, encode, or an unknown `probe` input), 2 usage. The argument parser is hand-written. `cli/src/registry.rs` wires the format crates behind the `png` and `webp` cargo features (both on by default). I/O lives in the CLI; the other crates are byte-oriented.

### Tests

219 `#[test]` cases: unit tests in each of the four crates, plus integration tests — `core/tests/registry_pipeline.rs` (pipeline order, limit check before decode), `formats/png/tests/{oracle,decode_oracle}.rs`, `formats/webp/tests/{lossless_fixtures,synthetic,unsupported,encode_oracle}.rs` (differential oracles, hand-built VP8L bitstreams, hostile input) and `cli/tests/cli.rs`, which spawns the built binary. Committed fixtures are `tests/fixtures/lossless.webp` and `tests/fixtures/palette.webp`, regenerated by `formats/webp/examples/gen_fixtures.rs`.

`midas-core`, `midas-format-png` and `midas-format-webp` also build for `wasm32-unknown-unknown`.

### Not present yet

No JPEG, BMP, GIF or TIFF; no lossy WebP; no 16-bit or interlaced PNG; no `midas` facade crate; no `midas-wasm` crate; no `info` command; no fuzzing; no benchmarks; no ICC or EXIF handling.

## Roadmap of files for v1

Target workspace layout. The status column says whether the crate exists now.

```
core/                 midas-core           now    IR, traits, registry, limits
formats/png/          midas-format-png     now    8-bit decoder + Rgba8 encoder; 16-bit/interlace in v1
formats/webp/         midas-format-webp    now    VP8L decode and encode; VP8 lossy in v1
formats/jpeg/         midas-format-jpeg    v1     baseline + progressive decode, encode
formats/bmp/          midas-format-bmp     v1
formats/gif/          midas-format-gif     v1     LZW decode
formats/tiff/         midas-format-tiff    v1     subset
cli/                  midas-cli            now
midas/                midas                v1     facade: default format set
wasm/                 midas-wasm          v1     convert(bytes, to) -> bytes
```

- **Phase 1 — breadth:** PNG full (all colour types, 16-bit, interlace, alpha, decode and encode); BMP, PPM, TGA, ICO; GIF (LZW); JPEG baseline + progressive decode and JPEG encode; TIFF subset; WebP VP8 lossy.
- **Phase 2 — fidelity:** ICC passthrough, EXIF orientation, metadata preservation, streaming/tiled decode, criterion benchmarks against libvips.
- **Phase 3 — modern:** AVIF/JXL decision (skip vs FFI), animation.
- **1.0:** six formats solid — **PNG, JPEG, BMP, GIF, WebP, TIFF** — with library, CLI and WASM, fuzzed and benchmarked.

Phases may move: this is a roadmap, not a promise.

## Build and use

Requires Rust 1.88 or newer.

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

Convert the committed lossless WebP fixture and identify formats:

```bash
cargo run -p midas-cli -- convert tests/fixtures/lossless.webp out.png
cargo run -p midas-cli -- convert photo.png photo.webp
cargo run -p midas-cli -- probe tests/fixtures/lossless.webp   # prints: webp
cargo run -p midas-cli -- formats                                # prints png then webp on separate lines
```

CLI shape:

```
midas convert <input> <output> [--to <format>]
midas probe <input>
midas formats
midas help
```

As a library, build a registry, register the formats compiled into your build, and convert bytes to bytes. This is a fragment inside a function returning `midas_core::Result<()>`:

```rust
use midas_core::{FormatId, Registry};
use midas_format_png::{PngDecoder, PngEncoder, PngProbe};
use midas_format_webp::{WebpDecoder, WebpEncoder, WebpProbe};

let mut registry = Registry::new();

registry
    .register_probe(FormatId::Webp, Box::new(WebpProbe))
    .register_decoder(FormatId::Webp, Box::new(WebpDecoder))
    .register_encoder(FormatId::Webp, Box::new(WebpEncoder))
    .register_probe(FormatId::Png, Box::new(PngProbe))
    .register_decoder(FormatId::Png, Box::new(PngDecoder))
    .register_encoder(FormatId::Png, Box::new(PngEncoder));

let bytes: Vec<u8> = std::fs::read("tests/fixtures/lossless.webp")?;
let png: Vec<u8> = registry.convert(&bytes, FormatId::Png)?;
```

## Guarantees

These hold for the current code and are not to be traded away later.

- **Bytes in, bytes out.** The public API converts slices and returns `Vec<u8>`; filesystem access lives in the CLI.
- **Deterministic.** The same input and options produce the same output bytes.
- **No `unsafe`.** Every crate is `#![deny(unsafe_code)]`.
- **No panics on malformed data.** Truncated, hostile or unsupported input returns `Error`, never a crash.
- **Bounded allocation.** `Limits` are checked before allocation; dimensions and pixel counts are validated with checked arithmetic.
- **Embeddable.** No filesystem, threads or OS-specific code in the core or format crates' library code; all I/O lives in the CLI. The core and format crates build for `wasm32-unknown-unknown`, so a WASM front-end drops in without a shim.
- **Pure Rust at runtime.** Codecs are implemented here; `miniz_oxide` supplies DEFLATE for PNG and nothing else. No C libraries.
