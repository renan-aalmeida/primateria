# Benchmarks: Midas against the libraries people already use

Midas writes its own readers and writers instead of wrapping existing ones. This page measures what that costs and what it buys, against the popular Rust crate for each format and, where one exists, the C library through Python. Every number here comes from [`compare/`](../compare/README.md) and can be reproduced with `compare/run.sh`.

A ratio is **Midas's speed ÷ the other library's speed**: above 1 Midas is faster, below 1 it is slower. 0.35× means Midas runs at about a third of the other library's speed.

## The short answer

- **Faster? Mostly not.** The popular Rust crates decode images about 3× faster (JPEG 6–8×), decode FLAC, MP3 and Vorbis about 3× faster, and read CSV and XML 3–4.5× faster. Midas is faster at WAV and AIFF, at writing uncompressed images (BMP, TGA, TIFF), at YAML (2–4× `serde_yaml`) and at TOML.
- **More reliable? As reliable, stricter, not more.** On 6948 hostile inputs no library panicked, hung, ran out of memory or crashed, Midas included. Midas passes all of toml-test 1.0 and PngSuite, 316 of 318 JSONTestSuite cases (it refuses duplicate keys on purpose) and fewer yaml-test-suite cases than `serde_yaml`, because it leaves out YAML tags, directives, complex keys and multiple documents.
- **Smaller and safer to embed? Yes.** Midas needs 3 runtime crates, none with `unsafe` code. The 10 libraries it was compared with pull 82 crates, 43 of them with `unsafe` code. The CLI with all 20 formats is 1.1 MB, the WASM module 0.95 MB.

## How it was measured

- **Machine:** Intel i3-7100 (2 cores, 4 threads, 3.9 GHz), Windows 10, Rust 1.100.1, release builds. Absolute speeds depend on the machine; the ratios are what to read.
- **Libraries:** `image` 0.25.10 (without `rayon`, so one thread like Midas), `symphonia` 0.6.1, `hound` 3.5.1, `flacenc` 0.5.1, `serde_json` 1.0.157, `serde_yaml` 0.9.34, `toml` 1.2.3, `csv` 1.4.0, `quick-xml` 0.42.0 and `roxmltree` 0.21.3. C references through Python 3.13.9: Pillow 13.0.0, libsndfile 1.2.2 (soundfile 0.14.0), CPython's `json` and `csv` modules, expat (`xml.etree`) and libyaml (PyYAML 6.0.4).
- **Inputs:** three Kodak photos (768×512) and kodim23 scaled to 3072×2048 ("large"), each made into every image format with ffmpeg; 60 s of synthetic stereo music at 44.1 kHz in WAV, AIFF, FLAC, MP3 (192 kbit/s) and Ogg Vorbis (q5); 1 000 and 50 000 seeded records (0.15 and 7–9 MB) in JSON, YAML, TOML, CSV and XML.
- **Same work:** same input bytes, one thread, decoded into memory and encoded back. Before timing, each case checks that both libraries produce the same pixels, samples or values; the difference goes in the row's note. Where the libraries do different work, the note says so (for example JPEG chroma subsampling or PNG compression level).
- **Timing:** 10 passes in two runs of `run.sh`. Each pass runs every Rust crate and every C reference, a case for 0.6 s and at least 3 times; a case slower than 1 s gets 1 run. A cell is the median across passes.
- **Stability:** the two runs agree within 5% on 116 of 156 ratios and within 23% on all of them; the averages per class and operation agree within 6%. Three ratios fell on different sides of 1 in the two runs, all between 0.89× and 1.05×: read those as a tie.

**What this does not cover:** one machine; single-threaded work only (Pillow, libvips and libjpeg-turbo can use more threads in real use); synthetic audio and data; libjpeg-turbo, libvips and ffmpeg called directly. The data numbers against Python include building Python objects, so they compare Midas with what a Python program gets, not with raw C.

## Speed

Against the fastest popular Rust crate for each case. The average is a geometric mean.

| Class | Op | Average | Range | Midas faster at | Midas slower at |
|---|---|---:|---|---|---|
| Image | decode | 0.35× | 0.07–0.93× | nothing | JPEG 0.13–0.18×, PNG 0.26–0.38×, WebP lossless 0.29–0.34×, PNM 0.07–0.10×; lossy WebP is closest (0.72–0.93×) |
| Image | encode | 0.50× | 0.04–6.0× | BMP 1.3–1.5×, TGA 4.4–6.0× (`image` writes RLE), TIFF 0.77–2.1× | WebP 0.04–0.06×, PNG 0.06–0.08×, PNM 0.17–0.21× |
| Audio | decode | 0.76× | 0.31–4.1× | WAV 4.1×, AIFF 1.4× (`symphonia`) | FLAC 0.39×, MP3 0.37×, Vorbis 0.31× |
| Audio | encode | 1.37× | 0.74–2.5× | WAV 2.5× (`hound`) | FLAC 0.74× (`flacenc`) |
| Data | decode | 0.84× | 0.22–4.1× | YAML 4.0–4.1×, TOML 1.2×, JSON 1.1–1.2× | CSV 0.32×, XML 0.22–0.26× (`roxmltree` borrows text from the input) |
| Data | encode | 0.83× without the `toml` outlier, 1.49× with it | 0.25–286× | YAML 2.0×, TOML 4.3×; the `toml` crate's writer takes 15 s on the 7.8 MB file (286×) | JSON 0.28–0.43×, CSV 0.25–0.33×; XML is a tie |

Against C libraries through Python:

| Class | Op | Average | Range | Note |
|---|---|---:|---|---|
| Image | decode | 0.35× | 0.12–0.82× | Pillow; JPEG (libjpeg-turbo) 0.12–0.16× |
| Image | encode | 1.42× | 0.08–7.9× | Pillow; JPEG 0.08× (libjpeg-turbo, 4:2:0 against Midas's 4:4:4); PNG at the same zlib level 0.72–1.06× |
| Audio | decode | 0.43× | 0.31–0.62× | libsndfile |
| Audio | encode | 1.21× | 0.21–4.7× | libsndfile; FLAC 0.21×, WAV 1.8×, AIFF 4.7× |
| Data | decode and encode | – | 0.84–34× | CPython `json` 1.1–1.5×, `csv` 1.1–2.3×, expat 0.84–1.03×; PyYAML with libyaml 23–34×, because PyYAML builds the tree in Python |

### Output size of the lossless encoders

Speed means little if the file is bigger. Bytes written for the same image:

| Encoder | kodim23 (768×512) | large (3072×2048) |
|---|---:|---:|
| PNG: Midas | 813 762 | 11 259 629 |
| PNG: `image` | 598 913 | 5 559 101 |
| PNG: Pillow | 576 661 | 4 649 387 |
| WebP lossless: Midas | 930 378 | 13 881 588 |
| WebP lossless: `image` | 494 004 | 4 365 966 |
| WebP lossless: Pillow (libwebp) | 426 338 | 3 302 744 |
| FLAC, 60 s stereo: Midas | 4 676 503 | |
| FLAC: `flacenc` | 4 384 705 | |
| FLAC: libsndfile | 4 347 409 | |

Midas's PNG is 1.4–2.4× the size of the others: its PNG decoder always produces RGBA, so the re-encoded file carries an alpha channel the photo does not have, and it writes no PNG filters. Its WebP encoder uses no VP8L transforms, so files are 1.9–4.2× bigger. Its FLAC encoder uses fixed predictors only, no LPC, so files are about 7% bigger.

### Peak memory

Peak heap during one call, from a counting allocator (Rust libraries only).

- **Images, Midas uses more:** PNG decode of the large photo 90 MB against 19 MB for `image`, TIFF 78 against 38 MB, JPEG encode 21 against 1.3 MB.
- **Audio, Midas uses less:** WAV, AIFF and MP3 decode 10.6–10.7 MB against 19–20 MB for `symphonia`; FLAC encode 6 against 64 MB for `flacenc`.
- **Data, mixed:** YAML decode of 50 000 records 45 against 309 MB for `serde_yaml`, TOML 79 against 303 MB; CSV 26 against 11 MB for `csv`.

## Reliability

| Suite | Midas | Popular crate |
|---|---:|---:|
| PngSuite | 176 / 176 | `image` 176 / 176 |
| JSONTestSuite | 316 / 318 (2 duplicate-key cases refused by design) | `serde_json` 318 / 318 |
| toml-test 1.0 | 717 / 717 | `toml` 708 / 717 (its 9 wrong accepts are valid TOML 1.1, which it implements) |
| yaml-test-suite | 279 / 402 (89 use features Midas leaves out; 34 wrong) | `serde_yaml` 317 / 402 |

6948 hostile inputs (truncated, byte-flipped and size-field-bombed copies of the corpus, and a 100 000-deep nesting file per data format), each decoded in a child process with a 1 GiB heap cap and a 5 s timeout: **0 panics, timeouts, over-memory or crashes for every library**. The test separates the libraries only by what they accept. Midas checks every PNG chunk's CRC and so rejects all 1008 damaged PNGs, where `image` decodes 50 of them; it rejects 267 of 448 damaged JPEGs, where `image` decodes 350 with missing data filled in.

## Footprint

| | Midas | The 10 libraries it was compared with |
|---|---:|---:|
| Runtime dependencies (no proc-macros) | 3: `adler2`, `miniz_oxide`, `thiserror` | 82 |
| Crates with `unsafe` code (comments not counted) | 0 | 43, with 3941 lines |
| CLI binary, all 20 formats | 1.1 MB | – |
| WASM module (`wasm32-unknown-unknown`, release, no `wasm-opt`) | 0.95 MB | – |

## Where Midas loses, and why

1. **JPEG decode, 6–8× slower:** a scalar integer IDCT per 8×8 block and colour conversion one pixel at a time, with no SIMD.
2. **PNG and WebP encode, 12–25× slower and 1.4–4.2× bigger files:** RGBA output, no PNG filters, no VP8L transforms.
3. **Image decode memory, 2–5× more:** the PNG decoder holds the compressed data, the whole inflated stream and the RGBA output at once. TIFF also peaks at about twice `image`; its cause was not measured.
4. **FLAC, MP3 and Vorbis decode, about 3× slower:** not profiled yet.
5. **CSV and XML decode, 3–4.5× slower:** Midas copies every string into its value tree (`Value::String(String)`); `csv` and `roxmltree` keep slices of the input.

## Reproduce

```bash
compare/fetch.sh    # photos, conformance suites, Python venv
compare/inputs.sh   # inputs made from them
compare/run.sh      # about 40 minutes on an idle 2-core machine; writes compare/results/report.md
```

`compare/README.md` has the rules and the step-by-step commands. The tables below are `results/report.md` from the run described above.

## Full tables

Measured on:

    date: 2026-12-16T00:59Z
    cpu: Intel(R) Core(TM) i3-7100 CPU @ 3.90GHz
    os: MINGW64_NT-10.0-19045 3.4.7-ea781829.x86_64
    rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
    python: 3.13.9 Pillow 13.0.0 soundfile 0.14.0 libsndfile 1.2.2
    system python: 3.13.9 PyYAML 6.0.4 libyaml True
    crates: csv 1.4.0 flacenc 0.5.1 hound 3.5.1 image 0.25.10 quick-xml 0.42.0 roxmltree 0.21.3 serde_json 1.0.157 serde_yaml 0.9.34+deprecated symphonia 0.6.1 toml 1.2.3+spec-1.1.0
    passes: 10 (run.sh twice), each cell the median across passes

### Speed: image

| Format | Op | Input | Midas | Rust crate | Midas ÷ Rust | C via Python | Midas ÷ C | Peak Midas | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| png | decode | kodim01 | 24.2 MP/s | 65.1 MP/s (image) | 0.37× | 36.1 MP/s (c:pillow) | 0.67× | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim01 | 27.5 MP/s | 152.7 MP/s (image) | 0.18× | 174.8 MP/s (c:pillow) | 0.16× | 2.2 MB | 1.4 MB | max diff 13 mean 0.245 |
| webp | decode | kodim01.lossy | 24.7 MP/s | 26.4 MP/s (image) | 0.93× | 31.1 MP/s (c:pillow) | 0.79× | 2.2 MB | 2.0 MB | max diff 0 mean 0.000 |
| webp | decode | kodim01.lossless | 14.2 MP/s | 41.9 MP/s (image) | 0.34× | 28.4 MP/s (c:pillow) | 0.50× | 3.1 MB | 2.8 MB | exact |
| bmp | decode | kodim01 | 134.6 MP/s | 269.8 MP/s (image) | 0.50× | 334.0 MP/s (c:pillow) | 0.40× | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim01 | 49.0 MP/s | 92.5 MP/s (image) | 0.53× | 121.1 MP/s (c:pillow) | 0.40× | 2.6 MB | 2.0 MB | exact |
| tiff | decode | kodim01 | 21.0 MP/s | 40.5 MP/s (image) | 0.52× | 67.1 MP/s (c:pillow) | 0.31× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim01 | 96.1 MP/s | 156.1 MP/s (image) | 0.62× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim01 | 62.2 MP/s | 302.4 MP/s (image) | 0.21× | 302.2 MP/s (c:pillow) | 0.21× | 3.3 MB | 1.2 MB | exact |
| pnm | decode | kodim01 | 106.3 MP/s | 1036.1 MP/s (image) | 0.10× | 539.9 MP/s (c:pillow) | 0.20× | 2.1 MB | 1.2 MB | exact |
| png | decode | kodim05 | 27.4 MP/s | 71.9 MP/s (image) | 0.38× | 44.1 MP/s (c:pillow) | 0.62× | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim05 | 28.2 MP/s | 152.6 MP/s (image) | 0.18× | 175.1 MP/s (c:pillow) | 0.16× | 2.2 MB | 1.4 MB | max diff 32 mean 0.573 |
| webp | decode | kodim05.lossy | 24.7 MP/s | 27.8 MP/s (image) | 0.89× | 30.1 MP/s (c:pillow) | 0.82× | 2.2 MB | 2.0 MB | max diff 0 mean 0.000 |
| webp | decode | kodim05.lossless | 13.9 MP/s | 43.2 MP/s (image) | 0.32× | 27.6 MP/s (c:pillow) | 0.50× | 3.1 MB | 2.9 MB | exact |
| bmp | decode | kodim05 | 135.9 MP/s | 268.4 MP/s (image) | 0.51× | 340.8 MP/s (c:pillow) | 0.40× | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim05 | 48.8 MP/s | 93.1 MP/s (image) | 0.52× | 118.1 MP/s (c:pillow) | 0.41× | 2.6 MB | 2.0 MB | exact |
| tiff | decode | kodim05 | 19.5 MP/s | 36.7 MP/s (image) | 0.53× | 66.7 MP/s (c:pillow) | 0.29× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim05 | 96.0 MP/s | 154.5 MP/s (image) | 0.62× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim05 | 61.9 MP/s | 314.0 MP/s (image) | 0.20× | 312.0 MP/s (c:pillow) | 0.20× | 3.3 MB | 1.2 MB | exact |
| pnm | decode | kodim05 | 105.9 MP/s | 1021.3 MP/s (image) | 0.10× | 537.4 MP/s (c:pillow) | 0.20× | 2.1 MB | 1.2 MB | exact |
| png | decode | kodim23 | 29.5 MP/s | 92.6 MP/s (image) | 0.32× | 51.9 MP/s (c:pillow) | 0.57× | 6.1 MB | 1.5 MB | exact |
| jpeg | decode | kodim23 | 37.1 MP/s | 238.9 MP/s (image) | 0.16× | 249.0 MP/s (c:pillow) | 0.15× | 2.2 MB | 1.4 MB | max diff 38 mean 0.358 |
| webp | decode | kodim23.lossy | 32.2 MP/s | 39.0 MP/s (image) | 0.83× | 43.8 MP/s (c:pillow) | 0.74× | 2.2 MB | 1.8 MB | max diff 0 mean 0.000 |
| webp | decode | kodim23.lossless | 14.7 MP/s | 44.9 MP/s (image) | 0.33× | 30.6 MP/s (c:pillow) | 0.48× | 3.1 MB | 2.9 MB | exact |
| bmp | decode | kodim23 | 135.1 MP/s | 273.7 MP/s (image) | 0.49× | 340.6 MP/s (c:pillow) | 0.40× | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim23 | 63.9 MP/s | 108.4 MP/s (image) | 0.59× | 128.4 MP/s (c:pillow) | 0.50× | 2.4 MB | 2.0 MB | exact |
| tiff | decode | kodim23 | 20.0 MP/s | 37.5 MP/s (image) | 0.53× | 65.3 MP/s (c:pillow) | 0.31× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim23 | 91.4 MP/s | 143.8 MP/s (image) | 0.64× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim23 | 60.8 MP/s | 230.2 MP/s (image) | 0.26× | 233.5 MP/s (c:pillow) | 0.26× | 2.8 MB | 1.2 MB | exact |
| pnm | decode | kodim23 | 106.0 MP/s | 1024.8 MP/s (image) | 0.10× | 537.3 MP/s (c:pillow) | 0.20× | 2.1 MB | 1.2 MB | exact |
| png | decode | large | 30.1 MP/s | 116.1 MP/s (image) | 0.26× | 47.7 MP/s (c:pillow) | 0.63× | 90.0 MB | 19.2 MB | exact |
| jpeg | decode | large | 40.7 MP/s | 308.3 MP/s (image) | 0.13× | 338.3 MP/s (c:pillow) | 0.12× | 34.6 MB | 19.7 MB | max diff 25 mean 0.084 |
| webp | decode | large.lossy | 33.4 MP/s | 46.5 MP/s (image) | 0.72× | 56.5 MP/s (c:pillow) | 0.59× | 34.6 MB | 29.2 MB | max diff 0 mean 0.000 |
| webp | decode | large.lossless | 21.7 MP/s | 74.4 MP/s (image) | 0.29× | 41.8 MP/s (c:pillow) | 0.52× | 50.3 MB | 44.5 MB | exact |
| bmp | decode | large | 135.6 MP/s | 276.1 MP/s (image) | 0.49× | 355.0 MP/s (c:pillow) | 0.38× | 25.2 MB | 18.9 MB | exact |
| gif | decode | large | 66.0 MP/s | 111.0 MP/s (image) | 0.59× | 142.0 MP/s (c:pillow) | 0.47× | 37.8 MB | 31.5 MB | exact |
| tiff | decode | large | 19.4 MP/s | 36.6 MP/s (image) | 0.53× | 70.5 MP/s (c:pillow) | 0.28× | 77.6 MB | 37.8 MB | exact |
| qoi | decode | large | 98.6 MP/s | 161.4 MP/s (image) | 0.61× | – | – | 18.9 MB | 18.9 MB | exact |
| tga | decode | large | 55.2 MP/s | 187.6 MP/s (image) | 0.29× | 205.6 MP/s (c:pillow) | 0.27× | 52.4 MB | 18.9 MB | exact |
| pnm | decode | large | 94.5 MP/s | 1271.9 MP/s (image) | 0.07× | 593.3 MP/s (c:pillow) | 0.16× | 33.6 MB | 18.9 MB | exact |
| png | encode | kodim23 | 7.2 MP/s | 117.2 MP/s (image) | 0.06× | 10.0 MP/s (c:pillow) | 0.72× | 5.6 MB | 2.1 MB | midas: round trip exact / zlib level 6 / no filter / RGBA out; image: round trip exact / fast deflate / adaptive filter; c:pillow: round trip exact / zlib level 6 / adaptive filter |
| jpeg | encode | kodim23 | 24.2 MP/s | 21.7 MP/s (image) | **1.12×** | 294.7 MP/s (c:pillow) | 0.08× | 1.4 MB | 0.2 MB | midas: q90 4:4:4; image: q90 4:2:2; c:pillow: q90 4:2:0 |
| webp | encode | kodim23 | 6.0 MP/s | 100.1 MP/s (image) | 0.06× | 1.3 MP/s (c:pillow) | **4.73×** | 7.1 MB | 2.1 MB | midas: round trip exact / lossless / no transforms; image: round trip exact / lossless; c:pillow: round trip exact / libwebp method 4 |
| bmp | encode | kodim23 | 375.1 MP/s | 298.5 MP/s (image) | **1.26×** | 167.6 MP/s (c:pillow) | **2.24×** | 1.6 MB | 2.1 MB | midas: round trip exact / 32 bpp; image: round trip exact / 24 bpp; c:pillow: round trip exact / 24 bpp |
| tiff | encode | kodim23 | 803.5 MP/s | 1048.3 MP/s (image) | 0.77× | 175.0 MP/s (c:pillow) | **4.59×** | 1.6 MB | 2.0 MB | midas: round trip exact / uncompressed / RGBA; image: round trip exact / uncompressed; c:pillow: round trip exact / uncompressed |
| qoi | encode | kodim23 | 84.9 MP/s | 126.6 MP/s (image) | 0.67× | – | – | 1.6 MB | 2.2 MB | midas: round trip exact; image: round trip exact |
| tga | encode | kodim23 | 324.2 MP/s | 74.3 MP/s (image) | **4.36×** | 192.0 MP/s (c:pillow) | **1.69×** | 2.4 MB | 3.3 MB | midas: round trip exact / uncompressed; image: round trip exact / RLE; c:pillow: round trip exact / uncompressed |
| pnm | encode | kodim23 | 215.8 MP/s | 1020.8 MP/s (image) | 0.21× | 246.3 MP/s (c:pillow) | 0.88× | 2.4 MB | 1.2 MB | midas: round trip exact / P6; image: round trip exact / P7 PAM; c:pillow: round trip exact / P6 |
| png | encode | large | 8.4 MP/s | 106.1 MP/s (image) | 0.08× | 7.9 MP/s (c:pillow) | **1.06×** | 71.5 MB | 18.1 MB | midas: round trip exact / zlib level 6 / no filter / RGBA out; image: round trip exact / fast deflate / adaptive filter; c:pillow: round trip exact / zlib level 6 / adaptive filter |
| jpeg | encode | large | 27.6 MP/s | 28.3 MP/s (image) | 0.97× | 339.1 MP/s (c:pillow) | 0.08× | 20.7 MB | 1.3 MB | midas: q90 4:4:4; image: q90 4:2:2; c:pillow: q90 4:2:0 |
| webp | encode | large | 2.9 MP/s | 76.0 MP/s (image) | 0.04× | 1.2 MP/s (c:pillow) | **2.39×** | 55.8 MB | 33.6 MB | midas: round trip exact / lossless / no transforms; image: round trip exact / lossless; c:pillow: round trip exact / libwebp method 4 |
| bmp | encode | large | 387.5 MP/s | 260.8 MP/s (image) | **1.49×** | 119.4 MP/s (c:pillow) | **3.25×** | 25.2 MB | 33.6 MB | midas: round trip exact / 32 bpp; image: round trip exact / 24 bpp; c:pillow: round trip exact / 24 bpp |
| tiff | encode | large | 864.3 MP/s | 410.3 MP/s (image) | **2.11×** | 109.7 MP/s (c:pillow) | **7.88×** | 25.2 MB | 32.1 MB | midas: round trip exact / uncompressed / RGBA; image: round trip exact / uncompressed; c:pillow: round trip exact / uncompressed |
| qoi | encode | large | 95.9 MP/s | 143.1 MP/s (image) | 0.67× | – | – | 25.2 MB | 32.1 MB | midas: round trip exact; image: round trip exact |
| tga | encode | large | 348.0 MP/s | 57.8 MP/s (image) | **6.02×** | 114.4 MP/s (c:pillow) | **3.04×** | 37.7 MB | 52.4 MB | midas: round trip exact / uncompressed; image: round trip exact / RLE; c:pillow: round trip exact / uncompressed |
| pnm | encode | large | 224.4 MP/s | 1289.9 MP/s (image) | 0.17× | 117.2 MP/s (c:pillow) | **1.91×** | 37.7 MB | 18.9 MB | midas: round trip exact / P6; image: round trip exact / P7 PAM; c:pillow: round trip exact / P6 |

- image decode, Midas ÷ Rust crates: **0.35×** (geometric mean of 40 cases; above 1 Midas is faster)
- image encode, Midas ÷ Rust crates: **0.50×** (geometric mean of 16 cases; above 1 Midas is faster)
- image decode, Midas ÷ C via Python: **0.35×** (geometric mean of 36 cases; above 1 Midas is faster)
- image encode, Midas ÷ C via Python: **1.42×** (geometric mean of 14 cases; above 1 Midas is faster)

### Speed: audio

| Format | Op | Input | Midas | Rust crate | Midas ÷ Rust | C via Python | Midas ÷ C | Peak Midas | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| wav | decode | music | 1137.0 M samples/s | 280.2 M samples/s (symphonia) | **4.06×** | 1828.0 M samples/s (c:libsndfile) | 0.62× | 10.6 MB | 19.0 MB | exact vs symphonia; hound exact vs midas |
| aiff | decode | music | 404.8 M samples/s | 290.3 M samples/s (symphonia) | **1.39×** | 1201.1 M samples/s (c:libsndfile) | 0.34× | 10.6 MB | 19.0 MB | exact vs symphonia; libsndfile exact vs wav |
| flac | decode | music | 44.3 M samples/s | 112.5 M samples/s (symphonia) | 0.39× | 80.9 M samples/s (c:libsndfile) | 0.55× | 19.0 MB | 19.0 MB | exact vs symphonia; libsndfile exact vs wav |
| mp3 | decode | music | 24.0 M samples/s | 64.1 M samples/s (symphonia) | 0.37× | 76.4 M samples/s (c:libsndfile) | 0.31× | 10.7 MB | 19.7 MB | max diff 1 LSB vs symphonia; sample counts match; libsndfile frames 2646000 vs wav 2646000 |
| vorbis | decode | music | 22.1 M samples/s | 70.7 M samples/s (symphonia) | 0.31× | 54.8 M samples/s (c:libsndfile) | 0.40× | 12.2 MB | 15.9 MB | max diff 1 LSB vs symphonia; sample counts match; libsndfile frames 2646000 vs wav 2646000 |
| wav | encode | music | 1684.5 M samples/s | 668.4 M samples/s (hound) | **2.52×** | 932.5 M samples/s (c:libsndfile) | **1.81×** | 10.6 MB | 21.2 MB | midas round trip exact; hound round trip exact; libsndfile round trip exact |
| flac | encode | music | 4.1 M samples/s | 5.6 M samples/s (flacenc) | 0.74× | 20.1 M samples/s (c:libsndfile) | 0.21× | 6.0 MB | 64.1 MB | midas round trip exact; size 4676503 vs flacenc 4384705; flacenc symphonia cannot read it (unexpected end of file); round trip exact with midas; libsndfile round trip exact |
| aiff | encode | music | 897.6 M samples/s | – | – | 189.5 M samples/s (c:libsndfile) | **4.74×** | 10.6 MB | – | midas round trip exact; libsndfile round trip exact |

- audio decode, Midas ÷ Rust crates: **0.76×** (geometric mean of 5 cases; above 1 Midas is faster)
- audio encode, Midas ÷ Rust crates: **1.37×** (geometric mean of 2 cases; above 1 Midas is faster)
- audio decode, Midas ÷ C via Python: **0.43×** (geometric mean of 5 cases; above 1 Midas is faster)
- audio encode, Midas ÷ C via Python: **1.21×** (geometric mean of 3 cases; above 1 Midas is faster)

### Speed: data

| Format | Op | Input | Midas | Rust crate | Midas ÷ Rust | C via Python | Midas ÷ C | Peak Midas | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| json | decode | records-1k | 83.0 MB/s | 75.7 MB/s (serde_json) | **1.10×** | 73.7 MB/s (c:cpython-json) | **1.13×** | 0.9 MB | 1.5 MB | same values; compact: CPython's C encoder only runs without indent |
| json | encode | records-1k | 116.0 MB/s | 410.4 MB/s (serde_json) | 0.28× | 81.2 MB/s (c:cpython-json) | **1.43×** | 0.3 MB | 0.3 MB | both indent 2; round trip same; compact: CPython's C encoder only runs without indent |
| yaml | decode | records-1k | 42.2 MB/s | 10.3 MB/s (serde_yaml) | **4.09×** | 1.8 MB/s (c:libyaml) | **23.60×** | 0.9 MB | 5.3 MB | same values; libyaml parses and emits; PyYAML builds the tree in Python |
| yaml | encode | records-1k | 54.8 MB/s | 27.0 MB/s (serde_yaml) | **2.03×** | 2.0 MB/s (c:libyaml) | **27.16×** | 0.3 MB | 0.3 MB | round trip same; libyaml parses and emits; PyYAML builds the tree in Python |
| toml | decode | records-1k | 29.9 MB/s | 24.4 MB/s (toml) | **1.23×** | – | – | 1.5 MB | 6.0 MB | same values |
| toml | encode | records-1k | 191.3 MB/s | 44.2 MB/s (toml) | **4.32×** | – | – | 0.3 MB | 0.3 MB | round trip same |
| csv | decode | records-1k | 57.3 MB/s | 176.9 MB/s (csv) | 0.32× | 54.2 MB/s (c:cpython-csv) | **1.06×** | 0.5 MB | 0.2 MB | csv keeps each row in one buffer and the header once; same values |
| csv | encode | records-1k | 118.7 MB/s | 468.2 MB/s (csv) | 0.25× | 52.1 MB/s (c:cpython-csv) | **2.28×** | 0.1 MB | 0.1 MB | round trip same |
| xml | decode | records-1k | 36.0 MB/s | 161.6 MB/s (roxmltree) | 0.22× | 42.7 MB/s (c:expat) | 0.84× | 1.1 MB | 1.2 MB | roxmltree borrows its text from the input; same values |
| xml | encode | records-1k | 157.2 MB/s | 151.0 MB/s (quick-xml) | **1.04×** | – | – | 0.3 MB | 0.3 MB | quick-xml writes the roxmltree tree; both indent 2; round trip same |
| json | decode | records-50k | 71.5 MB/s | 61.0 MB/s (serde_json) | **1.17×** | 58.1 MB/s (c:cpython-json) | **1.23×** | 46.3 MB | 74.1 MB | same values; compact: CPython's C encoder only runs without indent |
| json | encode | records-50k | 98.4 MB/s | 227.5 MB/s (serde_json) | 0.43× | 65.6 MB/s (c:cpython-json) | **1.50×** | 16.8 MB | 16.8 MB | both indent 2; round trip same; compact: CPython's C encoder only runs without indent |
| yaml | decode | records-50k | 38.4 MB/s | 9.6 MB/s (serde_yaml) | **4.01×** | 1.1 MB/s (c:libyaml) | **34.22×** | 44.5 MB | 308.8 MB | same values; libyaml parses and emits; PyYAML builds the tree in Python |
| yaml | encode | records-50k | 50.7 MB/s | 25.9 MB/s (serde_yaml) | **1.96×** | 1.5 MB/s (c:libyaml) | **33.33×** | 8.4 MB | 8.4 MB | round trip same; libyaml parses and emits; PyYAML builds the tree in Python |
| toml | decode | records-50k | 27.0 MB/s | 23.2 MB/s (toml) | **1.16×** | – | – | 78.5 MB | 303.4 MB | same values |
| toml | encode | records-50k | 154.7 MB/s | 0.5 MB/s (toml) | **286.38×** | – | – | 8.4 MB | 17.6 MB | round trip same |
| csv | decode | records-50k | 50.4 MB/s | 159.8 MB/s (csv) | 0.32× | 45.3 MB/s (c:cpython-csv) | **1.11×** | 25.9 MB | 10.9 MB | csv keeps each row in one buffer and the header once; same values |
| csv | encode | records-50k | 103.8 MB/s | 313.6 MB/s (csv) | 0.33× | 48.6 MB/s (c:cpython-csv) | **2.14×** | 4.2 MB | 4.2 MB | round trip same |
| xml | decode | records-50k | 34.1 MB/s | 131.2 MB/s (roxmltree) | 0.26× | 33.0 MB/s (c:expat) | **1.03×** | 57.8 MB | 60.5 MB | roxmltree borrows its text from the input; same values |
| xml | encode | records-50k | 126.0 MB/s | 127.2 MB/s (quick-xml) | 0.99× | – | – | 20.4 MB | 18.9 MB | quick-xml writes the roxmltree tree; both indent 2; round trip same |

- data decode, Midas ÷ Rust crates: **0.84×** (geometric mean of 10 cases; above 1 Midas is faster)
- data encode, Midas ÷ Rust crates: **1.49×** (geometric mean of 10 cases; above 1 Midas is faster)
- data decode, Midas ÷ C via Python: **2.41×** (geometric mean of 8 cases; above 1 Midas is faster)
- data encode, Midas ÷ C via Python: **4.60×** (geometric mean of 6 cases; above 1 Midas is faster)

### Conformance suites

Correct: valid input accepted (with the expected value where the suite has one), invalid input rejected. Unsupported: Midas refuses a valid input with `UnsupportedFeature`.

| Suite | Lib | Cases | Correct | Wrong accept | Wrong reject | Unsupported | Panics | Note |
|---|---|---:|---:|---:|---:|---:|---:|---|
| PngSuite | midas | 176 | 176 (100.0%) | 0 | 0 | 0 | 0 | RGBA8 equal to image on 162 of 162 valid files both decode |
| PngSuite | image | 176 | 176 (100.0%) | 0 | 0 | 0 | 0 | accept/reject only |
| JSONTestSuite | midas | 318 | 316 (99.4%) | 0 | 2 | 0 | 0 | accept/reject only (the suite has no expected values); i_ cases count as correct; duplicate keys are refused by design |
| JSONTestSuite | serde_json | 318 | 318 (100.0%) | 0 | 0 | 0 | 0 | accept/reject only (the suite has no expected values); i_ cases count as correct |
| toml-test 1.0 | midas | 717 | 717 (100.0%) | 0 | 0 | 0 | 0 | accept/reject only |
| toml-test 1.0 | toml | 717 | 708 (98.7%) | 9 | 0 | 0 | 0 | accept/reject only; toml 1.x implements TOML 1.1: 9 of its wrong accepts are not invalid in 1.1 |
| yaml-test-suite | midas | 402 | 279 (69.4%) | 19 | 13 | 89 | 0 | 2 accepted with a wrong value; unsupported: 29 yaml: complex keys + 19 yaml: directives + 12 yaml: multiple documents + 29 yaml: tags; values checked against in.json on 279 of 402 cases; the rest accept/reject only |
| yaml-test-suite | serde_yaml | 402 | 317 (78.9%) | 12 | 67 | 0 | 0 | 6 accepted with a wrong value; values checked against in.json on 279 of 402 cases; the rest accept/reject only; a multi-document stream is an error in serde_yaml::from_slice |

### Hostile inputs

Truncated, byte-flipped and size-field-bombed copies of the test corpus, plus one 100 000-deep nesting file per data format, each decoded in a child process with a 1 GiB heap cap and a 5 s timeout (a timeout counts only if a second run times out too). Ok and error are both safe outcomes. Max ms is the slowest case, process start included.

| Format | Lib | Cases | Ok | Error | Panic | Timeout | Over memory | Crash | Max ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| png | midas | 1008 | 0 | 1008 | 0 | 0 | 0 | 0 | 83 |
| png | image | 1008 | 50 | 958 | 0 | 0 | 0 | 0 | 97 |
| jpeg | midas | 448 | 181 | 267 | 0 | 0 | 0 | 0 | 80 |
| jpeg | image | 448 | 350 | 98 | 0 | 0 | 0 | 0 | 87 |
| webp | midas | 448 | 188 | 260 | 0 | 0 | 0 | 0 | 68 |
| webp | image | 448 | 191 | 257 | 0 | 0 | 0 | 0 | 75 |
| bmp | midas | 336 | 275 | 61 | 0 | 0 | 0 | 0 | 50 |
| bmp | image | 336 | 275 | 61 | 0 | 0 | 0 | 0 | 52 |
| gif | midas | 224 | 160 | 64 | 0 | 0 | 0 | 0 | 44 |
| gif | image | 224 | 162 | 62 | 0 | 0 | 0 | 0 | 44 |
| tiff | midas | 784 | 397 | 387 | 0 | 0 | 0 | 0 | 64 |
| tiff | image | 784 | 332 | 452 | 0 | 0 | 0 | 0 | 61 |
| ico | midas | 224 | 92 | 132 | 0 | 0 | 0 | 0 | 47 |
| ico | image | 224 | 94 | 130 | 0 | 0 | 0 | 0 | 43 |
| pnm | midas | 560 | 465 | 95 | 0 | 0 | 0 | 0 | 81 |
| pnm | image | 560 | 466 | 94 | 0 | 0 | 0 | 0 | 87 |
| qoi | midas | 224 | 111 | 113 | 0 | 0 | 0 | 0 | 69 |
| qoi | image | 224 | 77 | 147 | 0 | 0 | 0 | 0 | 71 |
| tga | midas | 560 | 431 | 129 | 0 | 0 | 0 | 0 | 53 |
| tga | image | 560 | 460 | 100 | 0 | 0 | 0 | 0 | 59 |
| wav | midas | 560 | 454 | 106 | 0 | 0 | 0 | 0 | 70 |
| wav | symphonia | 560 | 450 | 110 | 0 | 0 | 0 | 0 | 71 |
| aiff | midas | 448 | 355 | 93 | 0 | 0 | 0 | 0 | 232 |
| aiff | symphonia | 448 | 356 | 92 | 0 | 0 | 0 | 0 | 281 |
| flac | midas | 224 | 154 | 70 | 0 | 0 | 0 | 0 | 65 |
| flac | symphonia | 224 | 188 | 36 | 0 | 0 | 0 | 0 | 60 |
| mp3 | midas | 112 | 109 | 3 | 0 | 0 | 0 | 0 | 240 |
| mp3 | symphonia | 112 | 105 | 7 | 0 | 0 | 0 | 0 | 279 |
| vorbis | midas | 112 | 1 | 111 | 0 | 0 | 0 | 0 | 63 |
| vorbis | symphonia | 112 | 1 | 111 | 0 | 0 | 0 | 0 | 55 |
| json | midas | 113 | 8 | 105 | 0 | 0 | 0 | 0 | 93 |
| json | serde_json | 113 | 8 | 105 | 0 | 0 | 0 | 0 | 97 |
| yaml | midas | 113 | 23 | 90 | 0 | 0 | 0 | 0 | 51 |
| yaml | serde_yaml | 113 | 23 | 90 | 0 | 0 | 0 | 0 | 671 |
| toml | midas | 113 | 18 | 95 | 0 | 0 | 0 | 0 | 53 |
| toml | toml | 113 | 19 | 94 | 0 | 0 | 0 | 0 | 49 |
| csv | midas | 224 | 51 | 173 | 0 | 0 | 0 | 0 | 49 |
| csv | csv | 224 | 47 | 177 | 0 | 0 | 0 | 0 | 56 |
| xml | midas | 113 | 9 | 104 | 0 | 0 | 0 | 0 | 58 |
| xml | roxmltree | 113 | 11 | 102 | 0 | 0 | 0 | 0 | 54 |
