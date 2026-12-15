<h1 align="center">🪙 Midas</h1>

<p align="center">
  <strong>A file-conversion engine in Rust that decodes to one canonical IR and encodes from it — with its own readers and writers.</strong>
</p>

<p align="center">
  <code>decode → canonical IR → encode</code> &nbsp;·&nbsp; one IR &nbsp;·&nbsp; N decoders &nbsp;·&nbsp; M encoders
</p>

<p align="center">
  <sub>Version <code>1.0.0</code> plus <a href="CHANGELOG.md">unreleased changes</a> · Rust <code>1.88+</code> · no C libraries · <code>#![deny(unsafe_code)]</code></sub>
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
    IN([Input bytes]) --> P{Probe<br/>highest Confidence}
    P --> D[Decoder]
    D --> IR[(Canonical IR<br/>Object::Image)]
    IR --> T[Transform<br/>EXIF orientation]
    T --> E[Encoder]
    E --> OUT([Output bytes])
    P -.->|no match| ERR[Error::UnsupportedFormat]
```

One IR, N decoders and M encoders. No pairwise converters, so no **N×M matrix** of conversions to maintain.

- 🔌 A format crate owns its bitstream end to end. It depends on `midas-core` only for the IR types and the `Probe` / `Decoder` / `Encoder` traits — **never** on another format crate. A container that embeds another format (a PNG inside an ICO, a JPEG or PNG inside a BMP) hands the payload to `DecodeContext::decode_nested`, which finds the registered decoder.
- 🧩 `Object` is an enum from day one — `Object::Image` today, `#[non_exhaustive]` — so `Audio`, `Video` and document classes can be added later without changing the pipeline signature.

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
        WASM["midas-wasm<br/>JS bindings"]
        CLI["midas-cli<br/>all I/O"]
    end

    FACADE["midas<br/>facade · registry()"]
    CORE["midas-core<br/>IR · traits · registry · limits · orientation"]

    subgraph formats["Format crates"]
        direction LR
        PNG["midas-format-png<br/>1–16-bit, Adam7 decode · RGBA8 encode"]
        WEBP["midas-format-webp<br/>VP8L, VP8, VP8X decode · VP8L encode"]
        JPEG["midas-format-jpeg<br/>baseline &amp; progressive decode · baseline encode"]
        BMP["midas-format-bmp<br/>BMP decode · 32-bpp encode"]
        GIF["midas-format-gif<br/>first-frame decode · GIF89a encode"]
        TIFF["midas-format-tiff<br/>strips &amp; tiles decode · baseline encode"]
        ICO["midas-format-ico<br/>ICO/CUR decode · 32-bpp ICO encode"]
        PNM["midas-format-pnm<br/>P1–P7 decode · P5/P6/P7 encode"]
        QOI["midas-format-qoi<br/>decode &amp; encode"]
        TGA["midas-format-tga<br/>decode · uncompressed encode"]
    end

    APP --> FACADE
    SVC --> FACADE
    WASM --> FACADE
    CLI --> FACADE
    FACADE --> formats
    FACADE --> CORE
    formats --> CORE
```

- Format crates depend **only** on `midas-core` — never on each other. Embedded payloads go through `DecodeContext::decode_nested`.
- The registry is populated by the caller, or by `midas::registry()` in the facade crate, which registers every format compiled into the build. The CLI and `midas-wasm` both use the facade.
- I/O lives in the CLI; every other crate is byte-oriented.

<a id="works"></a>

## ✅ What works today

Ten formats decode into the IR and encode from it. Every encoder accepts every `PixelFormat` (through `ImageBuffer::to_format`), so any decoded format converts to any of the ten:

| Format | Decode | Encode |
|---|---|---|
| PNG | every colour type at bit depth 1/2/4/8/16, `tRNS`, Adam7; 16-bit reduced to 8 | 8-bit RGBA, non-interlaced |
| JPEG | baseline and extended (`SOF1`) sequential, interleaved or not; progressive (`SOF2`); restart markers | baseline 4:4:4, quality 1–100 (default 90), alpha composited onto a background (default white) |
| WebP | lossless `VP8L`, lossy `VP8`, extended `VP8X` with `ALPH`; still images | lossless `VP8L` |
| BMP | 1/4/8/16/24/32 bpp, RLE4/RLE8, bitfields; `BI_JPEG`/`BI_PNG` payloads | 32-bpp `BITMAPV4HEADER` |
| GIF | GIF87a/GIF89a, first frame | one GIF89a frame, ≤ 256 colours |
| TIFF | classic strips or tiles, chunky or planar, 8/16-bit, none/LZW/PackBits/Deflate, predictor 2, YCbCr | uncompressed baseline RGB/RGBA |
| ICO / CUR | the best entry: PNG, or DIB at 1/4/8/24/32 bpp | one 32-bpp DIB entry, up to 256×256 |
| PNM | P1–P7 (PBM, PGM, PPM, PAM), maxval up to 65535 | P5/P6, or P7 (PAM) when alpha isn't all 255 |
| QOI | the whole specification | byte-identical to ffmpeg's encoder on the test fixtures |
| TGA | types 1/2/3/9/10/11, all four origins, 15/16/24/32-bit, colour maps | uncompressed, top-left origin, TGA 2.0 footer |

**EXIF orientation.** JPEG (`APP1`), PNG (`eXIf`), WebP (`EXIF` chunk) and TIFF (the `Orientation` tag) report it in `Metadata.orientation`. `Registry::convert*` turns the image upright before encoding; `Registry::decode` and direct decoder calls keep the stored pixels.

**Metadata is not written.** Encoders write pixels only: no EXIF, ICC or DPI.

**Workspace facts:** fifteen crates, `1.0.0` (not published on crates.io), edition 2021, `rust-version = "1.88"`, `license = "MIT OR Apache-2.0"`. Runtime deps: `miniz_oxide` 0.9 and `thiserror` 2, plus `wasm-bindgen` in `midas-wasm`. `image` 0.25 is **dev-only** (differential oracle). No C libraries. Every crate carries `#![deny(unsafe_code)]`.

### `midas-core` — `core/`

The IR:

```rust
Object::Image(Image { buffer, color, meta })
```

| Type | Contents |
|---|---|
| `ImageBuffer` | `{ width, height, format, data }`; `to_format(PixelFormat)` converts between pixel formats |
| `PixelFormat` | `Rgba8`, `Rgb8`, `Gray8`, `GrayAlpha8` |
| `ColorSpace` | `Srgb`, `LinearSrgb`, `Gray` |
| `Metadata` | `{ icc, exif, dpi, orientation }` |
| `FormatId` | `Png`, `Webp`, `Jpeg`, `Bmp`, `Gif`, `Tiff`, `Ico`, `Pnm`, `Qoi`, `Tga` |

`Object`, `PixelFormat`, `ColorSpace`, `Metadata`, `FormatId` and `Error` are `#[non_exhaustive]`: match them with a wildcard arm, and start a `Metadata` from `Metadata::default()`.

The traits:

```rust
pub trait Probe   { fn probe(&self, input: &[u8]) -> Confidence; } // No < Weak < Certain
pub trait Decoder { fn decode(&self, input: &[u8], ctx: &DecodeContext<'_>) -> Result<Object>; }
pub trait Encoder { fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>>; }
```

- A probe sees the whole input. `Registry::probe` picks the highest `Confidence`; on a tie the first registered probe wins.
- `DecodeContext` carries the limits (`ctx.limits()`) and `ctx.decode_nested(id, bytes)`, which decodes an embedded payload with the registered decoder for `id`, at most two levels deep (`LimitExceeded("nesting")`). `DecodeContext::new(&limits)` makes one without a registry, for calling a decoder directly; nested payloads are then `UnsupportedFeature("nested image")`.
- `EncodeOptions`: `with_quality(1..=100)` / `quality()`, `with_background([r, g, b])` / `background()` (white by default), and `validate()`, which returns `Error::InvalidOption`. Encoders ignore options they have no use for; only JPEG reads them today.

The registry:

- `convert(input, to)` and `convert_with(input, to, &limits, &opts)` validate the options, check the input length limit, probe, decode, turn the image upright with `apply_orientation`, then encode. `convert_with_limits(input, &limits, to)` is still there.
- `decode(input, &limits)` probes and decodes only; the pixels stay as stored.
- A missing probe, decoder or encoder is `Error::UnsupportedFormat`.

`midas_core::exif::orientation(blob)` reads the Orientation from a TIFF-structured EXIF blob; malformed EXIF reads as "no orientation" and never fails a decode. `apply_orientation(image)` applies orientations 2..=8 and resets `meta.orientation` (and the tag inside `meta.exif`) to 1, so an image is never rotated twice.

**Limits** default to 64 MiB input, 16 384 pixels per axis and 64 Mi pixels — checked *before* allocation.

### `midas-format-webp` — `formats/webp/`

Decode **and** encode.

- `WebpProbe` is `Certain` for `RIFF....WEBP`.
- `WebpDecoder` reads still images: `VP8L` (lossless), `VP8 ` (a lossy key frame, RFC 6386) and `VP8X` with an `ALPH` alpha plane (raw or VP8L-coded, any of the four filters). Output is `PixelFormat::Rgba8`. The first `EXIF` chunk of a `VP8X` file fills `meta.exif` and `meta.orientation`; `ICCP`, `XMP ` and unknown chunks are skipped.
- Lossy output matches `image` (image-webp) byte for byte on the 13 lossy fixtures and on a 3840×2160 ffmpeg/libwebp file.
- Animation (`ANIM`, `ANMF` or the `VP8X` animation flag) is `UnsupportedFeature("webp: animation")`.
- `WebpEncoder` writes lossless `VP8L` from any `PixelFormat`. There is no lossy encoder.

<details>
<summary><strong>Decoder internals</strong> — VP8L and VP8</summary>

- VP8L: LSB-first bit reader; canonical Huffman in simple and normal form, meta-prefix code groups, at most 8 192 Huffman groups; LZ77 backward references with the 120-entry distance map; colour cache from 1 to 11 bits; the four inverse transforms (predictor, cross-colour, subtract-green, colour-indexing)
- VP8: boolean decoder, frame header and token partitions, intra prediction, inverse WHT and DCT, normal and simple loop filters, fancy upsampling from YUV 4:2:0

</details>

<details>
<summary><strong>Encoder internals</strong> — deterministic VP8L writer</summary>

- Literals
- Greedy LZ77 matches from a hash chain (depth 8, 1M-position ring, distances capped at 1 048 456)
- 8-bit colour cache
- No transforms and no meta-Huffman groups

Encoding is deterministic; photographs may grow because there are no transforms.

</details>

### `midas-format-png` — `formats/png/`

Decode **and** encode.

- `PngProbe` is `Certain` for the 8-byte PNG signature.
- `PngDecoder` handles every colour type — 0 gray, 2 RGB, 3 palette, 4 gray+alpha, 6 RGBA — at every bit depth the spec allows (1/2/4/8/16), plain or Adam7 interlaced, and always emits `Rgba8`: gray and palette expanded, `tRNS` applied (16-bit keys compared before scaling), 16-bit samples rounded to 8 bits as `(v + 128) / 257`. The first `eXIf` chunk fills `meta.exif` and `meta.orientation`. An APNG decodes as its default image.
- `PngEncoder` accepts every pixel format and writes 8-bit RGBA, non-interlaced, filter 0 rows, a single `IDAT` (zlib via `miniz_oxide`) and `IEND`, with a `const` CRC-32 table.

<details>
<summary><strong>Validation is strict</strong></summary>

- CRC per chunk
- `IHDR` first and unique
- `PLTE` / `tRNS` before `IDAT`
- Contiguous `IDAT`, `IEND` required
- Unknown critical chunks rejected, unknown ancillary chunks skipped
- Bytes after `IEND` ignored

</details>

### `midas-format-jpeg` — `formats/jpeg/`

Decode **and** encode.

- `JpegProbe` is `Certain` for `FF D8 FF`.
- `JpegDecoder` decodes 8-bit Huffman-coded JPEG: baseline (`SOF0`) and extended (`SOF1`) sequential, interleaved or one component per scan, and progressive (`SOF2`) with spectral selection and successive approximation. Tables and the restart interval may change between scans, and restart markers are honoured. More than 500 progressive scans is `LimitExceeded("scans")`. Output is `Rgba8`; chroma upsampling is nearest-neighbour. The first `APP1` `Exif` segment fills `meta.exif` and `meta.orientation`.
- Arithmetic coding, 12-bit samples, lossless, hierarchical and CMYK/YCCK JPEG are `UnsupportedFeature`.
- `JpegEncoder` accepts every pixel format, composites alpha onto `EncodeOptions::background()` (white by default) and writes a 4:4:4 baseline JPEG with the Annex K tables scaled to `quality()` (default 90).

### `midas-format-bmp` — `formats/bmp/`

Decode **and** encode.

- `BmpProbe` is `Certain` for `BM` followed by a DIB header size the decoder accepts, `Weak` for `BM` alone.
- `BmpDecoder` reads `BITMAPCOREHEADER` (12 bytes: 1/4/8/24 bpp) and `BITMAPINFOHEADER`/V2/V3/V4/V5 (40/52/56/108/124 bytes: 1/4/8/16/24/32 bpp), with `BI_RGB` (0), `BI_BITFIELDS` (3), `BI_RLE8` (1) and `BI_RLE4` (2). Rows may be bottom-up or top-down; palettes (1/4/8 bpp), arbitrary contiguous channel masks, and an explicit alpha mask are supported. Output is `Rgba8` with `ColorSpace::Srgb`.
- `BI_JPEG` and `BI_PNG` payloads are decoded by the registered JPEG or PNG decoder through `DecodeContext::decode_nested`; their size must match the BMP header's.
- 32-bpp `BI_RGB` forces alpha to 255: legacy files put junk in the fourth byte. Only an explicit `BI_BITFIELDS` alpha mask is honoured.
- `BmpEncoder` accepts every pixel format and writes a deterministic 32-bpp `BITMAPV4HEADER` `BI_BITFIELDS` file: `bfOffBits = 134`, the RGBA masks both inside the header and in the 12-byte block after it, `biCompression = 3`, `biSizeImage = width * height * 4`, and BGRA rows bottom-up. Alpha is preserved.
- `BI_ALPHABITFIELDS`, CMYK (`BI_CMYK*`), the OS/2 v2 64-byte header and 2-bpp images are rejected; there is no encoder shape other than 32-bpp V4.

### `midas-format-gif` — `formats/gif/`

Decode **and** encode.

- `GifProbe` matches the six-byte `GIF87a` and `GIF89a` signatures.
- `GifDecoder` reads the logical screen, a global or local colour table, LZW image data, interlace pass ordering and Graphic Control Extension transparency, and returns `Rgba8` with `ColorSpace::Srgb` at the logical-screen size. Pixels outside the first frame's rectangle stay transparent black, matching `image`.
- **Only the first frame is decoded.** Animated GIFs yield their first frame; later frames are ignored.
- `GifEncoder` accepts any `PixelFormat`, expands `Rgb8`, `Gray8` and `GrayAlpha8` to RGBA, uses the exact palette at 256 or fewer distinct colours and a deterministic median cut above that, maps alpha below 128 to one transparent index, and writes exactly one GIF89a frame with a global colour table.
- GIF animation output is not supported.

### `midas-format-tiff` — `formats/tiff/`

Decode **and** encode.

- `TiffProbe` is `Certain` for `II`/`MM` with magic 42 or 43.
- `TiffDecoder` reads the first IFD of a classic little- or big-endian TIFF, in strips or tiles (partial edge tiles included), chunky or planar (`PlanarConfiguration` 2): 8 or 16 bits per sample (16-bit rounded to 8 as `(v + 128) / 257`), 1..=4 samples, photometric WhiteIsZero/BlackIsZero/RGB/Palette and 8-bit YCbCr (`YCbCrSubSampling` 1, 2 or 4), compression none/LZW/PackBits/Deflate, the horizontal predictor (`Predictor` 2), `ExtraSamples` 1 (un-premultiplied) or 2. It always emits `Rgba8` with `ColorSpace::Srgb`. The `Orientation` tag fills `meta.orientation`; the pixels stay as stored.
- `TiffEncoder` accepts every pixel format (gray is written as RGB) and writes one uncompressed little-endian strip (`RowsPerStrip = height`, `Photometric = 2`, `BitsPerSample` after the IFD, pixel data at offset 140 for RGB and 154 for RGBA, `ExtraSamples = 2` when RGBA).
- BigTIFF is probed but `UnsupportedFeature("tiff: BigTIFF")`. 1/2/4/32-bit, signed and float samples, 16-bit palette and YCbCr, CMYK/CIELab, JPEG/CCITT compression, the floating-point predictor, subsampled YCbCr that is planar or predicted, and fill orders other than 1 are rejected; later pages are ignored.

### `midas-format-ico` — `formats/ico/`

Decode **and** encode.

- `IcoProbe` is `Certain` for an `ICONDIR` (type 1 icon or 2 cursor) whose entries lie inside the input, `Weak` when only the 6-byte header matches.
- `IcoDecoder` picks one entry: the largest area, then the highest bit depth, then the first. A PNG entry goes to the registered PNG decoder through `DecodeContext::decode_nested`. Any other entry is a `BI_RGB` DIB at 1, 4, 8, 24 or 32 bpp: below 32 bpp alpha comes from the AND mask, at 32 bpp from the alpha channel (the AND mask when that is all 0). A 32-bpp entry whose alpha channel carries alpha may leave the AND mask out. A cursor decodes like an icon; its hotspot is ignored. Output is `Rgba8`.
- `IcoEncoder` accepts every pixel format up to 256×256 and writes a deterministic single-image ICO with one 32-bpp BGRA DIB and an AND mask set where alpha is 0. Larger images are `UnsupportedFeature("ico: larger than 256x256")`.
- The format name is `ico`. `.cur` files decode, but `cur` is not a target name.

### `midas-format-pnm` — `formats/pnm/`

Decode **and** encode.

- `PnmProbe` is `Certain` when the whole header parses, `Weak` for `P1`–`P7` plus whitespace.
- `PnmDecoder` reads the first image of a P1–P7 file — PBM, PGM and PPM in plain or raw form, and PAM — with `#` comments and maxval up to 65535. Every sample is scaled to 8 bits with rounding, `(v * 255 + maxval / 2) / maxval`. Output follows the input: `Gray8`, `GrayAlpha8`, `Rgb8` or `Rgba8`. PAM takes the `BLACKANDWHITE`, `GRAYSCALE` and `RGB` tuple types and their `_ALPHA` forms.
- `PnmEncoder` accepts every pixel format and writes maxval 255: P5 (gray) or P6 (colour) when every alpha value is 255, otherwise P7 with `GRAYSCALE_ALPHA` or `RGB_ALPHA`.
- `pnm`, `pbm`, `pgm`, `ppm` and `pam` all name this format; the encoder picks P5, P6 or P7 from the pixels, not from the name.

### `midas-format-qoi` — `formats/qoi/`

Decode **and** encode, per the QOI specification.

- `QoiProbe` is `Certain` for `qoif` with a valid 14-byte header, `Weak` for `qoif` with any other header.
- `QoiDecoder` gives `Rgba8` for 4-channel files and `Rgb8` for 3-channel ones, with `ColorSpace::Srgb` (colorspace 0) or `LinearSrgb` (1). The end marker is optional, as in the reference decoder.
- `QoiEncoder` follows the reference encoder's op priority; its output is byte-identical to ffmpeg's on the test fixtures. Formats with alpha are written as 4 channels, the rest as 3.

### `midas-format-tga` — `formats/tga/`

Decode **and** encode.

- TGA has no magic number. `TgaProbe` answers `Weak` for a header the decoder accepts and `Certain` only when the TGA 2.0 footer (`TRUEVISION-XFILE.\0`) ends the input. `midas::registry()` registers TGA last, so a format with a real signature wins a tie.
- `TgaDecoder` reads image types 1/9 (colour-mapped: 8-bit indices into 15, 16, 24 or 32-bit entries), 2/10 (truecolour 15, 16, 24 or 32-bit) and 3/11 (gray 8 or 16-bit), raw or RLE, in all four origins. Alpha follows the descriptor's alpha bits; a TGA 2.0 extension area whose attributes type says "no alpha" or "undefined" drops it. Output is `Rgb8`, `Rgba8`, `Gray8` or `GrayAlpha8`.
- `TgaEncoder` writes a deterministic uncompressed top-left file with a TGA 2.0 footer: `Gray8` as 8-bit gray, everything else as 24-bit BGR when opaque or 32-bit BGRA.
- 16-bit colour-map indices are `UnsupportedFeature`.

### `midas-cli` — `cli/`

Binary `midas`, with `convert`, `probe`, `formats` and `help`, on top of `midas::registry()`.

| Exit code | Meaning |
|---|---|
| `0` | ok |
| `1` | any runtime error (I/O, decode, encode, an output extension that names no format, or an unknown `probe` input) |
| `2` | usage, including an unknown `--to`, a `--quality` outside 1–100 and a `--background` that isn't six hex digits |

The target format comes from `--to` or the output file extension; `jpg`, `tif`, `pbm`, `pgm`, `ppm` and `pam` are accepted aliases. `--quality` and `--background` fill `EncodeOptions`; only JPEG uses them today. The argument parser is hand-written. The `png`, `webp`, `jpeg`, `bmp`, `gif`, `tiff`, `ico`, `pnm`, `qoi` and `tga` cargo features (all on by default) forward to the facade's.

### 🧪 Tests

**1048 tests** pass with `cargo test --workspace`; 12 more are `#[ignore]`d fixture regenerators.

- Unit tests in every crate
- `core/tests/registry_pipeline.rs` — pipeline order, limit check before decode, mock formats only
- `formats/<name>/tests/` — differential oracles against `image` (QOI against ffmpeg's output), hand-built bitstreams and hostile input for every format
- `midas/tests/` — the facade: `registry.rs`, `pixel_formats.rs` (every encoder takes every pixel format), `orientation.rs` (EXIF orientation end to end against `image`), `bmp_embedded.rs` (JPEG and PNG inside BMP) and `corpus.rs`
- `cli/tests/cli.rs` — spawns the built binary
- `wasm/tests/convert.rs` and `benches/tests/harness.rs`

**Corpus.** `tests/corpus/ok/` holds 43 synthetic real-world files across all ten formats, made from ffmpeg's `testsrc2` by `tests/corpus/generate.sh` (needs ffmpeg with libwebp). All 43 convert. It runs with every format compiled in:

```bash
cargo test -p midas --test corpus -- --nocapture   # corpus: 43/43 files convert (100%)
```

**Fixtures.** `tests/fixtures/` holds 174 files, named by format (`png-*`, `jpeg-*`, `webp-*`, `bmp-*`, `gif*`, `tiff-*`, `ico-*`, `pnm-*`, `qoi-*`, `tga-*`, plus `lossless.webp`, `palette.webp`, `baseline-444.jpg`, `baseline-420.jpg`, `gray.jpg` and `photo-like.png`/`photo-like-q90.jpg`). Each format crate's `src/fixture_gen.rs` regenerates its own with `cargo test -p midas-format-<name> --lib -- --ignored regenerate`; the ffmpeg-based ones need ffmpeg 6.0 on `PATH`. WebP fixtures come from `cargo run -p midas-format-webp --example gen_fixtures`. `.gitattributes` keeps fixture and corpus bytes exactly as committed and `.sh` files on LF line endings, also on Windows checkouts.

Every library crate also builds for `wasm32-unknown-unknown`; `midas-wasm` targets it exclusively.

### ❌ Not present yet

- No animation: GIF decodes its first frame, APNG its default image, animated WebP is `UnsupportedFeature`, and nothing writes animation.
- The IR is 8 bits per channel: 16-bit PNG, TIFF and PNM input is reduced to 8 bits, and nothing encodes 16-bit.
- No ICC handling or colour-space conversion, and encoders write no metadata (EXIF, ICC, DPI).
- No lossy WebP encoding: the WebP encoder is lossless `VP8L` only.
- No BigTIFF, CMYK, or JPEG-compressed TIFF; no arithmetic-coded, 12-bit, lossless or hierarchical JPEG.
- No HEIC, AVIF or JPEG XL.
- No BMP output other than 32-bpp V4; no `info` command.

<a id="workspace"></a>

## 📁 Workspace layout

Workspace layout. Every crate below exists in this repository.

| Crate | Directory | Status | Scope |
|---|---|---|---|
| `midas-core` | `core/` | ✅ now | IR, traits, registry, limits, `DecodeContext`, `EncodeOptions`, EXIF orientation |
| `midas-format-png` | `formats/png/` | ✅ now | 1/2/4/8/16-bit and Adam7 decode; 8-bit RGBA encode |
| `midas-format-webp` | `formats/webp/` | ✅ now | VP8L, VP8 lossy and VP8X + `ALPH` decode; VP8L encode |
| `midas-format-jpeg` | `formats/jpeg/` | ✅ now | baseline, extended and progressive decode; baseline encode with quality and background |
| `midas-format-bmp` | `formats/bmp/` | ✅ now | 1/4/8/16/24/32-bpp and embedded JPEG/PNG decode; 32-bpp V4 encode |
| `midas-format-gif` | `formats/gif/` | ✅ now | First-frame GIF87a/GIF89a decode; single-frame GIF89a encode |
| `midas-format-tiff` | `formats/tiff/` | ✅ now | strips and tiles, planar, 8/16-bit, LZW/PackBits/Deflate, predictor, YCbCr; baseline LE encoder |
| `midas-format-ico` | `formats/ico/` | ✅ now | ICO/CUR decode (PNG and DIB entries); single 32-bpp ICO encode |
| `midas-format-pnm` | `formats/pnm/` | ✅ now | P1–P7 decode; P5/P6/P7 encode |
| `midas-format-qoi` | `formats/qoi/` | ✅ now | QOI decode and encode |
| `midas-format-tga` | `formats/tga/` | ✅ now | types 1/2/3/9/10/11 decode; uncompressed TGA 2.0 encode |
| `midas-cli` | `cli/` | ✅ now | `convert` (`--to`, `--quality`, `--background`), `probe`, `formats`, `help` |
| `midas` | `midas/` | ✅ now | facade: `registry()` + re-exports (all ten formats by default) |
| `midas-wasm` | `wasm/` | ✅ now | `wasm-bindgen` `convert` (optional quality and background), `probe`, `formats` |
| `midas-benches` | `benches/` | ✅ now | criterion decode/encode throughput for PNG, WebP, JPEG, BMP, GIF and TIFF |

Each format also has a `cargo-fuzz` target in `fuzz/`.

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

Midas is not published on crates.io. Add the facade crate from git; it re-exports `midas-core` and registers every format compiled into the build:

```bash
cargo add midas --git https://github.com/renan-aalmeida/Midas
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

const png = convert(bytes, 'png');                // quality and background left undefined
const jpg = convert(bytes, 'jpeg', 80, '000000'); // quality 1–100, background RRGGBB
const name = probe(bytes);                        // 'png', 'webp', … or undefined
```

Errors are thrown as `Error` with a `midas:<code>:` prefix. An unknown target format is `midas:unknown_format`; a quality that isn't a whole number from 1 to 100, or a background that isn't six hex digits, is `midas:invalid_option`.

### Convert something

```bash
# lossless WebP fixture → PNG
cargo run -p midas-cli -- convert tests/fixtures/lossless.webp out.png

# PNG → JPEG at quality 80, transparent pixels over black
cargo run -p midas-cli -- convert photo.png photo.jpg --quality 80 --background 000000

# lossy WebP → QOI
cargo run -p midas-cli -- convert tests/corpus/ok/webp-lossy.webp out.qoi

# GIF (first frame) → PNG
cargo run -p midas-cli -- convert tests/fixtures/gif87a-static.gif frame.png

# identify a format
cargo run -p midas-cli -- probe tests/fixtures/lossless.webp   # prints: webp

# list compiled-in formats, one per line
cargo run -p midas-cli -- formats   # png webp jpeg bmp gif tiff ico pnm qoi tga
```

### CLI shape

```text
midas convert <input> <output> [--to <format>] [--quality <1-100>] [--background <RRGGBB>]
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

Encode options, decoding without converting, and calling a decoder directly. This fragment lives inside a function returning `midas::Result<()>`; the last line also needs `midas-format-png`:

```rust
use midas::{DecodeContext, Decoder, EncodeOptions, FormatId, Limits};

let registry = midas::registry();
let bytes: Vec<u8> = std::fs::read("tests/fixtures/photo-like.png")?;

// JPEG at quality 80, transparent pixels composited onto black.
let opts = EncodeOptions::default().with_quality(80).with_background([0, 0, 0]);
let jpeg: Vec<u8> = registry.convert_with(&bytes, FormatId::Jpeg, &Limits::default(), &opts)?;

// Decode only: the pixels as stored, the EXIF orientation in `meta.orientation`.
let stored = registry.decode(&bytes, &Limits::default())?;

// One decoder on its own: no registry, so nested payloads are UnsupportedFeature.
let direct = midas_format_png::PngDecoder.decode(&bytes, &DecodeContext::new(&Limits::default()))?;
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
| **1** | **Breadth** | ✅ PNG decode at every bit depth, `tRNS` and Adam7; ✅ BMP, PPM (PNM), TGA, ICO; ✅ JPEG baseline + progressive decode and JPEG encode; ✅ TIFF beyond baseline; ✅ WebP VP8 lossy decode; ⏳ 16-bit and interlaced PNG encode |
| **2** | **Fidelity** | ✅ EXIF orientation; ICC passthrough, metadata preservation, streaming/tiled decode, criterion benchmarks against libvips |
| **3** | **Modern** | AVIF/JXL decision (skip vs FFI), animation |
| **1.0** | **Solid** ✅ shipped | Six formats — **PNG, JPEG, BMP, GIF, WebP, TIFF** — with library, CLI and WASM, fuzzed and benchmarked |
| **Unreleased** | **Depth** ✅ done | Ten formats — adds **ICO/CUR, PNM, QOI, TGA** — deeper PNG/JPEG/TIFF/WebP decoding, EXIF orientation, encode quality and background; see [CHANGELOG](CHANGELOG.md) |

> ⚠️ Phases may move: this is a roadmap, not a promise.
