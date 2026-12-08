<h1 align="center">🪙 Midas</h1>

<p align="center">
  <strong>A file-conversion engine in Rust that decodes to one canonical IR and encodes from it — with its own readers and writers.</strong>
</p>

<p align="center">
  <code>decode → canonical IR → encode</code> &nbsp;·&nbsp; one IR &nbsp;·&nbsp; N decoders &nbsp;·&nbsp; M encoders
</p>

<p align="center">
  <sub>Version <code>1.0.0</code> · Rust <code>1.88+</code> · no C libraries · <code>#![deny(unsafe_code)]</code></sub>
</p>

---

## 📑 Contents

- [✨ Why Midas](#why)
- [🏗️ Architecture](#architecture)
- [✅ What works today](#works)
- [📁 Workspace layout](#workspace)
- [🚀 Quick start](#quick-start)
- [📦 Install](#install)
- [🛡️ Guarantees](#guarantees)
- [📜 Licensing](#licensing)
- [🗺️ Roadmap](#roadmap)

<a id="why"></a>

## ✨ Why Midas

Midas is meant to be the conversion backbone other projects embed: a desktop app, a service, a WASM front-end, a CLI. It **implements format readers and writers itself** instead of wrapping existing codecs.

Conversion is one pipeline:

```mermaid
flowchart LR
    IN([Input bytes]) --> P{Probe<br/>magic bytes}
    P --> D[Decoder]
    D --> IR[(Canonical IR<br/>Object::Image)]
    IR --> T[Transform<br/>identity in 0.x]
    T --> E[Encoder]
    E --> OUT([Output bytes])
    P -.->|no match| ERR[Error::UnsupportedFormat]
```

One IR, N decoders and M encoders. No pairwise converters, so no **N×M matrix** of conversions to maintain.

- 🔌 A format crate owns its bitstream end to end. It depends on `midas-core` only for the IR types and the `Probe` / `Decoder` / `Encoder` traits — **never** on the registry or on another format crate at runtime.
- 🧩 `Object` is an enum from day one — `Object::Image` today — so `Audio`, `Video` and document classes can be added later without changing the pipeline signature.

**Why Rust?** Not for fashion:

1. 🛡️ A converter is a parser farm running on untrusted input, so memory safety *is* the product.
2. ⚡ The hot path should not pay for a garbage collector.
3. 🌐 One codebase covers native **and** WASM.

> "Universal" is the destination, not the current state. See [what works today](#works).

<a id="architecture"></a>

## 🏗️ Architecture

```mermaid
flowchart TB
    subgraph consumers["Consumers"]
        direction LR
        APP[Desktop app]
        SVC[Service]
        WASM[WASM front-end]
        CLI["midas-cli<br/>all I/O"]
    end

    CORE["midas-core<br/>IR · traits · registry · limits"]
    PNG["midas-format-png<br/>8-bit decoder · RGBA8 encoder"]
    WEBP["midas-format-webp<br/>VP8L decode &amp; encode"]
    JPEG["midas-format-jpeg<br/>baseline decode &amp; encode"]
    BMP["midas-format-bmp<br/>BMP decode &amp; 32-bpp encode"]
    GIF["midas-format-gif<br/>first-frame decode · GIF89a encode"]
    TIFF["midas-format-tiff<br/>baseline strip decode &amp; encode"]

    APP --> CORE
    SVC --> CORE
    WASM --> CORE
    CLI --> CORE
    CLI --> PNG
    CLI --> WEBP
    CLI --> JPEG
    CLI --> BMP
    CLI --> GIF
    CLI --> TIFF
    PNG --> CORE
    WEBP --> CORE
    JPEG --> CORE
    BMP --> CORE
    GIF --> CORE
    TIFF --> CORE
```

- Format crates depend **only** on `midas-core` — never on each other.
- The registry is populated by the caller, or by `midas::registry()` in the facade crate, which registers every format compiled into the build.
- I/O lives in the CLI; every other crate is byte-oriented.

<a id="works"></a>

## ✅ What works today

The working conversions are:

| From | To | Status |
|---|---|---|
| Lossless WebP (`VP8L`) | PNG (`RGBA8`) | ✅ works |
| PNG (8-bit) | Lossless WebP (`VP8L`) | ✅ works |
| PNG (8-bit) | PNG | ✅ works (side effect) |
| Baseline JPEG | PNG (`RGBA8`) | ✅ works |
| PNG (8-bit), lossless WebP, baseline JPEG | BMP (32-bpp V4) | ✅ works |
| BMP (1/4/8/16/24/32-bpp) | PNG (`RGBA8`) | ✅ works |
| GIF (GIF87a/GIF89a, first frame) | PNG (`RGBA8`) | ✅ works |
| PNG (8-bit), lossless WebP, baseline JPEG, BMP | GIF (GIF89a, ≤256 colours) | ✅ works |
| TIFF (baseline: strips, 8-bit, LZW/PackBits/Deflate) | PNG (`RGBA8`) | ✅ works |
| PNG (8-bit), lossless WebP, baseline JPEG, BMP, TIFF | TIFF (baseline, uncompressed) | ✅ works |
| any | any with metadata preserved | ❌ not yet |

**Workspace facts:** eleven crates, `1.0.0`, edition 2021, `rust-version = "1.88"`, `license = "MIT OR Apache-2.0"`. Runtime deps: `miniz_oxide` 0.9 and `thiserror` 2. `image` 0.25 is **dev-only** (differential oracle). No C libraries. Every crate carries `#![deny(unsafe_code)]`.

### `midas-core` — `core/`

The IR:

```rust
Object::Image(Image { buffer, color, meta })
```

| Type | Contents |
|---|---|
| `ImageBuffer` | `{ width, height, format, data }` |
| `PixelFormat` | `Rgba8`, `Rgb8`, `Gray8`, `GrayAlpha8` |
| `ColorSpace` | `Srgb`, `LinearSrgb`, `Gray` |
| `Metadata` | `{ icc, exif, dpi }` |
| `FormatId` | `Png`, `Webp`, `Jpeg`, `Bmp`, `Gif`, `Tiff` |

Plus the `Probe` / `Decoder` / `Encoder` traits, `Registry`, `Limits` and `Error`.

`Registry::convert` checks the input length limit, probes the input, decodes, then encodes; any missing probe, decoder or encoder is `Error::UnsupportedFormat`.

**Limits** default to 64 MiB input, 16 384 pixels per axis and 64 Mi pixels — checked *before* allocation. `EncodeOptions` is empty and `#[non_exhaustive]`.

### `midas-format-webp` — `formats/webp/`

Decode **and** encode.

- `WebpProbe` matches `RIFF....WEBP` in the first 12 bytes.
- `WebpDecoder` walks the RIFF chunks, skips the others such as `ICCP` / `EXIF` / `XMP ` / `ALPH`, returns the `VP8L` payload and decodes it in full. Output is `PixelFormat::Rgba8`.
- `WebpEncoder` writes `VP8L` from any `PixelFormat`, expanding `Rgb8`, `Gray8` and `GrayAlpha8` to RGBA.

<details>
<summary><strong>Decoder internals</strong> — VP8L in full</summary>

- LSB-first bit reader
- Canonical Huffman: simple and normal form, meta-prefix code groups, at most 8 192 Huffman groups
- LZ77 backward references with the 120-entry distance map
- Colour cache from 1 to 11 bits
- Four inverse transforms: predictor, cross-colour, subtract-green, colour-indexing

</details>

<details>
<summary><strong>Encoder internals</strong> — deterministic VP8L writer</summary>

- Literals
- Greedy LZ77 matches from a hash chain (depth 8, 1M-position ring, distances capped at 1 048 456)
- 8-bit colour cache
- No transforms and no meta-Huffman groups

Encoding is deterministic; photographs may grow because there are no transforms.

</details>

`VP8 ` returns `UnsupportedFeature("webp: lossy VP8")`; `VP8X` returns `UnsupportedFeature("webp: extended VP8X")`.

### `midas-format-png` — `formats/png/`

Decode **and** encode.

- `PngProbe` recognises the 8-byte PNG signature.
- `PngDecoder` handles non-interlaced 8-bit PNGs of every colour type — 0 gray, 2 RGB, 3 palette, 4 gray+alpha, 6 RGBA — and always emits `Rgba8` (gray expanded, palette expanded, `tRNS` alpha applied).
- `PngEncoder` accepts `Rgba8` and writes 8-bit RGBA, non-interlaced, filter 0 rows, a single `IDAT` (zlib via `miniz_oxide`) and `IEND`, with a `const` CRC-32 table.

<details>
<summary><strong>Validation is strict</strong></summary>

- CRC per chunk
- `IHDR` first and unique
- `PLTE` / `tRNS` before `IDAT`
- Contiguous `IDAT`, `IEND` required
- Unknown critical chunks rejected, unknown ancillary chunks skipped
- Bytes after `IEND` ignored

</details>

16-bit, 1/2/4-bit and Adam7 are `UnsupportedFeature`. Any non-`Rgba8` encode input is `UnsupportedFeature("png: only Rgba8 input is supported")`.

### `midas-format-bmp` — `formats/bmp/`

Decode **and** encode.

- `BmpProbe` matches the two-byte `BM` signature.
- `BmpDecoder` reads `BITMAPCOREHEADER` (12 bytes: 1/4/8/24 bpp) and `BITMAPINFOHEADER`/V2/V3/V4/V5 (40/52/56/108/124 bytes: 1/4/8/16/24/32 bpp), with `BI_RGB` (0), `BI_BITFIELDS` (3), `BI_RLE8` (1) and `BI_RLE4` (2). Rows may be bottom-up or top-down; palettes (1/4/8 bpp), arbitrary contiguous channel masks, and an explicit alpha mask are supported. Output is always `Rgba8` with `ColorSpace::Srgb`.
- 32-bpp `BI_RGB` forces alpha to 255: legacy files put junk in the fourth byte. Only an explicit `BI_BITFIELDS` alpha mask is honoured.
- `BmpEncoder` accepts `Rgba8` only and writes a deterministic 32-bpp `BITMAPV4HEADER` `BI_BITFIELDS` file: `bfOffBits = 134`, the RGBA masks both inside the header and in the 12-byte block after it, `biCompression = 3`, `biSizeImage = width * height * 4`, and BGRA rows bottom-up. Alpha is preserved.
- `BI_JPEG`, `BI_PNG`, `BI_ALPHABITFIELDS`, CMYK (`BI_CMYK*`), the OS/2 v2 64-byte header and 2-bpp images are rejected; there is no encoder shape other than 32-bpp V4.

### `midas-format-gif` — `formats/gif/`

Decode **and** encode.

- `GifProbe` matches the six-byte `GIF87a` and `GIF89a` signatures.
- `GifDecoder` reads the logical screen, a global or local colour table, LZW image data, interlace pass ordering and Graphic Control Extension transparency, and returns `Rgba8` with `ColorSpace::Srgb` at the logical-screen size. Pixels outside the first frame's rectangle stay transparent black, matching `image`.
- **Only the first frame is decoded.** Animated GIFs yield their first frame; later frames are ignored.
- `GifEncoder` accepts any `PixelFormat`, expands `Rgb8`, `Gray8` and `GrayAlpha8` to RGBA, uses the exact palette at 256 or fewer distinct colours and a deterministic median cut above that, maps alpha below 128 to one transparent index, and writes exactly one GIF89a frame with a global colour table.
- GIF animation output is not supported.

### `midas-format-tiff` — `formats/tiff/`

Decode **and** encode.

- `TiffProbe` matches `II`/`MM` with magic 42 or 43.
- `TiffDecoder` reads the first IFD of a classic little- or big-endian strip TIFF — 8 bits per sample, 1..=4 samples, photometric WhiteIsZero/BlackIsZero/RGB/Palette, compression none/LZW/PackBits/Deflate, `ExtraSamples` 1 (un-premultiplied) or 2 — and always emits `Rgba8` with `ColorSpace::Srgb`.
- `TiffEncoder` accepts `Rgb8`/`Rgba8` and writes one uncompressed little-endian strip (`RowsPerStrip = height`, `Photometric = 2`, `BitsPerSample` after the IFD, pixel data at offset 140 for RGB and 154 for RGBA, `ExtraSamples = 2` when RGBA).
- BigTIFF, tiles, planar data, 1/2/4/16/32-bit and float samples, CMYK/YCbCr/CIELab, JPEG/CCITT compression, predictors and orientation != 1 are rejected; later pages are ignored. Anything other than `Rgb8`/`Rgba8` on encode is `UnsupportedFeature("tiff: only Rgb8 and Rgba8 input is supported")`, and BigTIFF is `UnsupportedFeature("tiff: BigTIFF")`.

### `midas-cli` — `cli/`

Binary `midas`, with `convert`, `probe`, `formats` and `help`.

| Exit code | Meaning |
|---|---|
| `0` | ok |
| `1` | any runtime error (I/O, decode, encode, or an unknown `probe` input) |
| `2` | usage |

The target format comes from `--to` or the output file extension. The argument parser is hand-written. `cli/src/registry.rs` wires the format crates behind the `png`, `webp`, `jpeg`, `bmp`, `gif` and `tiff` cargo features (all on by default).

### 🧪 Tests

**645 `#[test]` cases** across unit and integration tests:

- Unit and integration tests in every crate
- `core/tests/registry_pipeline.rs` — pipeline order, limit check before decode
- `formats/png/tests/{oracle,decode_oracle}.rs`
- `formats/webp/tests/{lossless_fixtures,synthetic,unsupported,encode_oracle}.rs` — differential oracles, hand-built VP8L bitstreams, hostile input
- `formats/jpeg/tests/{oracle}.rs`
- `formats/bmp/tests/{oracle}.rs`
- `formats/gif/tests/oracle.rs` — differential decode/encode/round-trip/hostile tests against `image`
- `formats/tiff/tests/{oracle}.rs`
- `cli/tests/cli.rs` — spawns the built binary

Committed fixtures are `tests/fixtures/lossless.webp`, `tests/fixtures/palette.webp`, `tests/fixtures/baseline-444.jpg`, `tests/fixtures/gray.jpg`, `tests/fixtures/baseline-420.jpg`, `tests/fixtures/bmp-rgba32.bmp`, `tests/fixtures/bmp-rgb24.bmp`, `tests/fixtures/bmp-palette8.bmp`, the six GIF fixtures (`tests/fixtures/gif87a-static.gif`, `tests/fixtures/gif89a-transparent.gif`, `tests/fixtures/gif89a-interlaced.gif`, `tests/fixtures/gif89a-local-table.gif`, `tests/fixtures/gif-subrect.gif` and `tests/fixtures/gif-animated.gif`) and the twelve `tests/fixtures/tiff-*.tif` files. WebP fixtures come from `formats/webp/examples/gen_fixtures.rs`; JPEG and BMP fixtures from `cargo test -p midas-format-jpeg --lib -- --ignored regenerate_fixtures` and `cargo test -p midas-format-bmp --lib -- --ignored regenerate_fixtures`; GIF fixtures from `cargo test -p midas-format-gif --lib -- --ignored regenerate_fixtures`; TIFF fixtures from `cargo test -p midas-format-tiff --lib -- --ignored regenerate_fixtures`.

Every library crate also builds for `wasm32-unknown-unknown`; `midas-wasm` targets it exclusively.

### ❌ Not present yet

No progressive JPEG or BigTIFF; no GIF animation (first frame only); no lossy WebP; no BMP output other than 32-bpp V4 and no embedded JPEG/PNG BMP payloads; no 16-bit or interlaced PNG; no `info` command; no ICC or EXIF handling.

<a id="workspace"></a>

## 📁 Workspace layout

Workspace layout. Every crate below exists in this repository.

| Crate | Directory | Status | Scope |
|---|---|---|---|
| `midas-core` | `core/` | ✅ now | IR, traits, registry, limits |
| `midas-format-png` | `formats/png/` | ✅ now | 8-bit decoder + `Rgba8` encoder; 16-bit/interlace in v1 |
| `midas-format-webp` | `formats/webp/` | ✅ now | VP8L decode and encode; VP8 lossy in v1 |
| `midas-format-jpeg` | `formats/jpeg/` | ✅ now | baseline decode and encode |
| `midas-format-bmp` | `formats/bmp/` | ✅ now | 1/4/8/16/24/32-bpp decode; 32-bpp V4 encode |
| `midas-format-gif` | `formats/gif/` | ✅ now | First-frame GIF87a/GIF89a decode; single-frame GIF89a encode |
| `midas-format-tiff` | `formats/tiff/` | ✅ now | baseline strips: LZW/PackBits/Deflate, 8-bit, palette; baseline LE encoder |
| `midas-cli` | `cli/` | ✅ now | `convert`, `probe`, `formats`, `help` |
| `midas` | `midas/` | ✅ now | facade: `registry()` + re-exports (all six formats by default) |
| `midas-wasm` | `wasm/` | ✅ now | `wasm-bindgen` `convert`, `probe`, `formats` |
| `midas-benches` | `benches/` | ✅ now | criterion decode/encode throughput |

<a id="quick-start"></a>

## 🚀 Quick start

Requires **Rust 1.88 or newer**.

```bash
cargo build --workspace
cargo test  --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

<a id="install"></a>

## 📦 Install

Add the facade crate; it re-exports `midas-core` and registers every format compiled into the build:

```bash
cargo add midas
```

```rust
let registry = midas::registry();
let png: Vec<u8> = registry.convert(&bytes, midas::FormatId::Png)?;
```

For WASM, build the bindings with `wasm-pack`:

```bash
wasm-pack build wasm --target web --release
```

```js
import init, { convert, probe, formats } from './pkg/midas_wasm.js';

await init();

const out = convert(bytes, 'png'); // 'webp' | undefined from probe
```

An unknown target format throws `midas:unknown_format`.

### Convert something

```bash
# lossless WebP fixture → PNG
cargo run -p midas-cli -- convert tests/fixtures/lossless.webp out.png

# PNG → lossless WebP
cargo run -p midas-cli -- convert photo.png photo.webp

# GIF (first frame) → PNG
cargo run -p midas-cli -- convert tests/fixtures/gif87a-static.gif frame.png

# identify a format
cargo run -p midas-cli -- probe tests/fixtures/lossless.webp   # prints: webp

# list compiled-in formats
cargo run -p midas-cli -- formats                              # prints: png, webp, jpeg, bmp, gif, tiff
```

### CLI shape

```text
midas convert <input> <output> [--to <format>]
midas probe <input>
midas formats
midas help
```

### Use as a library

Build a registry, register the formats compiled into your build, and convert bytes to bytes. This fragment lives inside a function returning `midas_core::Result<()>`:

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

<a id="licensing"></a>

## 📜 Licensing

MIT OR Apache-2.0. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE); pick either at your option.

<a id="guarantees"></a>

## 🛡️ Guarantees

These hold for the current code and are **not to be traded away later**.

| | Guarantee | Meaning |
|---|---|---|
| 📦 | **Bytes in, bytes out** | The public API converts slices and returns `Vec<u8>`; filesystem access lives in the CLI. |
| 🎯 | **Deterministic** | The same input and options produce the same output bytes. |
| 🔒 | **No `unsafe`** | Every crate is `#![deny(unsafe_code)]`. |
| 🚫 | **No panics on malformed data** | Truncated, hostile or unsupported input returns `Error`, never a crash. |
| 🧱 | **Bounded allocation** | `Limits` are checked before allocation; dimensions and pixel counts are validated with checked arithmetic. |
| 🌐 | **Embeddable** | No filesystem, threads or OS-specific code in the core or format crates' library code; all I/O lives in the CLI. The core and format crates build for `wasm32-unknown-unknown`, so a WASM front-end drops in without a shim. |
| 🦀 | **Pure Rust at runtime** | Codecs are implemented here; `miniz_oxide` supplies DEFLATE for PNG and TIFF. No C libraries. |

<a id="roadmap"></a>

## 🗺️ Roadmap

| Phase | Focus | Contents |
|---|---|---|
| **0** | First slice | ✅ Workspace, core IR/registry/pipeline, WebP (VP8L) → PNG, CLI, tests |
| **1** | **Breadth** | PNG full (all colour types, 16-bit, interlace, alpha — decode and encode); BMP, PPM, TGA, ICO; JPEG baseline + progressive decode and JPEG encode; TIFF subset; WebP VP8 lossy |
| **2** | **Fidelity** | ICC passthrough, EXIF orientation, metadata preservation, streaming/tiled decode, criterion benchmarks against libvips |
| **3** | **Modern** | AVIF/JXL decision (skip vs FFI), animation |
| **1.0** | **Solid** ✅ shipped | Six formats — **PNG, JPEG, BMP, GIF, WebP, TIFF** — with library, CLI and WASM, fuzzed and benchmarked |

> ⚠️ Phases may move: this is a roadmap, not a promise.
