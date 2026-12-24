# Primateria crates

The per-crate reference: what each crate decodes and encodes, and how. The [README](../README.md) has the overview and the guarantees; [formats.md](formats.md) has the format tables.

## Workspace layout

Workspace layout. Every crate below exists in this repository.

| Crate | Directory | Status | Scope |
|---|---|---|---|
| `primateria-core` | `core/` | ✅ now | image, audio, data, document and font IR, classes, traits, registry, limits, `DecodeContext`, `EncodeOptions`, EXIF orientation, the container that HEIC and AVIF share, the Ogg pages that Vorbis and Opus share, the ADTS headers that AAC packets of MP4 and Matroska files need, the text tags of audio files (Vorbis comments and ID3), the inverse MDCT that Vorbis and Opus share with AAC |
| `primateria-format-png` | `formats/png/` | ✅ now | 1/2/4/8/16-bit and Adam7 decode; 8-bit RGBA encode |
| `primateria-format-webp` | `formats/webp/` | ✅ now | VP8L, VP8 lossy and VP8X + `ALPH` decode; VP8L and VP8 + `ALPH` encode |
| `primateria-format-jpeg` | `formats/jpeg/` | ✅ now | baseline, extended and progressive decode; baseline encode with quality and background |
| `primateria-format-bmp` | `formats/bmp/` | ✅ now | 1/4/8/16/24/32-bpp and embedded JPEG/PNG decode; 32-bpp V4 encode |
| `primateria-format-gif` | `formats/gif/` | ✅ now | First-frame GIF87a/GIF89a decode; single-frame GIF89a encode |
| `primateria-format-tiff` | `formats/tiff/` | ✅ now | strips and tiles, planar, 8/16-bit, LZW/PackBits/Deflate, predictor, YCbCr; baseline LE encoder |
| `primateria-format-ico` | `formats/ico/` | ✅ now | ICO/CUR decode (PNG and DIB entries); single 32-bpp ICO encode |
| `primateria-format-pnm` | `formats/pnm/` | ✅ now | P1–P7 decode; P5/P6/P7 encode |
| `primateria-format-qoi` | `formats/qoi/` | ✅ now | QOI decode and encode |
| `primateria-format-tga` | `formats/tga/` | ✅ now | types 1/2/3/9/10/11 decode; uncompressed TGA 2.0 encode |
| `primateria-format-pcx` | `formats/pcx/` | ✅ now | version 0–5 decode; version 5 RLE encode, 8-bit grey or 24-bit RGB |
| `primateria-format-psd` | `formats/psd/` | ✅ now | PSD and PSB composite image decode (no layers); 8-bit PackBits PSD encode |
| `primateria-format-icns` | `formats/icns/` | ✅ now | ICNS (macOS icons), the largest icon in, one icon out; uses `primateria-format-png` for the PNGs inside |
| `primateria-format-svg` | `formats/svg/` | ✅ now | SVG decode, drawn as RGBA pixels by its own rasterizer; no text, filters or patterns |
| `primateria-format-heic` | `formats/heic/` | ✅ now, off by default | HEIC photo decode with an HEVC decoder of its own, for pictures predicted from themselves only; no encode |
| `primateria-format-avif` | `formats/avif/` | ✅ now, off by default | AVIF image decode with an AV1 decoder of its own, for pictures predicted from themselves only; no encode |
| `primateria-format-wav` | `formats/wav/` | ✅ now | PCM and 32-bit float WAV, plain or extensible, decode and encode |
| `primateria-format-aiff` | `formats/aiff/` | ✅ now | AIFF and AIFF-C (`NONE`, `sowt`, `fl32`) decode; AIFF and AIFF-C `fl32` encode |
| `primateria-format-flac` | `formats/flac/` | ✅ now | native FLAC decode; 8/16/24/32-bit encode |
| `primateria-format-mp3` | `formats/mp3/` | ✅ now | MPEG-1/2/2.5 Layer III decode and constant-bitrate encode |
| `primateria-format-mp4` | `formats/mp4/` | ✅ now | the sound of M4A, MP4 and QuickTime files: Apple Lossless decode and encode, AAC decode through `primateria-format-aac` |
| `primateria-format-aac` | `formats/aac/` | ✅ now | AAC-LC decode, in ADTS frames (`.aac`) |
| `primateria-format-vorbis` | `formats/vorbis/` | ✅ now | Ogg Vorbis I decode |
| `primateria-format-opus` | `formats/opus/` | ✅ now | Ogg Opus decode: SILK, CELT and both together |
| `primateria-format-matroska` | `formats/matroska/` | ✅ now | the sound of WebM, MKV and MKA files, each codec decoded by its own crate |
| `primateria-format-au` | `formats/au/` | ✅ now | Sun/NeXT AU: PCM, 32-bit float, A-law and μ-law decode; PCM and float encode |
| `primateria-format-json` | `formats/json/` | ✅ now | JSON (strict RFC 8259 decode; `json.dumps`-style encode), JSON Lines and JSON5 |
| `primateria-format-yaml` | `formats/yaml/` | ✅ now | safe YAML 1.2 subset decode; block-style encode |
| `primateria-format-toml` | `formats/toml/` | ✅ now | TOML 1.0 decode and encode |
| `primateria-format-ini` | `formats/ini/` | ✅ now | INI decode and encode, as Python's `configparser` reads it |
| `primateria-format-csv` | `formats/csv/` | ✅ now | CSV (RFC 4180 with `,` `;` or tab decode; `,` and CRLF encode) and TSV |
| `primateria-format-xml` | `formats/xml/` | ✅ now | XML 1.0 by the Primateria XML convention, decode and encode |
| `primateria-format-msgpack` | `formats/msgpack/` | ✅ now | MessagePack decode and encode, no extension types |
| `primateria-format-cbor` | `formats/cbor/` | ✅ now | CBOR (RFC 8949) decode and encode |
| `primateria-format-bson` | `formats/bson/` | ✅ now | BSON 1.1 decode and encode, `mongodump` files included |
| `primateria-format-plist` | `formats/plist/` | ✅ now | Apple property lists: XML and binary decode; XML encode |
| `primateria-format-subtitle` | `formats/subtitle/` | ✅ now | SRT, WebVTT and ASS/SSA decode and encode, as a list of cues |
| `primateria-format-vobject` | `formats/vobject/` | ✅ now | vCard and iCalendar decode and encode, as a table with a column per property |
| `primateria-format-markdown` | `formats/markdown/` | ✅ now | CommonMark 0.31.2 and pipe tables, decode (raw HTML stays text) and encode |
| `primateria-format-asciidoc` | `formats/asciidoc/` | ✅ now | AsciiDoc as Asciidoctor reads it, decode (no `include`) and encode |
| `primateria-format-jupyter` | `formats/jupyter/` | ✅ now | Jupyter notebooks (nbformat 4) decode; uses `primateria-format-json`, `primateria-format-markdown` and `primateria-format-html` |
| `primateria-format-eml` | `formats/eml/` | ✅ now | E-mail messages (RFC 5322 and MIME) decode; uses `primateria-format-html` |
| `primateria-format-html` | `formats/html/` | ✅ now | forgiving HTML decode; HTML5 page encode, safe-mode URLs |
| `primateria-format-text` | `formats/text/` | ✅ now | plain text decode and encode |
| `primateria-format-office` | `formats/office/` | ✅ now | XLSX and ODS (data), DOCX, ODT, RTF and EPUB (documents), decode and encode; XLS (data), DOC, PPTX, ODP and MOBI (documents), decode; uses `primateria-format-html` for the pages of e-books |
| `primateria-format-pdf` | `formats/pdf/` | ✅ now | the text and tables of a PDF as a document; documents as PDF pages, with glyphs of Liberation and Noto fonts (OFL 1.1) for what is outside Windows-1252; uses `primateria-format-png` for pictures with transparency |
| `primateria-format-font` | `formats/font/` | ✅ now | TTF and OTF, WOFF and WOFF2 decode and encode, with a Brotli decoder and encoder of its own |
| `primateria-cli` | `cli/` | ✅ now | `convert` (`--from`, `--to`, `--quality`, `--subsampling`, `--background`, `--bitrate`, `--sheet`, `--tables`), `probe`, `info`, `formats`, `help`, `--version` |
| `primateria` | `primateria/` | ✅ now | facade: `registry()` + re-exports (every format feature on by default but `heic` and `avif`, for the patents on their codecs) |
| `primateria-wasm` | `wasm/` | ✅ now | `wasm-bindgen` `convert` (options: quality, background and source format), `probe` (optional extension), `formats`, `targets`; `web/` is the demo page made with it, and `wasm/npm/` the npm package |
| `primateria-benches` | `benches/` | ✅ now | criterion decode/encode throughput for PNG, WebP, JPEG, BMP, GIF and TIFF |

Each format registered in the facade also has a `cargo-fuzz` target in `fuzz/`.

## Crates

### `primateria-core` — `core/`

The IR:

```rust
Object::Image(Image { buffer, color, meta })
Object::Audio(Audio { buffer, meta })
Object::Data(Value)
Object::Document(Document)
Object::Font(Font)
```

| Type | Contents |
|---|---|
| `ImageBuffer` | `{ width, height, format, data }`; `to_format(PixelFormat)` converts between pixel formats |
| `PixelFormat` | `Rgba8`, `Rgb8`, `Gray8`, `GrayAlpha8` |
| `ColorSpace` | `Srgb`, `LinearSrgb`, `Gray` |
| `Metadata` | `{ icc, exif, dpi, orientation }` |
| `AudioBuffer` | `{ sample_rate, channels, samples }`, interleaved in WAV channel order (L R C LFE Ls Rs…); `AudioBuffer::new` rejects a zero rate or channel count, a partial frame and 24-bit values out of range; `frames()` is samples per channel |
| `Samples` | `U8`, `I16`, `I24` (in an `i32`), `I32`, `F32` |
| `AudioMeta` | `{ tags }`: names, as Vorbis comments have them, and values |
| `Value<'a>` | `Null`, `Bool`, `Int(i64)`, `Float(f64)`, `String`, `DateTime` (RFC 3339 text), `Array`, `Map` (a `Vec` of pairs, in source order), `Bytes`; text and keys are `Cow<'a, str>`, borrowed from the input where the decoder can (CSV, XML), and `into_owned()` makes a `Value<'static>` |
| `Document` | `blocks`: a `Vec<Block>`; paragraphs, headings, lists, quotes, code and tables holding `Inline`s. An `Inline::Image` has the `width` and `height` it is shown at, in 1/96 of an inch, where the source says them |
| `Table` | `{ header, align, rows, spans }`, made by `Table::new(header, rows)`: every cell of the grid, those that a merged one covers empty; an `Option<Align>` for each column, which may be fewer than there are; and a `Span { row, column, rows, columns }` for each merged cell. `columns()` is the longest row's length, and `grid()` says of each cell whether it is a `Slot::Cell { rows, columns }` or `Slot::Covered`; it ignores a span that is wrong |
| `Font` | `{ flavor, tables }`: the first four bytes of the sfnt file, which say what the outlines are, and the tables as pairs of tag and bytes; `Font::new(flavor, tables)` puts them in order of tag and `table(tag)` finds one |
| `Class` | `Image`, `Audio`, `Data`, `Document`, `Font`; `FormatId::class()` and `Object::class()` |
| `FormatId` | one variant per format; `FormatId::ALL` lists them |

`Object`, `Block`, `Inline`, `Table`, `Align`, `PixelFormat`, `ColorSpace`, `Metadata`, `Samples`, `AudioMeta`, `Value`, `Font`, `Class`, `FormatId` and `Error` are `#[non_exhaustive]`: match them with a wildcard arm, start a `Metadata` from `Metadata::default()` and make a `Font` with `Font::new`. `Object::image()`, `audio()`, `data()`, `document()` and `font()` give `Error::ClassMismatch` for an object of another class.

The traits:

```rust
pub trait Probe   { fn probe(&self, input: &[u8]) -> Confidence; } // No < Weak < Certain
pub trait Decoder { fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>>; }
pub trait Encoder { fn encode(&self, obj: &Object<'_>, opts: &EncodeOptions) -> Result<Vec<u8>>; }
```

- `Probe`, `Decoder` and `Encoder` require `Send + Sync`, so one `Registry` can serve many threads (in an `Arc` or a `static`).
- A probe sees the whole input. `Registry::probe` picks the highest `Confidence`; on a tie the first registered probe wins. `Registry::detect(input, hint)` does the same, except that a `hint` whose probe answers at least `Weak` wins when no probe is `Certain`.
- `DecodeContext` carries the limits (`ctx.limits()`) and `ctx.decode_nested(id, bytes)`, which decodes an embedded payload with the registered decoder for `id`, at most two levels deep (`LimitExceeded("nesting")`). `DecodeContext::new(&limits)` makes one without a registry, for calling a decoder directly; nested payloads are then `UnsupportedFeature("nested image")`.
- `EncodeOptions`: `with_quality(1..=100)` / `quality()`, `with_subsampling(Subsampling::Y444 | Y422 | Y420)` / `subsampling()`, `with_background([r, g, b])` / `background()` (white by default), `with_bitrate(kbps)` / `bitrate()`, `with_tables_only(bool)` / `tables_only()` for a document that becomes data, and `validate()`, which returns `Error::InvalidOption`. Encoders ignore options they have no use for: JPEG reads quality, subsampling and background, PCX background and MP3 bitrate.

The registry:

- `convert(input, to)` and `convert_with(input, to, &limits, &opts)` validate the options, check the input length limit, probe, check that the source and `to` share a class (`Error::ClassMismatch`; an image to PDF passes, as a document of that picture; data to a document as `Document::from_data`; a document to data as `Document::to_data`; `FormatId::converts_to` is the rule), decode, turn an image upright with `apply_orientation`, then encode. The pictures inside a document that the target cannot show become PNG; more than 16 times `max_pixels` of them is `LimitExceeded("pixels")`. Audio and data pass through untouched. `convert_with_limits(input, &limits, to)` is still there.
- `convert_reporting(input, from, to, &limits, &opts)` also says whether the file has more pictures than the output: frames, or pages.
- `convert_from(input, from, to, &limits, &opts)` and `decode_from(input, from, &limits)` take the source format instead of probing.
- `decode(input, &limits)` probes and decodes only; the pixels stay as stored.
- A missing probe, decoder or encoder is `Error::UnsupportedFormat`.

`primateria_core::exif::orientation(blob)` reads the Orientation from a TIFF-structured EXIF blob; malformed EXIF reads as "no orientation" and never fails a decode. `apply_orientation(image)` applies orientations 2..=8 and resets `meta.orientation` (and the tag inside `meta.exif`) to 1, so an image is never rotated twice.

`primateria_core::picture` is for pictures inside documents: `to_url(bytes)` and `from_url(url)` make and read the `data:` URL of an `Inline::Image`, `kind`, `size` and `Jpeg::read` look at a file's header, `pixels` reads a length such as `2.5cm`, `shown` and `fit` work out the size to show a picture at, and `each_image(blocks, f)` visits every image of a document. `primateria_core::base64` is the codec under it.

`primateria_core::table` is for formats with merged cells: a `TableBuilder` takes the cells of a table as a file has them, covered ones too, and makes the `Table`; `parts(&grid)` gives what each row has of each cell, for a format that writes a merged cell row by row, and `end_at_header(&mut grid)` ends those of the header row there.

`Image.sequence` holds what comes after the first picture, which is in `buffer`: `Sequence::Animation`, whose frames are what each one changes, with a time in milliseconds and how often it plays, or `Sequence::Pages`, whole images. `Image.more` says that the file has pictures that are not here, because the decoder was told to stop at the first (`DecodeContext::only_first`) or could not read them. `Canvas` draws the frames of a file one after the other, by the rules GIF, APNG and WebP share, for the decoders.

**Limits**, checked *before* allocation, default to:

| Field | Default | Exceeded |
|---|---|---|
| `max_input_bytes` | 512 MiB, about 45 minutes of CD-quality WAV; the tables of a font, once decompressed, too | `LimitExceeded("input bytes")` |
| `max_dimension` | 16 384 pixels per axis | `LimitExceeded("dimension")` |
| `max_pixels` | 64 Mi pixels in a picture; the frames or pages of a file, 4 times that together | `LimitExceeded("pixels")` |
| `max_audio_samples` | 2^28 samples across all channels, about 46 minutes of 48 kHz stereo | `LimitExceeded("audio samples")` |
| `max_data_depth` | 128 levels of nested arrays and maps | `LimitExceeded("data depth")` |
| `max_data_nodes` | 2^24 values, YAML alias copies included, or table cells that merged ones cover | `LimitExceeded("data nodes")` |

Image memory stays bounded by the pixel limits. Keep `max_data_depth` in the low thousands at most: dropping a `Value` recurses, so a far higher cap lets hostile input overflow the stack.

### `primateria-format-webp` — `formats/webp/`

Decode **and** encode.

- `WebpProbe` is `Certain` for `RIFF....WEBP`.
- `WebpDecoder` reads still images: `VP8L` (lossless), `VP8 ` (a lossy key frame, RFC 6386) and `VP8X` with an `ALPH` alpha plane (raw or VP8L-coded, any of the four filters). Output is `PixelFormat::Rgba8`. The first `EXIF` chunk of a `VP8X` file fills `meta.exif` and `meta.orientation`, and its first `ICCP` chunk `meta.icc`; `XMP ` and unknown chunks are skipped.
- Lossy output matches `image` (image-webp) byte for byte on the 13 lossy fixtures and on a 3840×2160 ffmpeg/libwebp file.
- Animations are read and written (`ANIM`, `ANMF`), each frame lossless or, with a quality, lossy.
- `WebpEncoder` writes lossless `VP8L` from any `PixelFormat`, or a lossy `VP8 ` key frame when `EncodeOptions::quality()` is set: every macroblock takes the prediction with the least error for its bits, and a second pass codes with the token probabilities the first one found. Lossy files hold sides up to 16,383 pixels and keep alpha exactly, in an `ALPH` chunk. With `meta.exif`, an RGB `meta.icc` or lossy alpha the file becomes `VP8X` (ICC, alpha and EXIF flags) with `ICCP` before and `EXIF` after the image. `Registry::convert_from` gives a JPEG quality 80 when the options have none.

<details>
<summary><strong>Decoder internals</strong> — VP8L and VP8</summary>

- VP8L: LSB-first bit reader; canonical Huffman in simple and normal form, meta-prefix code groups, at most 8 192 Huffman groups; LZ77 backward references with the 120-entry distance map; colour cache from 1 to 11 bits; the four inverse transforms (predictor, cross-colour, subtract-green, colour-indexing)
- VP8: boolean decoder, frame header and token partitions, intra prediction, inverse WHT and DCT, normal and simple loop filters, fancy upsampling from YUV 4:2:0

</details>

<details>
<summary><strong>Encoder internals</strong> — deterministic VP8L writer</summary>

- Subtract-green, then the predictor transform: each 16×16 block gets the mode with the smallest sum of absolute residuals
- Literals
- Greedy LZ77 matches from a hash chain (depth 8, 1M-position ring, distances capped at 1 048 456)
- 8-bit colour cache
- No cross-colour or colour-indexing transform and no meta-Huffman groups

An image that is small, or that keeps repeating colours or pixel pairs, is coded with and without the transforms, and the smaller stream is kept. Encoding is deterministic.

</details>

### `primateria-format-png` — `formats/png/`

Decode **and** encode.

- `PngProbe` is `Certain` for the 8-byte PNG signature.
- `PngDecoder` handles every colour type — 0 gray, 2 RGB, 3 palette, 4 gray+alpha, 6 RGBA — at every bit depth the spec allows (1/2/4/8/16), plain or Adam7 interlaced, and always emits `Rgba8`: gray and palette expanded, `tRNS` applied (16-bit keys compared before scaling), 16-bit samples rounded to 8 bits as `(v + 128) / 257`. The first `eXIf` chunk fills `meta.exif` and `meta.orientation`, the first `iCCP` that inflates (up to 16 MiB) `meta.icc`, and a `pHYs` in pixels per metre `meta.dpi`; a `pHYs` with unit 0 is only an aspect ratio and gives no DPI. An APNG decodes as its default image. An APNG gives its animation; its default image is left out when it is not a frame.
- `PngEncoder` accepts every pixel format and writes 8 bits per sample in the smallest colour type that holds the pixels exactly: 0 gray when R = G = B everywhere, 2 RGB when every alpha is 255, else 4 or 6. Rows are non-interlaced, each with the filter (None, Sub, Up, Average, Paeth) whose output has the smallest sum of absolute signed bytes, as libpng picks; then a single `IDAT` (via `miniz_oxide`: zlib level 6, or a single match probe and no match under 6 bytes when more than a third of the filtered bytes are ±1 or ±2, as in smooth photos) and `IEND`, with a `const` CRC-32 table. Before `IDAT` come `iCCP` from `meta.icc`, `pHYs` from `meta.dpi` and `eXIf` from `meta.exif`, each only when set. An RGB profile keeps grey pixels in colour type 2 or 6; a grey profile on colour pixels, or a profile in another colour space, is not written. An animation is written as an APNG, every frame in one colour type.

<details>
<summary><strong>Validation is strict</strong></summary>

- CRC per chunk
- `IHDR` first and unique
- `PLTE` / `tRNS` before `IDAT`
- Contiguous `IDAT`, `IEND` required
- Unknown critical chunks rejected, unknown ancillary chunks skipped
- Bytes after `IEND` ignored

</details>

### `primateria-format-jpeg` — `formats/jpeg/`

Decode **and** encode.

- `JpegProbe` is `Certain` for `FF D8 FF`.
- `JpegDecoder` decodes 8-bit Huffman-coded JPEG: baseline (`SOF0`) and extended (`SOF1`) sequential, interleaved or one component per scan, and progressive (`SOF2`) with spectral selection and successive approximation. Tables and the restart interval may change between scans, and restart markers are honoured. More than 500 progressive scans is `LimitExceeded("scans")`. Output is `Rgba8`; chroma upsampling is nearest-neighbour. The first `APP1` `Exif` segment fills `meta.exif` and `meta.orientation`; the `APP2` `ICC_PROFILE` chunks, joined in number order, fill `meta.icc` (a missing or repeated chunk drops the profile); a JFIF `APP0` in dots per inch or per cm fills `meta.dpi`.
- Arithmetic coding, 12-bit samples, lossless, hierarchical and CMYK/YCCK JPEG are `UnsupportedFeature`.
- `JpegEncoder` accepts every pixel format, composites alpha onto `EncodeOptions::background()` (white by default) and writes a baseline JPEG with the Annex K tables scaled to `quality()` (default 90), its chroma at `subsampling()` (default 4:4:4; 4:2:2 and 4:2:0 average each 2x1 or 2x2 box). `meta.dpi` sets the JFIF density in dots per inch (otherwise units 0, 1:1); `meta.exif` goes into `APP1` and an RGB `meta.icc` into `APP2` `ICC_PROFILE` chunks of up to 65519 bytes. EXIF over 65527 bytes, a profile over 255 chunks, or a grey or CMYK profile is not written.

### `primateria-format-bmp` — `formats/bmp/`

Decode **and** encode.

- `BmpProbe` is `Certain` for `BM` followed by a DIB header size the decoder accepts, `Weak` for `BM` alone.
- `BmpDecoder` reads `BITMAPCOREHEADER` (12 bytes: 1/4/8/24 bpp) and `BITMAPINFOHEADER`/V2/V3/V4/V5 (40/52/56/108/124 bytes: 1/4/8/16/24/32 bpp), with `BI_RGB` (0), `BI_BITFIELDS` (3), `BI_RLE8` (1) and `BI_RLE4` (2). Rows may be bottom-up or top-down; palettes (1/4/8 bpp), arbitrary contiguous channel masks, and an explicit alpha mask are supported. Output is `Rgba8` with `ColorSpace::Srgb`; positive `biXPelsPerMeter` and `biYPelsPerMeter` fill `meta.dpi`.
- `BI_JPEG` and `BI_PNG` payloads are decoded by the registered JPEG or PNG decoder through `DecodeContext::decode_nested`; their size must match the BMP header's.
- 32-bpp `BI_RGB` forces alpha to 255: legacy files put junk in the fourth byte. Only an explicit `BI_BITFIELDS` alpha mask is honoured.
- `BmpEncoder` accepts every pixel format and writes a deterministic 32-bpp `BITMAPV4HEADER` `BI_BITFIELDS` file: `bfOffBits = 134`, the RGBA masks both inside the header and in the 12-byte block after it, `biCompression = 3`, `biSizeImage = width * height * 4`, pixels per metre from `meta.dpi` (0, "not given", without it), and BGRA rows bottom-up. Alpha is preserved.
- `BI_ALPHABITFIELDS`, CMYK (`BI_CMYK*`), the OS/2 v2 64-byte header and 2-bpp images are rejected; there is no encoder shape other than 32-bpp V4.

### `primateria-format-gif` — `formats/gif/`

Decode **and** encode.

- `GifProbe` matches the six-byte `GIF87a` and `GIF89a` signatures.
- `GifDecoder` reads the logical screen, a global or local colour table, LZW image data, interlace pass ordering and Graphic Control Extension transparency, and returns `Rgba8` with `ColorSpace::Srgb` at the logical-screen size. Pixels outside the first frame's rectangle stay transparent black, matching `image`.
- Later frames become the `Image.sequence`, with the disposal methods and the loop count (`NETSCAPE2.0`, `ANIMEXTS1.0`). One that cannot be read ends the animation there, with `Image.more` set.
- `GifEncoder` accepts any `PixelFormat`, expands `Rgb8`, `Gray8` and `GrayAlpha8` to RGBA, uses the exact palette at 256 or fewer distinct colours and a deterministic median cut above that, maps alpha below 128 to one transparent index, and writes a GIF89a frame with a global colour table. The later frames of an animation have a table each and leave transparent what they do not change; times are rounded to hundredths of a second, and what is lost in one frame goes to the next.

### `primateria-format-tiff` — `formats/tiff/`

Decode **and** encode.

- `TiffProbe` is `Certain` for `II`/`MM` with magic 42 or 43.
- `TiffDecoder` reads the pages of a classic little- or big-endian TIFF, in strips or tiles (partial edge tiles included), chunky or planar (`PlanarConfiguration` 2): 8 or 16 bits per sample (16-bit rounded to 8 as `(v + 128) / 257`), 1..=4 samples, photometric WhiteIsZero/BlackIsZero/RGB/Palette and 8-bit YCbCr (`YCbCrSubSampling` 1, 2 or 4), compression none/LZW/PackBits/Deflate, the horizontal predictor (`Predictor` 2), `ExtraSamples` 1 (un-premultiplied) or 2. It always emits `Rgba8` with `ColorSpace::Srgb`. The `Orientation` tag fills `meta.orientation`; the pixels stay as stored. `ICCProfile` (34675) fills `meta.icc`, and `XResolution`/`YResolution` in inches (the default unit) or centimetres fill `meta.dpi`; unreadable tags read as none. Pages are the IFDs of the main chain that are not a smaller copy or a mask (`NewSubfileType`). One that cannot be read ends them, with `Image.more` set.
- `TiffEncoder` accepts every pixel format (gray is written as RGB) and writes one uncompressed little-endian strip (`RowsPerStrip = height`, `Photometric = 2`, `BitsPerSample` after the IFD, pixel data at offset 140 for RGB and 154 for RGBA, `ExtraSamples = 2` when RGBA). `meta.dpi` adds `XResolution`/`YResolution` in hundredths with `ResolutionUnit = 2`, and an RGB `meta.icc` the `ICCProfile` tag; their values follow `BitsPerSample` and move the pixel data back. EXIF is not written. `Sequence::Pages` become an IFD each.
- BigTIFF is probed but `UnsupportedFeature("tiff: BigTIFF")`. 1/2/4/32-bit, signed and float samples, 16-bit palette and YCbCr, CMYK/CIELab, JPEG/CCITT compression, the floating-point predictor, subsampled YCbCr that is planar or predicted, and fill orders other than 1 are rejected; later pages are ignored.

### `primateria-format-ico` — `formats/ico/`

Decode **and** encode.

- `IcoProbe` is `Certain` for an `ICONDIR` (type 1 icon or 2 cursor) whose entries lie inside the input, `Weak` when only the 6-byte header matches.
- `IcoDecoder` picks one entry: the largest area, then the highest bit depth, then the first. A PNG entry goes to the registered PNG decoder through `DecodeContext::decode_nested`. Any other entry is a `BI_RGB` DIB at 1, 4, 8, 24 or 32 bpp: below 32 bpp alpha comes from the AND mask, at 32 bpp from the alpha channel (the AND mask when that is all 0). A 32-bpp entry whose alpha channel carries alpha may leave the AND mask out. A cursor decodes like an icon; its hotspot is ignored. Output is `Rgba8`.
- `IcoEncoder` accepts every pixel format up to 256×256 and writes a deterministic single-image ICO with one 32-bpp BGRA DIB and an AND mask set where alpha is 0. Larger images are `UnsupportedFeature("ico: larger than 256x256")`.
- The format name is `ico`. `.cur` files decode, but `cur` is not a target name.

### `primateria-format-pnm` — `formats/pnm/`

Decode **and** encode.

- `PnmProbe` is `Certain` when the whole header parses, `Weak` for `P1`–`P7` plus whitespace.
- `PnmDecoder` reads the first image of a P1–P7 file — PBM, PGM and PPM in plain or raw form, and PAM — with `#` comments and maxval up to 65535. Every sample is scaled to 8 bits with rounding, `(v * 255 + maxval / 2) / maxval`. Output follows the input: `Gray8`, `GrayAlpha8`, `Rgb8` or `Rgba8`. PAM takes the `BLACKANDWHITE`, `GRAYSCALE` and `RGB` tuple types and their `_ALPHA` forms.
- `PnmEncoder` accepts every pixel format and writes maxval 255: P5 (gray) or P6 (colour) when every alpha value is 255, otherwise P7 with `GRAYSCALE_ALPHA` or `RGB_ALPHA`.
- `pnm`, `pbm`, `pgm`, `ppm` and `pam` all name this format; the encoder picks P5, P6 or P7 from the pixels, not from the name.

### `primateria-format-qoi` — `formats/qoi/`

Decode **and** encode, per the QOI specification.

- `QoiProbe` is `Certain` for `qoif` with a valid 14-byte header, `Weak` for `qoif` with any other header.
- `QoiDecoder` gives `Rgba8` for 4-channel files and `Rgb8` for 3-channel ones, with `ColorSpace::Srgb` (colorspace 0) or `LinearSrgb` (1). The end marker is optional, as in the reference decoder.
- `QoiEncoder` follows the reference encoder's op priority; its output is byte-identical to ffmpeg's on the test fixtures. Formats with alpha are written as 4 channels, the rest as 3.

### `primateria-format-tga` — `formats/tga/`

Decode **and** encode.

- TGA has no magic number. `TgaProbe` answers `Weak` for a header the decoder accepts and `Certain` only when the TGA 2.0 footer (`TRUEVISION-XFILE.\0`) ends the input. `primateria::registry()` registers TGA last, so a format with a real signature wins a tie.
- `TgaDecoder` reads image types 1/9 (colour-mapped: 8-bit indices into 15, 16, 24 or 32-bit entries), 2/10 (truecolour 15, 16, 24 or 32-bit) and 3/11 (gray 8 or 16-bit), raw or RLE, in all four origins. Alpha follows the descriptor's alpha bits; a TGA 2.0 extension area whose attributes type says "no alpha" or "undefined" drops it. Output is `Rgb8`, `Rgba8`, `Gray8` or `GrayAlpha8`.
- `TgaEncoder` writes a deterministic uncompressed top-left file with a TGA 2.0 footer: `Gray8` as 8-bit gray, everything else as 24-bit BGR when opaque or 32-bit BGRA.
- 16-bit colour-map indices are `UnsupportedFeature`.

### `primateria-format-font` — `formats/font/`

Decode **and** encode, the three formats.

- `TtfProbe` is `Certain` for `00 01 00 00`, `true`, `OTTO` or `ttcf` where a font would have them, `WoffProbe` for `wOFF` and `Woff2Probe` for `wOF2`.
- Every encoder drops `DSIG` and computes the checksums of the tables and `head.checkSumAdjustment` again.
- `Woff2Encoder` transforms `glyf` and `loca`. When a glyph would not come back the same (points after the end of a contour, instructions cut short), both are stored untransformed.

<details>
<summary><strong>Brotli internals</strong> — RFC 7932</summary>

- Decoder: all of the RFC, the static dictionary and its 121 transforms included; the dictionary is checked against the CRC-32 the RFC gives. `src/brotli/LICENSE` says where it comes from. No large-window extension: WOFF2 does not use it
- Encoder: matches from a binary tree over a window of 4 MB, and two passes that look for the cheapest way to code each meta-block of 512 KB, the second with the prices the first one found
- Literals, commands and distances are split into blocks by type and the types grouped until merging two costs more than it saves; literals also take one of 64 contexts by the two bytes before
- It does not look words up in the static dictionary, whose words come from text and HTML
- Costs are in integers, so the same font gives the same bytes on every machine

</details>

### `primateria-cli` — `cli/`

Binary `prima`, with `convert`, `probe`, `info`, `formats`, `help` and `--version`, on top of `primateria::registry()`. `info` decodes the input and prints `name: value` lines: format and class, then for an image `size` (as stored), `pixel format`, `orientation`, `dpi` (one decimal), `icc` (bytes and colour space) and `exif` (bytes), each `none` when absent; for audio `sample rate`, `channels`, `samples` and `duration`; for a font `outlines` (TrueType or CFF), `glyphs` and `tables`.

| Exit code | Meaning |
|---|---|
| `0` | ok |
| `1` | any runtime error (I/O, decode, encode, a class mismatch, a `WouldLoseData` refusal, an output extension that names no format, or an unknown `probe` or `info` input) |
| `2` | usage, including an unknown `--from` or `--to`, a `--quality` outside 1–100, a `--subsampling` other than 444, 422 or 420, and a `--background` that isn't six hex digits |

The target format comes from `--to` or the output file extension. The source format comes from `--from`, which skips detection, or else from the content, with the input file's extension as the hint when no probe is `Certain`; `probe` uses the same hint. `jpg`, `tif`, `pbm`, `pgm`, `ppm`, `pam`, `aif`, `aifc`, `ogg`, `oga`, `mp4`, `m4b`, `m4v`, `mov` and `yml` are accepted aliases. `--quality`, `--subsampling` and `--background` fill `EncodeOptions` for JPEG, `--bitrate` for MP3. The argument parser is hand-written. One cargo feature per format (all on by default) forwards to the facade's.

## Tests

**More than 1600 tests** pass with `cargo test --workspace`; 16 more are `#[ignore]`d: fixture regenerators, and dumps of our FLAC, ALAC and CSV output for checking by hand against ffmpeg and Python.

- Unit tests in every crate
- `core/tests/registry_pipeline.rs` — pipeline order, limit check before decode, source hint and class check, mock formats only
- `formats/<name>/tests/` — differential oracles, hand-built bitstreams and hostile input for every format; every audio and data crate also tries each prefix of its fixtures and single-byte flips. The oracles: `image` for images (QOI against ffmpeg's output), ffmpeg 6.0 for audio, Python 3.13's `json`, `tomllib`, `csv` and `xml.etree` for data, and handwritten YAML 1.2 spec examples for YAML, wawoff2 for WOFF2
- `primateria/tests/` — the facade: `registry.rs`, `pixel_formats.rs` (every encoder takes every pixel format), `orientation.rs` (EXIF orientation end to end against `image`), `metadata.rs` (ICC, EXIF and DPI through PNG and JPEG), `bmp_embedded.rs` (JPEG and PNG inside BMP), `pictures.rs` (pictures inside documents) and `corpus.rs`
- `cli/tests/cli.rs` — spawns the built binary
- `wasm/tests/convert.rs` and `benches/tests/harness.rs`

**Corpus.** `tests/corpus/ok/` holds 121 synthetic real-world files: 51 images, 25 audio files, 25 data files, 17 documents and 3 fonts. `tests/corpus/generate.sh` (needs ffmpeg with libwebp) regenerates them. Each one converts to every format of its own class, and the output decodes again: images keep their dimensions, audio its exact samples (8-bit ones widened to 16 in an M4A), and data its value on a round trip to its own format and between JSON and YAML, and a font its tables. A `WouldLoseData` refusal is allowed for audio and data. The 2 files in `tests/corpus/unsupported/` must stay `UnsupportedFeature`. It runs with every format compiled in:

```bash
cargo test -p primateria --test corpus -- --nocapture   # corpus: 121/123 files convert (98%)
```

**Fixtures.** `tests/fixtures/` holds 447 files, named by format (`png-*`, `jpeg-*`, `webp-*`, `bmp-*`, `gif*`, `tiff-*`, `ico-*`, `pnm-*`, `qoi-*`, `tga-*`, `wav-*`, `aiff-*`, `flac-*`, `mp3-*`, `vorbis-*`, `json-*`, `yaml-*`, `toml-*`, `csv-*`, `xml-*`, plus `lossless.webp`, `palette.webp`, `baseline-444.jpg`, `baseline-420.jpg`, `gray.jpg` and `photo-like.png`/`photo-like-q90.jpg`). Each image format crate's `src/fixture_gen.rs` regenerates its own with `cargo test -p primateria-format-<name> --lib -- --ignored regenerate`; the ffmpeg-based ones need ffmpeg 6.0 on `PATH`. WebP fixtures come from `cargo run -p primateria-format-webp --example gen_fixtures`. For the audio and data crates, `formats/<name>/fixtures.sh` or `fixtures.py` says how theirs were made. `.gitattributes` keeps fixture and corpus bytes exactly as committed and `.sh` files on LF line endings, also on Windows checkouts.

Every library crate also builds for `wasm32-unknown-unknown`; `primateria-wasm` targets it exclusively.
