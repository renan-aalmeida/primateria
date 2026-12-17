# Changelog

All notable changes to this project are documented in this file. The format is based on Keep a Changelog and this project adheres to Semantic Versioning.

## [0.1.0] - Unreleased

The first release on crates.io. Until now the project was called Midas and was versioned `1.0.0` without being published; it ships as `primateria` (crates `primateria-*`, CLI binary `prima`) and starts again at `0.1.0`, since `midas` and `midas-cli` belong to other projects on crates.io and the API is still changing. The sections below this one are the Midas history. Breaking API changes are marked **Breaking** under Changed.

### Added

- `MarkdownEncoder` in `primateria-format-markdown`: a document as CommonMark that the decoder reads back to the same document, checked on all 652 CommonMark spec examples. Registered by default, so HTML-free conversions now reach Markdown: `.txt → .md`, `.md → .md` (normalized).
- `primateria-format-text`: plain text (`text`, alias `txt`) as a `Document`. Decoding splits paragraphs at blank lines and keeps every character as text; encoding lays a document out readably, keeping every word and URL (`text <url>`) and turning headings, quotes, lists and code into layout. Its probe runs after Markdown's, so unnamed text stays Markdown. Registered by default (feature `text`) with a `cargo-fuzz` target. Markdown → plain text and plain text → HTML now convert.
- TSV (`tsv`) in `primateria-format-csv`: `TsvDecoder`, `TsvEncoder` and `TsvProbe` read and write tab-separated values with CSV's rules and Python's `excel-tab` output. TSV's probe runs before CSV's, so unnamed tab-separated text is TSV; a `.csv` name still picks CSV. Registered by default (feature `tsv`) with a `cargo-fuzz` target; the corpus gains a tab-separated sheet.
- `primateria-format-au`: Sun/NeXT AU (`au`, alias `snd`). Decodes 8 to 32-bit PCM, 32-bit float, μ-law and A-law; encodes every sample format as PCM or float with ffmpeg's 32-byte header. Registered by default (feature `au`) with a `cargo-fuzz` target; the corpus gains a 16-bit stereo and a μ-law file.
- Telephone and compressed audio: WAV A-law, μ-law, Microsoft ADPCM and 4-bit IMA ADPCM, and AIFF-C `ulaw`, `alaw` and `twos`, decode into 16-bit PCM, sample for sample as ffmpeg decodes them. `primateria_core::g711` holds the A-law and μ-law tables. The corpus `wav-alaw.wav`, `wav-adpcm.wav` and `aiff-ulaw.aifc` now convert.
- `prima info <input>`: the detected format and class, then for an image its size, pixel format, orientation, DPI, ICC profile and EXIF (each `none` when absent), for audio its sample rate, channels, sample type and duration. Unknown input exits 1. Closes #8 with the PNG, JPEG, TIFF, WebP and BMP metadata above.
- TIFF, WebP and BMP keep metadata too. TIFF reads and writes the ICC profile (tag 34675) and `XResolution`/`YResolution`; WebP the `ICCP` and `EXIF` chunks, writing `VP8X` when there is metadata; BMP the pixels per metre. TIFF doesn't copy EXIF, whose sub-IFD offsets point into the file. Part of #8.
- PNG and JPEG keep ICC profiles, EXIF and DPI. Decoders fill `Metadata::icc` and `dpi` (EXIF was already read), and encoders write all three back: PNG as `iCCP`, `eXIf` and `pHYs`, JPEG as `APP2` `ICC_PROFILE` chunks, `APP1` `Exif` and the JFIF density. A phone JPEG converted to PNG keeps its colour profile; Pillow reads the same profile bytes, EXIF and DPI back. Output without metadata is unchanged. `Metadata::icc_colour_space()` gives the profile's colour space. Part of #8.
- JPEG chroma subsampling: `EncodeOptions::with_subsampling(Subsampling::Y444 | Y422 | Y420)` and `prima convert --subsampling 444|422|420`. The default stays 4:4:4 with the same bytes as before. At q90 on `photo-like.png`, 4:2:0 writes 5997 bytes against 8777 for 4:4:4, within 0.2% of Pillow's size and error at the same settings. Closes #7.
- `primateria-format-msgpack`: MessagePack, one value of any type but extensions; map keys must be strings. Encodes integers and lengths in their smallest form and every float as `float 64`.
- `primateria-format-cbor`: CBOR (RFC 8949), one data item, definite or indefinite length, half, single and double floats; tag 0 is a datetime and the self-describe tag 55799 is skipped. Encodes shortest-form heads and definite lengths, and a full RFC 3339 datetime as tag 0. Decoding passes the RFC's appendix A examples that `Value` can hold.
- JSON Lines (`jsonl`, alias `ndjson`) in `primateria-format-json`: `JsonlDecoder` reads one JSON value per line into a list, `JsonlEncoder` writes one list item per line.
- `Value::Bytes` for binary data from MessagePack and CBOR. The text encoders refuse it with `WouldLoseData`.
- `FormatId::Jsonl`, `Msgpack` and `Cbor`, registered by default in `primateria`, `primateria-cli` and `primateria-wasm` (features `jsonl`, `msgpack`, `cbor`) after the other data formats, each with a `cargo-fuzz` target. The corpus gains a UTF-16 Excel export, a JSON Lines log, a MessagePack and a CBOR file.
- `primateria_core::text::decode_text` and `decode_text_head`: UTF-8, or UTF-16 with a BOM, as `str`.
- MP3 encoding in `primateria-format-mp3` (`Mp3Encoder`): MPEG-1 Layer III at 32, 44.1 and 48 kHz, mono or stereo, constant bitrate from 32 to 320 kbit/s (default 192). An `Info` frame with a LAME tag carries the encoder delay and padding, so ffmpeg and Primateria decode exactly the input's sample count. There is no psychoacoustic model: long blocks only, one quantizer step per frame, no scalefactors, M/S or bit reservoir. On the 60 s benchmark music, decoded by ffmpeg, the SNR is 38.2, 42.0 and 49.6 dB at 128, 192 and 320 kbit/s, against 25.4, 30.2 and 49.4 dB for LAME. SNR rewards white noise, though, and LAME shapes its noise to what the ear misses, so this does not mean it sounds better. Other sample rates and more than 2 channels are `WouldLoseData`.
- `EncodeOptions::with_bitrate`/`bitrate` (kbit/s), and `--bitrate` in `primateria-cli`.
- A fourth class, `Class::Document`, with `Object::Document` holding a `Document`: blocks (paragraph, heading, thematic break, quote, list, code) and inlines (text, code, emphasis, strong, link, image, soft and hard breaks). New `FormatId::Markdown` (`markdown`, `md`) and `FormatId::Html` (`html`, `htm`). `max_data_depth` also bounds document nesting.
- `primateria-format-markdown`: CommonMark 0.31.2 decoding after commonmark.js. 580 of the 652 spec examples pass, which is every example without raw HTML; raw HTML is not recognized, so it stays text. The spec examples are vendored in `formats/markdown/tests/spec/` (CC BY-SA 4.0). Its probe answers `Weak` for any UTF-8 text, and Markdown is registered last.
- `primateria-format-html`: encodes a `Document` as an HTML5 page whose body matches the CommonMark reference renderer byte for byte. Text is always escaped; `javascript:`, `vbscript:`, `file:` and non-image `data:` URLs become empty, as in cmark's safe mode.
- Markdown and HTML are registered by default in `primateria`, `primateria-cli` and `primateria-wasm` (features `markdown`, `html`), and Markdown has a `cargo-fuzz` target.
- `compare/`: measures Primateria against popular libraries (speed, conformance suites, hostile inputs, footprint), by hand and outside the workspace. Results and method: `docs/benchmarks.md`.
- `primateria-format-ico`: ICO and CUR. Decoding picks the best entry (largest area, then bit depth); PNG entries go through the PNG decoder, DIB entries are read at 1/4/8/24/32 bpp with the AND mask, which a 32-bpp entry may leave out when its alpha channel carries alpha. Encoding writes one 32-bpp DIB entry up to 256x256, else `UnsupportedFeature`. The format name is `ico`: `.cur` files decode, but `cur` is not a target.
- `primateria-format-pnm`: PBM, PGM, PPM and PAM. Decodes P1–P7 with maxval up to 65535, scaled to 8 bits with rounding. Encodes P5/P6 when the image is opaque and P7 (PAM) when alpha isn't all 255. Names: `pnm`, `pbm`, `pgm`, `ppm`, `pam`.
- `primateria-format-qoi`: spec-exact QOI decode and encode. The encoder's output is byte-identical to ffmpeg's on the test fixtures.
- `primateria-format-tga`: decodes image types 1/2/3/9/10/11 in all four origins, 15/16/24/32-bit, colour maps, alpha from the descriptor bits and the TGA 2.0 extension area. Encodes uncompressed, top-left origin, with a TGA 2.0 footer. TGA has no magic number, so its probe answers `Weak` without the footer and TGA is registered last.
- The four new formats are registered by default in `primateria`, `primateria-cli` and `primateria-wasm` (features `ico`, `pnm`, `qoi`, `tga`), and each has a `cargo-fuzz` target.
- PNG decoding: bit depths 1/2/4/8/16 for every colour type, `tRNS` (16-bit keys included) and Adam7 interlace. 16-bit samples are reduced to 8 bits, since the IR is 8-bit. The first `eXIf` chunk fills `meta.exif`.
- JPEG decoding: progressive (`SOF2`) with spectral selection and successive approximation, non-interleaved sequential scans, `SOF1`, and restart intervals in every scan type. More than 500 progressive scans is `LimitExceeded("scans")`. EXIF is read from `APP1`.
- JPEG encoding: quality 1–100 (default 90); alpha is composited onto a background colour (default white) before encoding.
- TIFF decoding: the horizontal predictor, tiles, 16-bit samples, `PlanarConfiguration` 2 and YCbCr with subsampling.
- WebP decoding: lossy `VP8` key frames, byte-identical to `image` (image-webp) on 13 libwebp fixtures and on a 3840x2160 file; the `VP8X` extended container with `ALPH`; the `EXIF` chunk. Animated WebP is `UnsupportedFeature("webp: animation")`.
- BMP decoding: `BI_JPEG` and `BI_PNG` payloads are decoded through the registry (nested decode).
- EXIF orientation: `Metadata.orientation`, `primateria_core::exif::orientation` and `apply_orientation`. The JPEG, PNG, WebP and TIFF decoders fill it.
- `Confidence` (`No`, `Weak`, `Certain`) for probes.
- `DecodeContext` with `limits()` and `decode_nested(id, bytes)`, limited to two nesting levels (`LimitExceeded("nesting")`).
- `ImageBuffer::to_format` converts between pixel formats.
- `EncodeOptions::with_quality`/`quality`, `with_background`/`background` and `validate`; new `Error::InvalidOption`.
- `Registry::convert_with(input, to, limits, opts)` and `Registry::decode(input, limits)`.
- `FormatId::Ico`, `Pnm`, `Qoi` and `Tga`; `FormatId::from_name` also accepts `pbm`, `pgm`, `ppm` and `pam`.
- `primateria` re-exports `Confidence`, `DecodeContext`, `apply_orientation` and `exif`.
- `primateria-cli`: `prima convert <in> <out> [--to <fmt>] [--quality <1-100>] [--background <RRGGBB>]`. Invalid values exit 2.
- `primateria-wasm`: `convert(input, to, quality?, background?)`. Quality is validated as a JS number (whole, 1–100); invalid options throw with the error code `invalid_option`.
- A synthetic real-world corpus: `tests/corpus/generate.sh` writes 43 image files from ffmpeg's `testsrc2` across all ten image formats, and all 43 convert (`cargo test -p primateria --test corpus -- --nocapture`).
- `.gitattributes` keeps fixture and corpus bytes and the LF line endings of `.sh` files intact.
- Audio and data classes next to images. `Object::Audio(Audio)` holds an `AudioBuffer` (`sample_rate`, `channels`, interleaved `Samples`: `U8`, `I16`, `I24`, `I32` or `F32`, in WAV channel order) and an empty `AudioMeta`; `AudioBuffer::new` rejects a zero rate or channel count, a partial frame and 24-bit values out of range. `Object::Data(Value)` holds `Null`, `Bool`, `Int(i64)`, `Float(f64)`, `String`, `DateTime` (RFC 3339 text), `Array` or `Map` (pairs in source order).
- `Class` (`Image`, `Audio`, `Data`), `FormatId::class()`, `Object::class()`, `Object::as_audio`/`as_data`, and `Object::image()`/`audio()`/`data()`, which return `ClassMismatch` for an object of another class.
- `FormatId::Wav`, `Aiff`, `Flac`, `Mp3`, `Vorbis`, `Json`, `Yaml`, `Toml`, `Csv` and `Xml`; `FormatId::from_name` also accepts `aif`, `aifc`, `ogg`, `oga` and `yml`.
- `Error::ClassMismatch { from, to }` (`cannot convert image to audio`), returned before decoding when the target is of another class, and `Error::WouldLoseData` (`conversion would lose data: ...`) for a value the target can't hold, such as JSON `null` into TOML, nested values into CSV or float audio into FLAC.
- `Limits::max_audio_samples` (2^28 samples across all channels), `max_data_depth` (128) and `max_data_nodes` (2^24), with `check_audio_samples`, `check_data_depth` and `check_data_nodes`.
- `Registry::detect(input, hint)`: a `Certain` probe wins, else the hint if its probe answers at least `Weak`, else the first `Weak`. `Registry::decode_from` and `convert_from` take the source format instead of probing.
- `primateria-format-wav`: decodes PCM 8/16/24/32-bit and 32-bit float WAV, plain or `WAVE_FORMAT_EXTENSIBLE`; 64-bit float, RF64/BW64, A-law, mu-law and ADPCM are `UnsupportedFeature`. Encodes every `Samples` variant, byte-identical to `ffmpeg -bitexact`.
- `primateria-format-aiff`: decodes AIFF and AIFF-C (`NONE`, `sowt`, `fl32`/`FL32`), integer PCM of 1–32 bits; a fractional sample rate and other compression types are `UnsupportedFeature`. Encodes integers as AIFF and `F32` as AIFF-C `fl32`, byte-identical to `ffmpeg -bitexact` for one or two channels.
- `primateria-format-flac`: decodes native FLAC, every subframe type, the four stereo modes and 4–32 bits, with both CRCs checked (not the MD5). Encodes `U8`/`I16`/`I24`/`I32` in 4096-sample blocks with fixed predictors 0–4, Rice partitions and the best stereo mode; ffmpeg 6.0 decodes the output bit-exact, checked by hand. `F32` is `WouldLoseData("flac: float samples")`.
- `primateria-format-mp3`: decodes MPEG-1, 2 and 2.5 Layer III, CBR and VBR, ID3v1/ID3v2 skipped, with the LAME/Xing gapless trim as ffmpeg 6.0 applies it; 13 ffmpeg fixtures match ffmpeg's sample count at 96–104 dB SNR. A damaged frame becomes silence of the same length. Layer I/II, free-format bitrate and a sample rate or channel count change are `UnsupportedFeature`. Output is `I16`; decode only.
- `primateria-format-vorbis`: decodes Vorbis I in Ogg with floor 1 and residues 0–2, channels reordered to WAV order, and the end trim from the last granule as ffmpeg 6.0 applies it; 8 fixtures match ffmpeg's sample count within 1 LSB. Floor 0 and chained streams are `UnsupportedFeature`. Output is `I16`; decode only.
- `primateria-format-json`: a strict RFC 8259 decoder; an integer outside i64 or a number that overflows `f64` is `WouldLoseData`. Encoding is byte-identical to Python's `json.dumps(indent=2, ensure_ascii=False)` plus a final newline; NaN and infinity are `WouldLoseData`.
- `primateria-format-yaml`: a safe YAML 1.2 subset, one document of block and flow collections, every scalar style, comments, and anchors and aliases expanded under the node limit, read by the core schema. Tags, complex keys, multiple documents and directives are `UnsupportedFeature`. Encodes block style with a 2-space indent.
- `primateria-format-toml`: TOML 1.0 with its table redefinition rules; datetimes become `Value::DateTime`. The encoder keeps key order; a top level other than a map, and `null`, are `WouldLoseData`.
- `primateria-format-csv`: RFC 4180 with a header row, the delimiter (`,` `;` or tab) detected from the header, every value a `String`. Encodes like Python's `csv.writer` with `,` and CRLF; rows must be flat maps with the same keys, else `WouldLoseData`.
- `primateria-format-xml`: well-formed XML 1.0 in UTF-8, mapped to `Value` by the Primateria XML convention (`@name` attributes, `#text`, repeated elements as arrays) and back; any `DOCTYPE` is `UnsupportedFeature`, so there are no external entities.
- The ten are registered by default in `primateria`, `primateria-cli` and `primateria-wasm` (features `wav`, `aiff`, `flac`, `mp3`, `vorbis`, `json`, `yaml`, `toml`, `csv`, `xml`), after the images: WAV, AIFF, FLAC, MP3, Ogg Vorbis, then JSON, XML, TOML, CSV and YAML, the most permissive probe, last. Each has a `cargo-fuzz` target.
- `primateria-cli`: `convert --from <format>` forces the source format; without it, the input file's extension is the hint for `convert` and `probe`. An unknown `--from` exits 2.
- `primateria-wasm`: `convert` takes an optional `from` that forces the source format; new error codes `class_mismatch` and `would_lose_data`.
- The corpus gains 13 audio files from ffmpeg's `sine` source, 6 handwritten data files, and 5 files in `tests/corpus/unsupported/` that must stay `UnsupportedFeature`. Each file converts to every format of its own class, and the output decodes again: `corpus: 62/67 files convert (92%)`.
- 1380 tests pass with `cargo test --workspace`.

### Changed

- **Breaking:** renamed from Midas: crates `midas*` are `primateria*`, the facade crate is `primateria`, the CLI binary is `prima`, the WASM error codes start with `primateria:` instead of `midas:`, the MP3 encoder's LAME tag says `LAMEPrima`, and the FLAC dump variable is `PRIMATERIA_FLAC_DUMP`. Every crate is at `0.1.0`.
- **Breaking:** `Probe`, `Decoder` and `Encoder` require `Send + Sync`, so a `Registry` can be shared across threads. Every format in the workspace already met the bound; an outside codec that holds an `Rc` or a `Cell` no longer compiles.
- Every public item of `primateria-core` is documented, and `missing_docs` warns about new ones in `primateria-core` and `primateria`. The facade's crate docs open with an example (JSON to YAML, a refused class change, pixels to PNG to BMP) that runs as a doctest.
- Packaging for crates.io: every published crate carries `LICENSE-MIT` and `LICENSE-APACHE`, a `repository` link, keywords and categories, and a description of what it decodes and encodes. The markdown crate's package leaves out the CommonMark spec (CC BY-SA) and the test that reads it.
- `BmpEncoder` writes 0 pixels per metre ("not given") instead of a fixed 72 dpi when the image has no DPI, since decoders now read that field as real DPI.
- `docs/benchmarks.md` and the README's comparison come from a new `compare/run.sh` run. Against the popular Rust crates, Primateria now decodes data 1.51× as fast, audio 1.07× and images 0.70×, from 0.84×, 0.76× and 0.35×. That run was on a machine in use, and `docs/benchmarks.md` says how much code that did not change moved.
- CI builds `primateria-wasm` for `wasm32-unknown-unknown`, which the README promises.
- **Breaking:** `Value<'a>` and `Object<'a>`: strings, datetimes and map keys are `Cow<'a, str>` and may borrow from the decoder's input. `Decoder::decode<'a>(&self, input: &'a [u8], ctx) -> Result<Object<'a>>`, and `Registry::decode`, `decode_from` and `DecodeContext::decode_nested` return an object tied to their input; `Value::into_owned` and `Object::into_owned` free one from it.
- Faster decoding of CSV (−68%) and XML (−25–30%), with identical output (median on records-50k, master and branch alternated on one machine): their keys and text borrow from the input instead of being copied. UTF-16 input, XML with CR line ends, XML attribute names (`@name`) and text rewritten by quotes, references or attribute whitespace are still copied. JSON, YAML, TOML, MessagePack and CBOR still copy every string.
- Faster XML decoding again (−30% on records-50k on top of the borrowed values, −48% in all), with identical output. The parser dispatches on the next byte instead of trying each token in turn, reads ASCII names a byte at a time, checks the `Char` production on bytes, and builds each element's map in a reused buffer, then moves it into one of the exact size: 70k reallocations become 15.
- CSV, JSON, YAML and XML read UTF-16 with a BOM, which was `UnsupportedFeature`. TOML stays UTF-8 only, as its spec says.
- Faster decoding of PNM, TGA, BMP and QOI, now about as fast as `image` (0.8–1.6×, from 0.07–0.75×). PNM copies maxval-255 samples instead of dividing each one; TGA reserves its RLE buffer and swaps blue and red in place, and peaks at the output size instead of 2.8×; 24-bit BMP converts a row at a time; QOI matches each op as a slice pattern with a constant channel count.
- Faster decoding again of JPEG (−13–30%), PNG (−20–27%) and Vorbis (−21%), with identical output (median per file, master and branch alternated on one machine). JPEG resolves Huffman codes up to 9 bits with one lookup over a 64-bit bit buffer; Vorbis looks up 8 codeword bits at once and computes each codebook's VQ vectors once per setup (at most 1M values; past that, per lookup); PNG uses a branchless Paeth predictor, inflates once into a buffer of the final size and checks chunk CRCs 8 bytes at a time.
- Faster decoding of JPEG (−39–60%), PNG (−27–37%), FLAC (−47%), MP3 (−33%), Vorbis (−37%) and XML (−32–40%), with identical output. JPEG converts colour a row at a time and reads the chroma once per subsampled pixel pair; PNG converts pixels a row at a time and unfilters with a constant bytes-per-pixel stride; FLAC reads Rice codes from a 64-bit word, keeps channels in `i32` below 32 bits and interleaves stereo with `zip`; MP3 and Vorbis convert samples to `i16` without calling `roundf`; XML groups each closed child straight into its parent and looks up attribute and child names linearly among the first 16.
- **Breaking:** `Probe::probe(&self, input: &[u8]) -> Confidence` sees the whole input; it used to get the first 16 bytes and return `Option<FormatId>`. `Registry::probe` picks the highest confidence, and the first registered probe wins a tie.
- **Breaking:** `Decoder::decode(&self, input, ctx: &DecodeContext)` replaces `decode(&self, input, limits: &Limits)`. Read the limits with `ctx.limits()`; build a context with `DecodeContext::new(&limits)` to call a decoder on its own.
- **Breaking:** `Object`, `PixelFormat`, `ColorSpace`, `Metadata`, `FormatId` and `Error` are `#[non_exhaustive]`. Matches outside `primateria-core` need a wildcard arm, `Metadata` can no longer be built with a struct literal, and `FormatId::ALL` is a `&'static [FormatId]` slice.
- **Breaking:** `Object` has the new variants `Audio` and `Data`, so an `Object` is no longer always an image.
- **Breaking:** `Limits` has the new public fields `max_audio_samples`, `max_data_depth` and `max_data_nodes`; a struct literal must set them or end in `..Limits::default()`. The default `max_input_bytes` rises from 64 MiB to 512 MiB, about 45 minutes of CD-quality WAV; image memory stays bounded by the unchanged pixel limits.
- **Breaking:** `Error` has the new variants `ClassMismatch` and `WouldLoseData`. Every image encoder but TIFF's returns `ClassMismatch` for an object of another class, where it returned `UnsupportedFormat`.
- **Breaking:** `primateria-wasm`'s `convert` is `convert(input, to, quality, background, from)`; JS callers may leave `from` undefined.
- **Breaking:** `prima formats` prints `<name>\t<class>` per line instead of the name alone.
- `Registry::convert`, `convert_with` and `convert_with_limits` check the class before decoding and turn only images upright; audio and data pass through. `Registry::probe(input)` is `detect(input, None)`.
- `Registry::convert`, `convert_with_limits` and `convert_with` turn images upright per their EXIF orientation before encoding. `Registry::decode` and direct decoder calls keep the stored pixels.
- TIFF honours the `Orientation` tag instead of rejecting values other than 1.
- Every encoder accepts every `PixelFormat`: PNG, JPEG and BMP no longer return `UnsupportedFeature` for input other than `Rgba8`, and TIFF writes gray as RGB(A).
- `primateria-cli` uses the `primateria` facade registry; its format features forward to the facade's.
- PNG encoding writes the smallest colour type that holds the pixels exactly (gray, gray + alpha, RGB or RGBA) instead of always RGBA, and gives each row the filter libpng's heuristic picks (smallest sum of absolute signed bytes) instead of filter 0. Re-encoding a decoded photo, still at zlib level 6: 768x512 `kodim23` goes from 813,762 to 578,392 bytes and a 3072x2048 photo from 11,259,629 to 4,716,239, within 1.5% of Pillow. Encoding takes about 2.5x as long, mostly in DEFLATE.

### Fixed

- WebP: lossless files written by libwebp decode. A prefix code's optional `max_symbol` now bounds the code-length tokens read, as libwebp writes it, instead of the symbols they cover; before, such files failed with `incomplete huffman code` or `code length run overflows alphabet`.
- TIFF: the LZW decoder emitted KwKwK strings (a code equal to the next free code) with their last byte first. 1.0 returned wrong pixels, without an error, for LZW streams that use that case, as ffmpeg's writer does: on a 3840x2160 ffmpeg LZW RGB TIFF, 4,899,830 of its 24,883,200 bytes came out wrong.
- JPEG: single-component frames with sampling factors other than 1x1 are decoded over the component's own block grid.

## Midas 1.0.0 (not published) - 2026-12-08

### Added

- `primateria-core`: `Object::Image` IR, `ImageBuffer`/`PixelFormat`/`ColorSpace`/`Metadata`, `Probe`/`Decoder`/`Encoder` traits, `Registry` pipeline, `Limits` (64 MiB input, 16 384 px per axis, 64 Mi pixels) checked before allocation.
- Six codecs with their own readers and writers: `primateria-format-png`, `-webp` (VP8L), `-jpeg` (baseline), `-bmp`, `-gif` (first frame), `-tiff` (baseline strips).
- `primateria`: facade re-exporting `primateria-core` plus `registry()`, all six formats on by default.
- `primateria-cli`: `prima convert|probe|formats|help`, exit codes 0/1/2.
- `primateria-wasm`: `wasm-bindgen` `convert`, `probe`, `formats`.
- Criterion throughput benchmarks (`benches/`) and a `cargo-fuzz` harness per codec (`fuzz/`).
- Differential test oracles validate every encoder/decoder against the `image` crate; 645 `#[test]` cases.

### Changed

- First stable release: all crates are `1.0.0`. The public API is unchanged from `0.1.0`.
