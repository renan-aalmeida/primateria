# Changelog

All notable changes to this project are documented in this file. The format is based on Keep a Changelog and this project adheres to Semantic Versioning.

## [Unreleased]

The crates are not published on crates.io, so these changes keep version `1.0.0`. Breaking API changes are marked **Breaking** under Changed.

### Added

- `midas-format-ico`: ICO and CUR. Decoding picks the best entry (largest area, then bit depth); PNG entries go through the PNG decoder, DIB entries are read at 1/4/8/24/32 bpp with the AND mask, which a 32-bpp entry may leave out when its alpha channel carries alpha. Encoding writes one 32-bpp DIB entry up to 256x256, else `UnsupportedFeature`. The format name is `ico`: `.cur` files decode, but `cur` is not a target.
- `midas-format-pnm`: PBM, PGM, PPM and PAM. Decodes P1–P7 with maxval up to 65535, scaled to 8 bits with rounding. Encodes P5/P6 when the image is opaque and P7 (PAM) when alpha isn't all 255. Names: `pnm`, `pbm`, `pgm`, `ppm`, `pam`.
- `midas-format-qoi`: spec-exact QOI decode and encode. The encoder's output is byte-identical to ffmpeg's on the test fixtures.
- `midas-format-tga`: decodes image types 1/2/3/9/10/11 in all four origins, 15/16/24/32-bit, colour maps, alpha from the descriptor bits and the TGA 2.0 extension area. Encodes uncompressed, top-left origin, with a TGA 2.0 footer. TGA has no magic number, so its probe answers `Weak` without the footer and TGA is registered last.
- The four new formats are registered by default in `midas`, `midas-cli` and `midas-wasm` (features `ico`, `pnm`, `qoi`, `tga`), and each has a `cargo-fuzz` target.
- PNG decoding: bit depths 1/2/4/8/16 for every colour type, `tRNS` (16-bit keys included) and Adam7 interlace. 16-bit samples are reduced to 8 bits, since the IR is 8-bit. The first `eXIf` chunk fills `meta.exif`.
- JPEG decoding: progressive (`SOF2`) with spectral selection and successive approximation, non-interleaved sequential scans, `SOF1`, and restart intervals in every scan type. More than 500 progressive scans is `LimitExceeded("scans")`. EXIF is read from `APP1`.
- JPEG encoding: quality 1–100 (default 90); alpha is composited onto a background colour (default white) before encoding.
- TIFF decoding: the horizontal predictor, tiles, 16-bit samples, `PlanarConfiguration` 2 and YCbCr with subsampling.
- WebP decoding: lossy `VP8` key frames, byte-identical to `image` (image-webp) on 13 libwebp fixtures and on a 3840x2160 file; the `VP8X` extended container with `ALPH`; the `EXIF` chunk. Animated WebP is `UnsupportedFeature("webp: animation")`.
- BMP decoding: `BI_JPEG` and `BI_PNG` payloads are decoded through the registry (nested decode).
- EXIF orientation: `Metadata.orientation`, `midas_core::exif::orientation` and `apply_orientation`. The JPEG, PNG, WebP and TIFF decoders fill it.
- `Confidence` (`No`, `Weak`, `Certain`) for probes.
- `DecodeContext` with `limits()` and `decode_nested(id, bytes)`, limited to two nesting levels (`LimitExceeded("nesting")`).
- `ImageBuffer::to_format` converts between pixel formats.
- `EncodeOptions::with_quality`/`quality`, `with_background`/`background` and `validate`; new `Error::InvalidOption`.
- `Registry::convert_with(input, to, limits, opts)` and `Registry::decode(input, limits)`.
- `FormatId::Ico`, `Pnm`, `Qoi` and `Tga`; `FormatId::from_name` also accepts `pbm`, `pgm`, `ppm` and `pam`.
- `midas` re-exports `Confidence`, `DecodeContext`, `apply_orientation` and `exif`.
- `midas-cli`: `midas convert <in> <out> [--to <fmt>] [--quality <1-100>] [--background <RRGGBB>]`. Invalid values exit 2.
- `midas-wasm`: `convert(input, to, quality?, background?)`. Quality is validated as a JS number (whole, 1–100); invalid options throw with the error code `invalid_option`.
- A synthetic real-world corpus: `tests/corpus/generate.sh` writes 43 files from ffmpeg's `testsrc2` across all ten formats, and all 43 convert (`cargo test -p midas --test corpus -- --nocapture`).
- `.gitattributes` keeps fixture and corpus bytes and the LF line endings of `.sh` files intact.
- 1048 tests pass with `cargo test --workspace`.

### Changed

- **Breaking:** `Probe::probe(&self, input: &[u8]) -> Confidence` sees the whole input; it used to get the first 16 bytes and return `Option<FormatId>`. `Registry::probe` picks the highest confidence, and the first registered probe wins a tie.
- **Breaking:** `Decoder::decode(&self, input, ctx: &DecodeContext)` replaces `decode(&self, input, limits: &Limits)`. Read the limits with `ctx.limits()`; build a context with `DecodeContext::new(&limits)` to call a decoder on its own.
- **Breaking:** `Object`, `PixelFormat`, `ColorSpace`, `Metadata`, `FormatId` and `Error` are `#[non_exhaustive]`. Matches outside `midas-core` need a wildcard arm, `Metadata` can no longer be built with a struct literal, and `FormatId::ALL` is a `&'static [FormatId]` slice.
- `Registry::convert`, `convert_with_limits` and `convert_with` turn images upright per their EXIF orientation before encoding. `Registry::decode` and direct decoder calls keep the stored pixels.
- TIFF honours the `Orientation` tag instead of rejecting values other than 1.
- Every encoder accepts every `PixelFormat`: PNG, JPEG and BMP no longer return `UnsupportedFeature` for input other than `Rgba8`, and TIFF writes gray as RGB(A).
- `midas-cli` uses the `midas` facade registry; its format features forward to the facade's.

### Fixed

- TIFF: the LZW decoder emitted KwKwK strings (a code equal to the next free code) with their last byte first. 1.0 returned wrong pixels, without an error, for LZW streams that use that case, as ffmpeg's writer does: on a 3840x2160 ffmpeg LZW RGB TIFF, 4,899,830 of its 24,883,200 bytes came out wrong.
- JPEG: single-component frames with sampling factors other than 1x1 are decoded over the component's own block grid.

## [1.0.0] - 2026-12-08

### Added

- `midas-core`: `Object::Image` IR, `ImageBuffer`/`PixelFormat`/`ColorSpace`/`Metadata`, `Probe`/`Decoder`/`Encoder` traits, `Registry` pipeline, `Limits` (64 MiB input, 16 384 px per axis, 64 Mi pixels) checked before allocation.
- Six codecs with their own readers and writers: `midas-format-png`, `-webp` (VP8L), `-jpeg` (baseline), `-bmp`, `-gif` (first frame), `-tiff` (baseline strips).
- `midas`: facade re-exporting `midas-core` plus `registry()`, all six formats on by default.
- `midas-cli`: `midas convert|probe|formats|help`, exit codes 0/1/2.
- `midas-wasm`: `wasm-bindgen` `convert`, `probe`, `formats`.
- Criterion throughput benchmarks (`benches/`) and a `cargo-fuzz` harness per codec (`fuzz/`).
- Differential test oracles validate every encoder/decoder against the `image` crate; 645 `#[test]` cases.

### Changed

- First stable release: all crates are `1.0.0`. The public API is unchanged from `0.1.0`.
