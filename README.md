<div align="center">

<h1><a href="https://renan-aalmeida.github.io/primateria/"><img alt="Primateria: turn a file into something else" src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/banner.jpg" width="100%"></a></h1>

**A pure-Rust file-conversion engine for images, audio, data, documents and fonts.**

Every format decodes into one canonical IR and encodes from it, with readers and writers written here:<br/>no wrapped codecs, no C libraries, no `unsafe`.

[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-a34a57?style=flat-square&labelColor=1f2b40&logo=rust&logoColor=eceeea)](#development)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-86680f?style=flat-square&labelColor=1f2b40)](#license)
[![unsafe: none](https://img.shields.io/badge/unsafe-none-35705a?style=flat-square&labelColor=1f2b40)](#guarantees)
[![Formats: 63](https://img.shields.io/badge/formats-63-38639a?style=flat-square&labelColor=1f2b40)](#formats)
[![wasm32: ready](https://img.shields.io/badge/wasm32-ready-2f4468?style=flat-square&labelColor=1f2b40&logo=webassembly&logoColor=eceeea)](#webassembly)

**[Try it in your browser](https://renan-aalmeida.github.io/primateria/)**

[Quick start](#quick-start) · [Formats](#formats) · [Benchmarks](#how-it-compares) · [Architecture](#architecture) · [Changelog](https://github.com/renan-aalmeida/primateria/blob/master/CHANGELOG.md)

</div>

## Why Primateria

Primateria is the conversion backbone you embed in a desktop app, a service, a CLI or a web page. A converter is a parser farm running on untrusted input, so Primateria writes every reader and writer itself, in safe Rust.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/pipeline-dark.jpg">
  <img alt="How a file is converted. Input bytes go to the probe, where the surest match wins, then to a decoder, into one canonical IR for images, audio, data and documents, through a transform for the EXIF orientation, to an encoder and out as bytes. No match is Error::UnsupportedFormat, and a target of another class is Error::ClassMismatch." src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/pipeline-light.jpg" width="100%">
</picture>

- **One IR, no N×M matrix.** N decoders and M encoders meet in one IR instead of a converter for every pair.
- **Safe on hostile input.** No `unsafe` in the dependency tree, no panics on malformed data, allocation bounded by `Limits`. 0 crashes on 7508 hostile inputs.
- **No silent data loss.** A value the target can't hold is `Error::WouldLoseData`, never a quiet change. Presentation it has no place for (document styling, WebVTT cue settings in SRT) is left out, as [docs/formats.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/formats.md) lists.
- **Small.** 3 runtime dependencies, where the popular crates for 31 of the formats pull in 190. The CLI with the 63 formats that are on by default is 5.3 MB.
- **Deterministic.** The same input and options give the same bytes.

## Formats

A file converts to any format of its own class that has an encoder, and an image to PDF too. A spreadsheet or other list of rows becomes a table in any document, and the tables of a document become a spreadsheet or other data. PNG → WAV is `Error::ClassMismatch`.

| Class | Decode and encode | Decode only |
|---|---|---|
| <img alt="" src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/image.svg" width="20" height="20"> **Image** | PNG · JPEG · WebP · BMP · GIF · TIFF · ICO/CUR · ICNS · PNM · QOI · TGA · PCX · PSD | SVG (drawn as pixels, no text yet) · HEIC and AVIF ([off by default](#heic)) |
| <img alt="" src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/audio.svg" width="20" height="20"> **Audio** | WAV · AIFF · AU · FLAC · MP3 · M4A (Apple Lossless) | Ogg Vorbis · Ogg Opus · AAC (`.aac`, and in M4A and MP4) · the sound of WebM and MKV |
| <img alt="" src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/data.svg" width="20" height="20"> **Data** | JSON · JSON Lines · JSON5 · YAML · TOML · INI · CSV · TSV · XML · MessagePack · CBOR · BSON · plist · XLSX · ODS · SRT · WebVTT · ASS/SSA · vCard · iCalendar | XLS |
| <img alt="" src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/document.svg" width="20" height="20"> **Document** | Markdown · AsciiDoc · HTML · Plain text · DOCX · ODT · RTF · EPUB · PDF (its text and tables) | DOC · PPTX · ODP · MOBI · Jupyter notebooks · EML |
| <img alt="" src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/font.svg" width="20" height="20"> **Font** | TTF/OTF · WOFF · WOFF2 | |

<a id="heic"></a>
**HEIC and AVIF are off by default.** HEVC, the codec of HEIC, is patented, and some companies claim patents on AV1, the codec of AVIF. The licences of this project give no rights to any of them (what that means for [HEIC](https://github.com/renan-aalmeida/primateria/blob/master/formats/heic/README.md) and for [AVIF](https://github.com/renan-aalmeida/primateria/blob/master/formats/avif/README.md)). To turn them on: `cargo install primateria-cli --features heic,avif`, or `cargo add primateria --features heic,avif`.

Bit depths, compression modes, edge cases, the XML mapping and how formats are detected: **[docs/formats.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/formats.md)**.

**Not there yet:** 16-bit output, AVIF encoding, JPEG XL, Vorbis and Opus encoding, resampling, YAML tags and most conversions across classes. [Full list](https://github.com/renan-aalmeida/primateria/blob/master/docs/formats.md#not-present-yet).

## Quick start

Add the facade crate; it registers every format compiled into the build:

```bash
cargo add primateria
```

### Library

Inside a function returning `primateria::Result<()>`:

```rust
use primateria::{EncodeOptions, FormatId, Limits};

let registry = primateria::registry();
let bytes = std::fs::read("photo.webp")?;

// The source format is detected; the target is named.
let png = registry.convert(&bytes, FormatId::Png)?;

// JPEG at quality 80, transparent pixels composited onto black.
let opts = EncodeOptions::default().with_quality(80).with_background([0, 0, 0]);
let jpeg = registry.convert_with(&bytes, FormatId::Jpeg, &Limits::default(), &opts)?;
```

<details>
<summary>Decode without converting, pick your own formats, call one decoder</summary>

Decode only: the pixels as stored, the EXIF orientation in `meta.orientation`.

```rust
let stored = registry.decode(&bytes, &Limits::default())?;
```

A registry with only the formats you register. This needs `primateria-core`, `primateria-format-png` and `primateria-format-webp`:

```rust
use primateria_core::{FormatId, Registry};
use primateria_format_png::{PngDecoder, PngEncoder, PngProbe};
use primateria_format_webp::{WebpDecoder, WebpEncoder, WebpProbe};

let mut registry = Registry::new();
registry
    .register_probe(FormatId::Webp, Box::new(WebpProbe))
    .register_decoder(FormatId::Webp, Box::new(WebpDecoder))
    .register_encoder(FormatId::Webp, Box::new(WebpEncoder))
    .register_probe(FormatId::Png, Box::new(PngProbe))
    .register_decoder(FormatId::Png, Box::new(PngDecoder))
    .register_encoder(FormatId::Png, Box::new(PngEncoder));

let png = registry.convert(&bytes, FormatId::Png)?;
```

One decoder on its own. This needs `primateria-format-png`; with no registry, nested payloads (a PNG inside an ICO) are `UnsupportedFeature`:

```rust
use primateria::{DecodeContext, Decoder, Limits};

let image = primateria_format_png::PngDecoder.decode(&bytes, &DecodeContext::new(&Limits::default()))?;
```

</details>

### CLI

The binary is `prima`. Install it with `cargo install primateria-cli`, or from a clone run it with `cargo run -p primateria-cli --`.

```bash
prima convert photo.webp photo.png                           # target from the extension
prima convert photo.png photo.jpg --quality 80 --background 000000
prima convert photo.png photo.jpg --subsampling 420          # smaller JPEG, as phones write it
prima convert track.wav track.flac                           # lossless
prima convert config.json config.yaml
prima convert vendas.xlsx vendas.csv --sheet Março             # one sheet of several, by name or number
prima convert vendas.xlsx vendas.docx                        # a table in Word
prima convert report.docx tables.xlsx --tables               # its tables, without the text around them
prima convert notes.md notes.html
prima convert font.ttf font.woff2                             # for a web page: about 40% of the size
prima convert scan.jpg scan.pdf                              # one A4 page, the JPEG as it is
prima convert data.txt data.yaml --from json                 # name the source format
prima convert photo.webp out.wav                             # error: cannot convert image to audio

prima probe photo.webp                                       # webp
prima info photo.jpg                                         # size, orientation, DPI, ICC, EXIF; rate and duration; or glyphs
prima formats                                                # name and class, one per line
```

```text
prima convert <input> <output> [--from <format>] [--to <format>] [--quality <1-100>] [--subsampling <444|422|420>] [--background <RRGGBB>] [--bitrate <kbps>] [--sheet <name|number>] [--tables]
prima probe <input>
prima info <input>
prima formats
prima help
prima --version
```

### WebAssembly

```bash
npm install primateria
```

```js
import init, { convert, probe, formats, targets } from 'primateria';

await init();

const png  = convert(bytes, 'png');
const jpg  = convert(bytes, 'jpeg', { quality: 80, background: '000000' }); // quality 1–100, background RRGGBB
const yaml = convert(bytes, 'yaml', { from: 'json' });                      // name the source format
const name = probe(bytes);                                                  // 'png', 'webp', … or undefined
const text = probe(bytes, 'md');                                            // the file extension decides between text formats
const to   = targets('docx');                                               // ['markdown', 'html', …], what it converts to
```

Vite and webpack need no settings; for Node and other bundlers, see [the package](https://www.npmjs.com/package/primateria). `wasm-pack build wasm --target web --release` builds the module from this repository.

There is no file name in wasm: `convert` detects the source from the bytes alone, so for a text format pass `from`, such as what `probe` gives with the extension. [`web/`](https://github.com/renan-aalmeida/primateria/tree/master/web) is the demo page, a working example. Errors are thrown as `Error` with a `primateria:<code>:` prefix, such as `primateria:unknown_format`, `primateria:invalid_option`, `primateria:class_mismatch` and `primateria:would_lose_data`.

## How it compares

Against the popular Rust crate for each format, one thread each, on GitHub's Linux runner (AMD EPYC 9V74). A ratio is Primateria's speed ÷ the crate's: above 1, Primateria is faster. Two runs agreed within 10% on all but 4 of 187 ratios, but another processor can move them much more. Method, C libraries through Python, output sizes and memory: [docs/benchmarks.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/benchmarks.md).

**Speed: depends on the format; slower at most image formats.**

| Class | Decode | Encode | Primateria faster at | Primateria slower at |
|---|---:|---:|---|---|
| Images (`image`, `resvg`, `icns`) | 0.78× | 0.53× | SVG (5×), BMP, TGA; writing ICNS and TIFF | JPEG reading (3–4×); PNG and lossless WebP reading (1.5–3.6×) and writing (5–12×) |
| Audio (`symphonia`, `hound`, `flacenc`) | 0.84× | 1.89× | WAV (5–7×) | FLAC, MP3, Vorbis and AAC reading (1.6–2.2×); FLAC writing (1.9×) |
| Data (`serde_json`, `json5`, `serde_yaml`, `toml`, `csv`, `roxmltree`, `quick-xml`, `ical`, `calamine`) | 0.98× | 0.92×¹ | YAML (2.5–4.5×), JSON5 (1.4–2.8×), TOML writing (4×), CSV reading | vCard and iCalendar (1.5–2.8×), XLS (2×), XML (1.3–1.5×); CSV writing (3–5×) |
| Documents (`pdf-extract`, `rtf-parser`, `mobi`, `mail-parser`) | 0.54× | – | PDF (1.5×) | e-mail (3.3×), MOBI (2.6×), RTF (2×) |

<sub>¹ Without one outlier: the `toml` crate takes 2.5 s to write a 7.8 MB file, 74× Primateria's time. With it the average is 1.21×.</sub>

HEIC reads as fast as with libheif, and Opus 1.5× as fast as with libsndfile.

**Reliability: as safe; stricter on TOML, behind on YAML.**

| | Primateria | Popular crate |
|---|---:|---:|
| PngSuite | 176 / 176 | 176 / 176 |
| JSONTestSuite | 316 / 318² | 318 / 318 |
| toml-test 1.0 | 717 / 717 | 708 / 717 |
| yaml-test-suite | 279 / 402³ | 317 / 402 |
| Panics, hangs or crashes on 7508 hostile inputs | 0 | 0 |

<sub>² Duplicate keys are refused on purpose. ³ 89 cases use YAML features Primateria leaves out: tags, directives, complex keys, multiple documents.</sub>

**Footprint: much smaller.**

| | Primateria | The 19 crates above |
|---|---:|---:|
| Runtime dependencies | 3 | 190 |
| Crates with `unsafe` code | 0 | 95 |
| CLI binary, 63 formats | 5.3 MB | – |
| WASM module, 63 formats | 4.5 MB | – |

### When to use it

| Use Primateria when | Use something else when |
|---|---|
| you embed conversion in an app, a service or a web page and want one small API for images, audio, data, documents and fonts | speed is the point for images: `image` and Pillow decode them 1.2–1.3× faster on average, JPEG about 3× |
| the input is untrusted: no `unsafe` code anywhere in the dependency tree, allocation bounded by `Limits` | you write PNG or WebP in bulk: both are 5–12× slower to write than with `image`, for smaller files |
| you need strict TOML 1.0, or YAML that is faster and leaner than `serde_yaml` | you need full YAML, 16-bit images, JPEG XL or to write AVIF |

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/architecture-dark.jpg">
  <img alt="What depends on what. Your app, primateria-cli with all file I/O and primateria-wasm with the JS bindings use primateria, the facade with registry(). It holds the image, audio, data, document and office crates, and all of them depend on primateria-core: IR, traits, registry, limits and orientation." src="https://raw.githubusercontent.com/renan-aalmeida/primateria/master/docs/images/architecture-light.jpg" width="100%">
</picture>

- A format crate owns its bitstream end to end and depends on `primateria-core`. Five also use another format crate for a part they hold: `office` (an EPUB's pages), `eml` and `jupyter` use `html`, `eml` also `text`, `jupyter` also `json` and `markdown`, and `icns` and `pdf` use `png`. A container that embeds another format (a PNG inside an ICO, a JPEG inside a BMP) hands the payload to `DecodeContext::decode_nested`.
- `Object` is a `#[non_exhaustive]` enum with one variant per class, so a `Video` class can be added without changing the pipeline.
- The caller fills the registry, or `primateria::registry()` does it with every format compiled into the build. The CLI and `primateria-wasm` both use the facade.
- Every crate, its scope and its internals: [docs/crates.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/crates.md).

## Guarantees

These hold for the current code and are not to be traded away later.

| Guarantee | Meaning |
|---|---|
| **Bytes in, bytes out** | The public API converts slices and returns `Vec<u8>`; filesystem access lives in the CLI. |
| **Deterministic** | The same input and options produce the same output bytes. |
| **No `unsafe`** | Every crate is `#![deny(unsafe_code)]`. |
| **No panics on malformed data** | Truncated, hostile or unsupported input returns `Error`, never a crash. |
| **Bounded allocation** | `Limits` are checked before allocating: dimensions and pixel counts with checked arithmetic, audio sample counts before the samples, data depth and value counts while parsing. Defaults: [`Limits`](https://github.com/renan-aalmeida/primateria/blob/master/docs/crates.md#primateria-core--core). |
| **Embeddable** | No filesystem, threads or OS-specific code outside the CLI. The core and format crates build for `wasm32-unknown-unknown` without a shim. |
| **Pure Rust at runtime** | Codecs are implemented here; `miniz_oxide` supplies DEFLATE for PNG, TIFF, WOFF and the ZIP-based office formats. No C libraries. |

## Development

Requires **Rust 1.88** or newer.

```bash
cargo build  --workspace
cargo test   --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt    --check
```

- **More than 1600 tests:** unit tests in every crate, differential oracles against `image`, ffmpeg 6.0 and Python, and hostile-input tests for every format.
- **Corpus:** 121 synthetic real-world files must convert to every format of their class, and 2 more must stay `UnsupportedFeature`. How tests, fixtures and corpus are organised: [docs/crates.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/crates.md#tests).
- **Fuzzing:** every format has a `cargo-fuzz` target in `fuzz/`.
- **Benchmarks:** `compare/` measures Primateria against popular libraries by hand, outside the workspace and CI: [docs/benchmarks.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/benchmarks.md).

The workspace has 52 crates at version `0.2.1`, edition 2021; all but `primateria-wasm`, which goes to npm as `primateria`, and `primateria-benches` go to crates.io. Runtime dependencies are `miniz_oxide` and `thiserror`, plus `wasm-bindgen` in `primateria-wasm`; `image` is a dev-dependency, used as a differential oracle.

## Roadmap

| Milestone | State | Scope |
|---|---|---|
| **Solid** | done | PNG, JPEG, BMP, GIF, WebP and TIFF, with library, CLI and WASM; fuzzed and benchmarked |
| **Depth** | done | ICO/CUR, PNM, QOI and TGA; deeper PNG, JPEG, TIFF and WebP decoding; EXIF orientation; encode quality and background |
| **Classes** | done | Audio, data, documents and fonts next to images, each converting within its class. See the [CHANGELOG](https://github.com/renan-aalmeida/primateria/blob/master/CHANGELOG.md) |
| **Fidelity** | in progress | Done: ICC, EXIF and DPI passthrough (PNG, JPEG, TIFF, WebP, BMP). To do: 16-bit and interlaced PNG encode, streaming and tiled decode |
| **Modern** | in progress | Done: animation (GIF, PNG, WebP), reading AVIF. To do: a decision on JPEG XL (skip it, or use FFI) |

> Phases may move: this is a roadmap, not a promise.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The glyphs that `primateria-format-pdf` puts into PDF files come from the Liberation and Noto fonts, under the [SIL Open Font License 1.1](formats/pdf/fonts/OFL.txt), which asks nothing of the PDF files. The dictionary of Brotli in `primateria-format-font` comes from [google/brotli](https://github.com/google/brotli), under the [MIT licence](formats/font/src/brotli/LICENSE).
