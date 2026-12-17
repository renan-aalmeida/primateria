<h1 align="center">🪙 Midas</h1>

<p align="center">
  <strong>A file-conversion engine in Rust for images, audio, structured data and documents. It decodes to one canonical IR and encodes from it — with its own readers and writers.</strong>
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
- [✅ What works today](#works)
- [⚖️ How it compares](#compare)
- [📦 Install and use](#install)
- [🏗️ Architecture](#architecture)
- [🛡️ Guarantees](#guarantees)
- [🧑‍💻 Development](#development)
- [🗺️ Roadmap](#roadmap)
- [📜 Licensing](#licensing)

<a id="why"></a>

## ✨ Why Midas

Midas is meant to be the conversion backbone other projects embed: a desktop app, a service, a WASM front-end, a CLI. It **implements format readers and writers itself** instead of wrapping existing codecs.

Conversion is one pipeline:

```mermaid
flowchart LR
    IN([Input bytes]) --> P{Probe<br/>highest Confidence}
    P --> D[Decoder]
    D --> IR[(Canonical IR<br/>Object::Image · Audio · Data · Document)]
    IR --> T[Transform<br/>EXIF orientation, images only]
    T --> E[Encoder]
    E --> OUT([Output bytes])
    P -.->|no match| ERR[Error::UnsupportedFormat]
    P -.->|target of another class| CM[Error::ClassMismatch]
```

One IR, N decoders and M encoders. No pairwise converters, so no **N×M matrix** of conversions to maintain.

- 🔌 A format crate owns its bitstream end to end. It depends on `midas-core` only for the IR types and the `Probe` / `Decoder` / `Encoder` traits — **never** on another format crate. A container that embeds another format (a PNG inside an ICO, a JPEG or PNG inside a BMP) hands the payload to `DecodeContext::decode_nested`, which finds the registered decoder.
- 🧩 `Object` is a `#[non_exhaustive]` enum with one variant per class — `Image`, `Audio`, `Data` and `Document` today — so a `Video` class can be added later without changing the pipeline signature.

**Why Rust?** Not for fashion:

1. 🛡️ A converter is a parser farm running on untrusted input, so memory safety *is* the product.
2. ⚡ The hot path should not pay for a garbage collector.
3. 🌐 One codebase covers native **and** WASM.

### When to use it, and when not

Use Midas when:

- you embed conversion in an app, a service or a WASM front-end and want one small API for images, audio and data;
- the input is untrusted: no `unsafe` code anywhere in its dependency tree, 3 runtime dependencies, allocation bounded by `Limits`;
- you need strict TOML 1.0, or YAML that is faster and leaner than `serde_yaml`.

Use something else when:

- speed is the point for images: `image` and Pillow decode them about 1.4× faster on average, JPEG about 2.5×;
- you write PNG or WebP in bulk: both are 20–33× slower to write than with `image`, and lossless WebP files come out 1.9–4.2× bigger;
- you need full YAML, animation, 16-bit images, HEIC, AVIF or JPEG XL.

The numbers behind this: [how it compares](#compare).

> "Universal" is the destination, not the current state. See [what works today](#works).

<a id="works"></a>

## ✅ What works today

Formats come in four classes: image, audio, data and document. A file converts to any format of its own class that has an encoder.

**Workspace facts:** twenty-nine crates, `1.0.0` (not published on crates.io), edition 2021, `rust-version = "1.88"`, `license = "MIT OR Apache-2.0"`. Runtime deps: `miniz_oxide` 0.9 and `thiserror` 2, plus `wasm-bindgen` in `midas-wasm`. `image` 0.25 is **dev-only** (differential oracle). No C libraries. Every crate carries `#![deny(unsafe_code)]`.

### How classes work

- **Same class only.** Every format has one class (`FormatId::class()`), and `midas formats` prints it. A target of another class is `Error::ClassMismatch`, raised before anything is decoded: PNG → WAV fails with `cannot convert image to audio`.
- **No silent loss.** A value the target can't hold is `Error::WouldLoseData` (`conversion would lose data: <what>`), never a quiet change: JSON `null` into TOML, `null` or nested values into CSV, float audio into FLAC, NaN or infinity into JSON, binary data (MessagePack `bin`, CBOR byte strings) into any text format, anything but a one-key map into XML, and the other cases in the tables below. Lossy audio is the one exception: decoding MP3 or Vorbis to PCM, and encoding to MP3, which you ask for by choosing it. Some types become text: datetimes are strings outside TOML, and CSV and XML read every scalar back as a string.
- **Detection.** Binary formats have a magic number and their probes answer `Certain`. Text formats have none, and a JSON file is also valid YAML, so JSON, YAML, TOML and CSV probes answer at most `Weak`, as does XML unless it starts with `<?xml`. When no probe is `Certain`, a hint decides: the CLI passes the input file's extension, so a `data.yaml` that holds JSON reads as YAML. `--from <format>` in the CLI, `from` in wasm and `Registry::convert_from` force the source and skip detection. Otherwise the first `Weak` probe in registration order wins: JSON, JSON Lines, XML, TOML, CSV, YAML, MessagePack, CBOR, then Markdown, which claims any other text. JSON Lines answers as JSON does, so JSON wins without a hint: the `.jsonl` or `.ndjson` extension, or `--from jsonl`, picks it. MessagePack and CBOR have no magic number: their probes answer `Weak` only when the whole input is exactly one well-formed value, and CBOR answers `Certain` after its self-describe tag `d9 d9 f7`.

### Images

Ten image formats decode into the IR and encode from it. Every encoder accepts every `PixelFormat` (through `ImageBuffer::to_format`), so any decoded image converts to any of the ten:

| Format | Decode | Encode |
|---|---|---|
| PNG | every colour type at bit depth 1/2/4/8/16, `tRNS`, Adam7; 16-bit reduced to 8 | 8-bit gray, gray+alpha, RGB or RGBA, non-interlaced, per-row filters |
| JPEG | baseline and extended (`SOF1`) sequential, interleaved or not; progressive (`SOF2`); restart markers | baseline, chroma 4:4:4, 4:2:2 or 4:2:0 (default 4:4:4), quality 1–100 (default 90), alpha composited onto a background (default white) |
| WebP | lossless `VP8L`, lossy `VP8`, extended `VP8X` with `ALPH`; still images | lossless `VP8L` |
| BMP | 1/4/8/16/24/32 bpp, RLE4/RLE8, bitfields; `BI_JPEG`/`BI_PNG` payloads | 32-bpp `BITMAPV4HEADER` |
| GIF | GIF87a/GIF89a, first frame | one GIF89a frame, ≤ 256 colours |
| TIFF | classic strips or tiles, chunky or planar, 8/16-bit, none/LZW/PackBits/Deflate, predictor 2, YCbCr | uncompressed baseline RGB/RGBA |
| ICO / CUR | the best entry: PNG, or DIB at 1/4/8/24/32 bpp | one 32-bpp DIB entry, up to 256×256 |
| PNM | P1–P7 (PBM, PGM, PPM, PAM), maxval up to 65535 | P5/P6, or P7 (PAM) when alpha isn't all 255 |
| QOI | the whole specification | byte-identical to ffmpeg's encoder on the test fixtures |
| TGA | types 1/2/3/9/10/11, all four origins, 15/16/24/32-bit, colour maps | uncompressed, top-left origin, TGA 2.0 footer |

**EXIF orientation.** JPEG (`APP1`), PNG (`eXIf`), WebP (`EXIF` chunk) and TIFF (the `Orientation` tag) report it in `Metadata.orientation`. `Registry::convert*` turns the image upright before encoding; `Registry::decode` and direct decoder calls keep the stored pixels.

**ICC, EXIF and DPI pass through.** Each format reads what it can hold into `Metadata` and writes it back, so a phone photo keeps its colour profile when converted:

| Format | ICC | EXIF | DPI |
|---|---|---|---|
| PNG | `iCCP` | `eXIf` | `pHYs` |
| JPEG | `APP2` `ICC_PROFILE` | `APP1` `Exif` | JFIF density |
| TIFF | tag 34675 | read for orientation only | `XResolution`/`YResolution` |
| WebP | `ICCP` | `EXIF` | — |
| BMP | — | — | pixels per metre |

The profile is passed through, never applied, and is written only where it describes the colour type: JPEG, TIFF and WebP take an RGB profile, PNG an RGB or (on grey pixels) a grey one. EXIF in TIFF is a sub-IFD whose offsets point into the file, so it isn't copied. GIF, ICO, PNM, QOI and TGA carry no metadata.

### Audio

Sample rate and channel count are kept as they are: there is no resampling or remixing. Integer samples keep their bit depth, so WAV, AIFF and FLAC convert among themselves losslessly; depths other than 8, 16, 24 and 32 bits are left-justified into the next of those. Tags and other metadata chunks are skipped, not kept.

| Format | Decode | Encode |
|---|---|---|
| WAV | PCM 8/16/24/32-bit and 32-bit float, plain or `WAVE_FORMAT_EXTENSIBLE`; 64-bit float, RF64/BW64, A-law, mu-law and ADPCM are `UnsupportedFeature` | every sample format as it is, byte-identical to `ffmpeg -bitexact`; a size its header fields can't hold, such as a file over 4 GiB, is `WouldLoseData` |
| AIFF / AIFF-C | integer PCM of 1–32 bits; AIFF-C `NONE`, `sowt` and `fl32`; whole-number sample rates only | integers as AIFF, 32-bit float as AIFF-C `fl32`; byte-identical to `ffmpeg -bitexact` for one or two channels |
| FLAC | native FLAC at 4–32 bits, every subframe type, both CRCs checked (the MD5 is not) | 8/16/24/32-bit, fixed predictors (no LPC), up to 8 channels; float samples are `WouldLoseData` |
| MP3 | MPEG-1, 2 and 2.5 Layer III, CBR and VBR, with the LAME/Xing gapless trim as ffmpeg applies it; a damaged frame becomes silence of the same length; Layer I/II, free-format bitrate and a sample rate or channel count change mid-stream are `UnsupportedFeature`; output is 16-bit PCM like ffmpeg's default | MPEG-1 Layer III at 32, 44.1 or 48 kHz, mono or stereo, constant bitrate (`--bitrate`, 32–320 kbit/s, default 192), with an `Info` frame and LAME tag so gapless decoders give back the exact sample count. No psychoacoustic model: long blocks only, no scalefactors, no M/S stereo and no bit reservoir, so the noise is white; other rates and more than 2 channels are `WouldLoseData` |
| Ogg Vorbis | Vorbis I in Ogg with floor 1, channels in WAV order, the end trim from the last granule as ffmpeg applies it; floor 0 and chained streams are `UnsupportedFeature`; output is 16-bit PCM like ffmpeg's default | none: decode only |

### Data

Every data format decodes to one `Value` tree, and maps keep their key order, so output is deterministic. Text input is UTF-8, or UTF-16 with a BOM (Excel's "Unicode text" export), read as UTF-8; a UTF-8 BOM is skipped. TOML is UTF-8 only, as its spec says; UTF-16 without a BOM and UTF-32 are `UnsupportedFeature` or `Corrupt`. Text encoders write UTF-8.

| Format | Decode | Encode |
|---|---|---|
| JSON | strict RFC 8259: no comments, trailing commas or `NaN`; an integer outside i64 is `WouldLoseData` | byte-identical to Python's `json.dumps(indent=2, ensure_ascii=False)` plus a final newline; NaN and infinity are `WouldLoseData` |
| JSON Lines (`jsonl`, `ndjson`) | one JSON value per line, read as a list; blank lines are skipped, and limits count the whole file | one value per line in JSON's one-line form (`, ` and `: `), each ending in `\n`; the top level must be a list |
| YAML | one YAML 1.2 document, a safe subset: block and flow collections, every scalar style, comments, anchors and aliases (expanded, and counted against the node limit), the core schema (`yes` and `no` are strings); tags, multiple documents and complex keys are `UnsupportedFeature` | block style, 2-space indent, strings quoted only when needed |
| TOML | all of TOML 1.0, datetimes included | key order kept; the top level must be a map, and `null` is `WouldLoseData` |
| CSV | RFC 4180 with a header row; the delimiter, `,` `;` or tab, is detected from the header; every value is a string, with no type guessing | an array of flat maps with the same keys, written with `,` and CRLF like Python's `csv.writer`; `null` and nested values are `WouldLoseData` |
| XML | well-formed XML 1.0 in UTF-8, or UTF-16 with a BOM, by the Midas XML convention below; any `DOCTYPE` is `UnsupportedFeature`, so there are no external entities (XXE) and no entity expansion | the top level must be a one-key map, the root element; `null`, nested arrays and empty arrays are `WouldLoseData` |
| MessagePack | one value, every type but extensions (`UnsupportedFeature`); map keys must be strings; a `uint 64` above i64 is `WouldLoseData` | integers and lengths in their smallest form, every float as `float 64`, datetimes as strings |
| CBOR | one RFC 8949 data item, definite or indefinite length, half, single and double floats; tag 0 is a datetime and the self-describe tag is skipped; other tags, `undefined` and simple values are `UnsupportedFeature`; map keys must be text | shortest-form integers and lengths, definite lengths, every float as a double; a full RFC 3339 datetime with an offset as tag 0, other datetimes as text |

**The Midas XML convention:**

- The document is a one-key map, `{root name: root content}`.
- An element with no attributes and no child elements is the string of its text, `""` when empty.
- Any other element is a map: `"@name"` per attribute, then one entry per child element name (an array when the name repeats), then `"#text"` for its text.
- Mixed content keeps its text but not where it sat: `<p>a <b>x</b> c</p>` is `{"p": {"b": "x", "#text": "a  c"}}`.
- Namespaces are not resolved: `svg:rect` stays `svg:rect`.

### Documents

Markdown decodes to a tree of blocks (paragraphs, headings, lists, quotes, code) and inlines (emphasis, code, links, images, line breaks). HTML is the only target for now.

| Format | Decode | Encode |
|---|---|---|
| Markdown | CommonMark 0.31.2, after the reference implementation commonmark.js: all 580 spec examples without raw HTML pass. Raw HTML is not recognized: `<div>` stays text, so it comes out escaped instead of reaching the page. UTF-8 only | — |
| HTML | — | an HTML5 page with `<meta charset="utf-8">` and the first heading as `<title>`; the body is the reference renderer's output, byte for byte. As in cmark's safe mode, `javascript:`, `vbscript:`, `file:` and non-image `data:` URLs become an empty `href` or `src` |

### ❌ Not present yet

- No animation: GIF decodes its first frame, APNG its default image, animated WebP is `UnsupportedFeature`, and nothing writes animation.
- The IR is 8 bits per channel: 16-bit PNG, TIFF and PNM input is reduced to 8 bits, and nothing encodes 16-bit.
- No colour-space conversion: ICC profiles pass through untouched. TIFF doesn't keep EXIF, and GIF, ICO, PNM, QOI and TGA keep no metadata.
- No lossy WebP encoding: the WebP encoder is lossless `VP8L` only.
- No BigTIFF, CMYK, or JPEG-compressed TIFF; no arithmetic-coded, 12-bit, lossless or hierarchical JPEG.
- No HEIC, AVIF or JPEG XL.
- No BMP output other than 32-bpp V4.
- No conversion across classes: an image never becomes audio or data.
- No Vorbis encoding, no psychoacoustic model in the MP3 encoder, and no Opus, AAC, ALAC or WMA. No resampling, channel remixing or bit-depth conversion. Audio tags are not kept.
- No YAML tags, multiple documents or complex keys; no XML DTDs or namespace resolution; no text encoding other than UTF-8 and UTF-16 with a BOM.
- No Markdown output and no HTML input; no GitHub extensions (tables, task lists, strikethrough); raw HTML in Markdown is escaped, never passed through; no PDF or DOCX.

<a id="compare"></a>

## ⚖️ How it compares

Measured against the popular Rust crate for each format, one thread each, on a 2-core Intel i3-7100. A ratio is Midas's speed ÷ the crate's: above 1 Midas is faster. The latest run was on a machine in use, so a ratio that moves by less than 2× between runs is noise. Method, C libraries through Python, output sizes, memory and every table: [docs/benchmarks.md](docs/benchmarks.md).

**Speed: faster at data, about even at audio, slower at images.**

| Class | Decode | Encode | Midas faster at | Midas slower at |
|---|---:|---:|---|---|
| Images (`image`) | 0.70× | 0.46× | BMP and TGA; writing TIFF and JPEG | JPEG decode (about 2.5×); PNG and WebP writing (20–33×; lossless WebP files 1.9–4.2× bigger) |
| Audio (`symphonia`, `hound`, `flacenc`) | 1.07× | 1.33× | WAV and AIFF | FLAC, MP3 and Vorbis decode (1.6–1.8×) |
| Data (`serde_json`, `serde_yaml`, `toml`, `csv`, `roxmltree`, `quick-xml`) | 1.51× | 0.89×¹ | YAML (1.7–5.6×), TOML; reading JSON and CSV | XML reading (1.3–1.5×); JSON and CSV writing (2–4×) |

¹ Without one outlier: the `toml` crate takes 21.5 s to write a 7.8 MB file, 346× Midas's time. With it the average is 1.61×.

**Reliability: as safe; stricter on TOML, behind on YAML.**

| | Midas | Popular crate |
|---|---:|---:|
| PngSuite | 176 / 176 | 176 / 176 |
| JSONTestSuite | 316 / 318² | 318 / 318 |
| toml-test 1.0 | 717 / 717 | 708 / 717 |
| yaml-test-suite | 279 / 402³ | 317 / 402 |
| Panics, hangs or crashes on 7060 hostile inputs | 0 | 0 |

² Duplicate keys are refused on purpose. ³ 89 cases use YAML features Midas leaves out: tags, directives, complex keys, multiple documents.

**Footprint: much smaller.**

| | Midas | The 10 crates above |
|---|---:|---:|
| Runtime dependencies | 3 | 82 |
| Crates with `unsafe` code | 0 | 43 |
| CLI binary, all 25 formats | 1.5 MB | – |
| WASM module | 0.95 MB⁴ | – |

⁴ Measured with 20 formats, before JSON Lines, MessagePack, CBOR, Markdown and HTML.

<a id="install"></a>

## 📦 Install and use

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

// convert(input, to, quality, background, from)
const png = convert(bytes, 'png');                // quality, background and from left undefined
const jpg = convert(bytes, 'jpeg', 80, '000000'); // quality 1–100, background RRGGBB
const yml = convert(bytes, 'yaml', undefined, undefined, 'json'); // from forces the source format
const name = probe(bytes);                        // 'png', 'webp', … or undefined
```

There is no file name in wasm, so no extension hint: without `from`, the content decides, and for text formats the first `Weak` probe wins (JSON, JSON Lines, XML, TOML, CSV, YAML, MessagePack, CBOR, then Markdown). Pass `from` when you know the source. `formats()` returns the names only.

Errors are thrown as `Error` with a `midas:<code>:` prefix. An unknown target or source format is `midas:unknown_format`; a quality that isn't a whole number from 1 to 100, or a background that isn't six hex digits, is `midas:invalid_option`; a target of another class is `midas:class_mismatch`, and a value the target can't hold is `midas:would_lose_data`.

### Convert something

```bash
# lossless WebP fixture → PNG
cargo run -p midas-cli -- convert tests/fixtures/lossless.webp out.png

# PNG → JPEG at quality 80, transparent pixels over black
cargo run -p midas-cli -- convert photo.png photo.jpg --quality 80 --background 000000
# smaller JPEG: chroma at a quarter of the resolution, as phones and Pillow write it
cargo run -p midas-cli -- convert photo.png photo.jpg --quality 75 --subsampling 420

# lossy WebP → QOI
cargo run -p midas-cli -- convert tests/corpus/ok/webp-lossy.webp out.qoi

# GIF (first frame) → PNG
cargo run -p midas-cli -- convert tests/fixtures/gif87a-static.gif frame.png

# 24-bit WAV → FLAC, losslessly
cargo run -p midas-cli -- convert tests/corpus/ok/wav-s24-stereo.wav out.flac

# JSON → YAML
cargo run -p midas-cli -- convert tests/corpus/ok/json-api.json api.yaml

# CSV with ; delimiters → JSON, every value a string
cargo run -p midas-cli -- convert tests/corpus/ok/csv-semicolon.csv rows.json

# Markdown → an HTML page
cargo run -p midas-cli -- convert README.md readme.html

# JSON under another extension: --from names the source
cargo run -p midas-cli -- convert data.txt data.yaml --from json

# refused, exit 1
cargo run -p midas-cli -- convert tests/fixtures/lossless.webp out.wav     # error: cannot convert image to audio
cargo run -p midas-cli -- convert tests/corpus/ok/json-api.json api.toml   # error: conversion would lose data: toml: null

# identify a format
cargo run -p midas-cli -- probe tests/fixtures/lossless.webp   # prints: webp

# size, pixel format, orientation, DPI, ICC and EXIF of an image; rate, channels and duration of audio
cargo run -p midas-cli -- info photo.jpg

# list compiled-in formats, one per line: the name, a tab, the class
cargo run -p midas-cli -- formats   # png image, …, wav audio, …, json data, …
```

### CLI shape

```text
midas convert <input> <output> [--from <format>] [--to <format>] [--quality <1-100>] [--subsampling <444|422|420>] [--background <RRGGBB>] [--bitrate <kbps>]
midas probe <input>
midas info <input>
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
    CORE["midas-core<br/>image · audio · data · document IR · traits · registry · limits · orientation"]

    subgraph formats["Format crates"]
        direction TB
        subgraph imagefmt["Image"]
            direction LR
            PNG["midas-format-png<br/>1–16-bit, Adam7 decode · 8-bit encode"]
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
        subgraph audiofmt["Audio"]
            direction LR
            WAV["midas-format-wav<br/>PCM &amp; float decode · encode"]
            AIFF["midas-format-aiff<br/>AIFF/AIFF-C decode · encode"]
            FLAC["midas-format-flac<br/>decode · integer encode"]
            MP3["midas-format-mp3<br/>decode · CBR encode"]
            VORBIS["midas-format-vorbis<br/>decode only"]
        end
        subgraph datafmt["Data"]
            direction LR
            JSON["midas-format-json<br/>decode · encode"]
            YAML["midas-format-yaml<br/>safe subset decode · block encode"]
            TOML["midas-format-toml<br/>TOML 1.0 decode · encode"]
            CSV["midas-format-csv<br/>decode · encode"]
            XML["midas-format-xml<br/>decode · encode"]
        end
        subgraph docfmt["Document"]
            direction LR
            MD["midas-format-markdown<br/>CommonMark decode"]
            HTML["midas-format-html<br/>encode only"]
        end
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
- Every crate, its scope and its internals: [docs/crates.md](docs/crates.md).

<a id="guarantees"></a>

## 🛡️ Guarantees

These hold for the current code and are **not to be traded away later**.

| | Guarantee | Meaning |
|---|---|---|
| 📦 | **Bytes in, bytes out** | The public API converts slices and returns `Vec<u8>`; filesystem access lives in the CLI. |
| 🎯 | **Deterministic** | The same input and options produce the same output bytes. |
| 🔒 | **No `unsafe`** | Every crate is `#![deny(unsafe_code)]`. |
| 🚫 | **No panics on malformed data** | Truncated, hostile or unsupported input returns `Error`, never a crash. |
| 🧱 | **Bounded allocation** | `Limits` are checked before allocation; dimensions and pixel counts are validated with checked arithmetic, audio decoders check the sample count before allocating samples, and data decoders count depth and values as they parse. Defaults: [`Limits`](docs/crates.md#midas-core--core). |
| 🌐 | **Embeddable** | No filesystem, threads or OS-specific code in the core or format crates' library code; all I/O lives in the CLI. The core and format crates build for `wasm32-unknown-unknown`, so a WASM front-end drops in without a shim. |
| 🦀 | **Pure Rust at runtime** | Codecs are implemented here; `miniz_oxide` supplies DEFLATE for PNG and TIFF. No C libraries. |

<a id="development"></a>

## 🧑‍💻 Development

Requires **Rust 1.88 or newer**.

```bash
cargo build --workspace
cargo test  --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

**1383 tests** run with `cargo test --workspace`: unit tests in every crate, differential oracles against `image`, ffmpeg 6.0 and Python, hostile-input tests for every format, and a corpus of synthetic real-world files (62 of 67 convert; the other 5 must stay `UnsupportedFeature`). Every format also has a `cargo-fuzz` target in `fuzz/`. `compare/` measures Midas against popular libraries by hand, outside the workspace and CI: [docs/benchmarks.md](docs/benchmarks.md). How the tests, fixtures and corpus are organised: [docs/crates.md](docs/crates.md#tests).

<a id="roadmap"></a>

## 🗺️ Roadmap

| Phase | Focus | Contents |
|---|---|---|
| **0** | First slice | ✅ Workspace, core IR/registry/pipeline, WebP (VP8L) → PNG, CLI, tests |
| **1** | **Breadth** | ✅ PNG decode at every bit depth, `tRNS` and Adam7; ✅ BMP, PPM (PNM), TGA, ICO; ✅ JPEG baseline + progressive decode and JPEG encode; ✅ TIFF beyond baseline; ✅ WebP VP8 lossy decode; ⏳ 16-bit and interlaced PNG encode |
| **2** | **Fidelity** | ✅ EXIF orientation; ✅ ICC, EXIF and DPI passthrough (PNG, JPEG, TIFF, WebP, BMP); streaming/tiled decode; ✅ [comparison with popular libraries](docs/benchmarks.md) |
| **3** | **Modern** | AVIF/JXL decision (skip vs FFI), animation |
| **1.0** | **Solid** ✅ shipped | Six formats — **PNG, JPEG, BMP, GIF, WebP, TIFF** — with library, CLI and WASM, fuzzed and benchmarked |
| **Unreleased** | **Depth** ✅ done | Ten formats — adds **ICO/CUR, PNM, QOI, TGA** — deeper PNG/JPEG/TIFF/WebP decoding, EXIF orientation, encode quality and background; see [CHANGELOG](CHANGELOG.md) |
| **Unreleased** | **Classes** | Audio — **WAV, AIFF, FLAC**, plus **MP3** decoding and encoding and **Ogg Vorbis** decoding — data — **JSON, YAML, TOML, CSV, XML** — and documents — **Markdown → HTML** — next to images, each converting within its class; see [what works today](#works) |

> ⚠️ Phases may move: this is a roadmap, not a promise.

<a id="licensing"></a>

## 📜 Licensing

MIT OR Apache-2.0. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE); pick either at your option.
