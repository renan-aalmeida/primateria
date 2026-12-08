# Changelog

All notable changes to this project are documented in this file. The format is based on Keep a Changelog and this project adheres to Semantic Versioning.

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
