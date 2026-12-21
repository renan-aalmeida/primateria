# Benchmarks: Primateria against the libraries people already use

Primateria writes its own readers and writers instead of wrapping existing ones. This page measures what that costs and what it buys, against the popular Rust crate for each format and, where one exists, the C library through Python. Every number here comes from [`compare/`](../compare/README.md) and can be reproduced with `compare/run.sh`, except those in [Since that run](#since-that-run), which measure later changes against the version before them.

A ratio is **Primateria's speed ÷ the other library's speed**: above 1 Primateria is faster, below 1 it is slower. 0.35× means Primateria runs at about a third of the other library's speed.

## The short answer

- **Faster? Sometimes now.** Against the popular Rust crates, Primateria reads data faster on average (1.5×: YAML 4–5.6×, JSON and CSV 1.3–1.6×, TOML 1.1–1.3×; XML 0.67–0.75× of `roxmltree`) and decodes audio about as fast (1.07×: WAV 4×, AIFF 1.6×; FLAC, MP3 and Vorbis 0.57–0.63×). Images are still slower to decode (0.70×: JPEG about 0.4×, PNG 0.45–0.63×, WebP lossless 0.3–0.4×), except BMP and TGA (1.3–1.5×) and PNM (a tie), and PNG and WebP are 20–33× slower to write (less so [since that run](#since-that-run)).
- **More reliable? As reliable, stricter, not more.** On 7060 hostile inputs no library panicked, hung, ran out of memory or crashed, Primateria included. Primateria passes all of toml-test 1.0 and PngSuite, 316 of 318 JSONTestSuite cases (it refuses duplicate keys on purpose) and fewer yaml-test-suite cases than `serde_yaml`, because it leaves out YAML tags, directives, complex keys and multiple documents.
- **Smaller and safer to embed? Yes.** Primateria needs 3 runtime crates, none with `unsafe` code. The 10 libraries it was compared with pull 82 crates, 43 of them with `unsafe` code. The CLI with all 40 formats is 2.3 MB and the WASM module 1.9 MB.

## How it was measured

- **Machine:** Intel i3-7100 (2 cores, 4 threads, 3.9 GHz), Windows 10, Rust 1.100.1, release builds. Absolute speeds depend on the machine; the ratios are what to read.
- **Libraries:** `image` 0.25.10 (without `rayon`, so one thread like Primateria), `symphonia` 0.6.1, `hound` 3.5.1, `flacenc` 0.5.1, `serde_json` 1.0.157, `serde_yaml` 0.9.34, `toml` 1.2.3, `csv` 1.4.0, `quick-xml` 0.42.0 and `roxmltree` 0.21.3. C references through Python 3.13.9: Pillow 13.0.0, libsndfile 1.2.2 (soundfile 0.14.0), CPython's `json` and `csv` modules, expat (`xml.etree`) and libyaml (PyYAML 6.0.4).
- **Inputs:** three Kodak photos (768×512) and kodim23 scaled to 3072×2048 ("large"), each made into every image format with ffmpeg; 60 s of synthetic stereo music at 44.1 kHz in WAV, AIFF, FLAC, MP3 (192 kbit/s) and Ogg Vorbis (q5); 1 000 and 50 000 seeded records (0.15 and 7–9 MB) in JSON, YAML, TOML, CSV and XML.
- **Same work:** same input bytes, one thread, decoded into memory and encoded back. Before timing, each case checks that both libraries produce the same pixels, samples or values; the difference goes in the row's note. Where the libraries do different work, the note says so (for example JPEG chroma subsampling or PNG compression level).
- **Timing:** 5 passes in one run of `run.sh`. Each pass runs every Rust crate and every C reference, a case for 0.6 s and at least 3 times; a case slower than 1 s gets 1 run. A cell is the median across passes.
- **Noise:** the machine was in use during this run. Against the previous run, earlier the same day, code that did not change ran 10–70% slower, and the ratios of unchanged code moved by up to 1.8× (JSON encode went from 0.28× to 0.51× against `serde_json` and from 1.43× to 0.86× against CPython). Read a ratio as an order of magnitude, and a move under 2× between runs as noise. The moves of 2–14× since that run (PNM, TGA, BMP, CSV, XML and JPEG decode) come from the decoder rewrites listed in the [CHANGELOG](../CHANGELOG.md).

**What this does not cover:** one machine; single-threaded work only (Pillow, libvips and libjpeg-turbo can use more threads in real use); synthetic audio and data; libjpeg-turbo, libvips and ffmpeg called directly. The data numbers against Python include building Python objects, so they compare Primateria with what a Python program gets, not with raw C. JSON Lines, MessagePack, CBOR, Markdown, HTML and MP3 encoding are not measured yet.

## Speed

Against the fastest popular Rust crate for each case. The average is a geometric mean.

| Class | Op | Average | Range | Primateria faster at | Primateria slower at |
|---|---|---:|---|---|---|
| Image | decode | 0.70× | 0.30–1.49× | BMP 1.30–1.38×, TGA 1.30–1.49×; PNM is a tie (0.97–1.04×) | JPEG 0.37–0.43×, WebP lossless 0.30–0.38×, PNG 0.45–0.63×, TIFF 0.49–0.56×, GIF 0.51–0.64×; lossy WebP 0.80–0.91×, QOI 0.78–0.90× |
| Image | encode | 0.46× | 0.03–6.7× | TGA 5.1–6.7× (`image` writes RLE), BMP 1.2–1.5×, JPEG 1.1–1.3× (4:4:4 against `image`'s 4:2:2), TIFF 0.91–2.0× | PNG 0.03× (zlib level 6 and a filter per row, against `image`'s fast deflate), WebP 0.04–0.05×, PNM 0.18–0.20×, QOI 0.54–0.66× |
| Audio | decode | 1.07× | 0.57–3.95× | WAV 3.95×, AIFF 1.61× (`symphonia`) | FLAC 0.63×, MP3 0.57×, Vorbis 0.63× |
| Audio | encode | 1.33× | 0.72–2.48× | WAV 2.48× (`hound`) | FLAC 0.72× (`flacenc`) |
| Data | decode | 1.51× | 0.67–5.63× | YAML 4.0–5.6×, JSON 1.26–1.59×, CSV 1.26–1.48×, TOML 1.14–1.27× | XML 0.67–0.75× (`roxmltree`) |
| Data | encode | 0.89× without the `toml` outlier, 1.61× with it | 0.23–346× | YAML 1.7–2.3×, TOML 4.9×, XML 1.00–1.16×; the `toml` crate's writer takes 21.5 s on the 7.8 MB file (346×) | JSON 0.41–0.51×, CSV 0.23–0.32× |

Against C libraries through Python:

| Class | Op | Average | Range | Note |
|---|---|---:|---|---|
| Image | decode | 0.72× | 0.27–2.09× | Pillow; JPEG (libjpeg-turbo) 0.30–0.38×; PNM 2.0–2.1×, TGA 1.1–1.6× |
| Image | encode | 1.17× | 0.08–6.3× | Pillow; JPEG 0.08× (libjpeg-turbo, 4:2:0 against Primateria's 4:4:4); PNG at the same zlib level 0.34–0.44× |
| Audio | decode | 0.54× | 0.31–0.77× | libsndfile |
| Audio | encode | 1.03× | 0.15–3.9× | libsndfile; FLAC 0.15×, WAV 1.9×, AIFF 3.9× |
| Data | decode and encode | – | 0.86–31× | CPython `json` 0.86–1.2×, `csv` 2.1–4.7×, expat 2.6–2.7×; PyYAML with libyaml 20–31×, because PyYAML builds the tree in Python |

### Output size of the lossless encoders

Speed means little if the file is bigger. Bytes written for the same image:

| Encoder | kodim23 (768×512) | large (3072×2048) |
|---|---:|---:|
| PNG: Primateria | 578 392 | 4 716 239 |
| PNG: Primateria, [since that run](#since-that-run) | 568 634 | 4 648 192 |
| PNG: `image` | 598 913 | 5 559 101 |
| PNG: Pillow | 576 661 | 4 649 387 |
| WebP lossless: Primateria | 930 378 | 13 881 588 |
| WebP lossless: Primateria, [since that run](#since-that-run) | 459 102 | 3 360 070 |
| WebP lossless: `image` | 494 004 | 4 365 966 |
| WebP lossless: Pillow (libwebp) | 426 338 | 3 302 744 |
| FLAC, 60 s stereo: Primateria | 4 676 503 | |
| FLAC: `flacenc` | 4 384 705 | |
| FLAC: libsndfile | 4 347 409 | |

Primateria's PNG is within 1.5% of Pillow's and smaller than `image`'s: it writes the smallest colour type that holds the pixels exactly and gives each row the filter libpng's heuristic picks, at zlib level 6 in this run. Its WebP encoder used no VP8L transforms in this run, so files were 1.9–4.2× bigger; with the subtract-green and predictor transforms they are 7–23% smaller than `image`'s and 2–8% bigger than libwebp's. Its FLAC encoder uses fixed predictors only, no LPC, so files are about 7% bigger.

### Since that run

Changes made after the full run above, each measured alone: the version before and the version after, built from the same harness and alternated in one process each on the same machine. A cell is the best of 4 rounds. Encoding QOI, which did not change, moved by at most 1% between the two. These numbers are not in the other tables, and the ratios against other libraries were not measured again.

**Lossless WebP encode** (2026-12-21): the subtract-green and predictor transforms, one tokenizer pass instead of two, and bits written a word at a time.

| Image | Bytes before | Bytes after | Our PNG | MP/s before | MP/s after |
|---|---:|---:|---:|---:|---:|
| kodim01 | 873 234 | 531 270 | 738 799 | 5.6 | 7.5 |
| kodim05 | 995 832 | 601 200 | 787 135 | 4.2 | 7.0 |
| kodim23 | 930 378 | 459 102 | 568 634 | 5.0 | 9.0 |
| large | 13 881 588 | 3 360 070 | 4 648 192 | 2.3 | 13.7 |

An image that is not clearly a photo is coded with and without the transforms, and the smaller stream is kept. That takes 1.5–3.2× as long as before on screenshots, text and few-colour images (5 to 26 MP/s on 512×512 and up), whose files are the same size or smaller. Peak memory for the large photo rises from 56 to 86 MB, because the encoder keeps its tokens between the two passes.

**PNG encode** (2026-12-21): DEFLATE took 84–91% of the time after colour conversion and the row filters the rest, so only DEFLATE changed. A picture whose filtered bytes are more than a third ±1 or ±2 gets one match candidate per position and no match under 6 bytes (zlib's `Z_FILTERED`); every other picture keeps level 6 and the same bytes. Medians of 5 rounds here, with QOI within 1.1% between the two.

| Image | Bytes before | Bytes after | MP/s before | MP/s after |
|---|---:|---:|---:|---:|
| kodim01 | 738 799 | 738 799 | 4.3 | 4.3 |
| kodim05 | 787 135 | 787 135 | 4.4 | 4.4 |
| kodim23 | 578 392 | 568 634 | 2.9 | 8.9 |
| large | 4 716 239 | 4 648 192 | 3.0 | 10.1 |

Detailed photos (kodim01, kodim05) stay as slow as before: miniz_oxide's level 5 would run their DEFLATE step 1.5× as fast for 0.3–0.5% more bytes, but costs up to 9% on few-colour images and 4% on photos decoded from JPEG. Of 264 test images 26 use the new setting, from 10% smaller to 7% bigger; the ones that grow are mostly smooth photos decoded from JPEG (up to 4.5%) or enlarged (up to 7%).

### Peak memory

Peak heap during one call, from a counting allocator (Rust libraries only).

- **Images, Primateria uses more:** PNG decode of the large photo 71 MB against 19 MB for `image`, TIFF 78 against 38 MB, JPEG encode 21 against 1.3 MB.
- **Audio, Primateria uses less:** WAV, AIFF and MP3 decode 10.6–10.7 MB against 19–20 MB for `symphonia`; FLAC encode 6 against 64 MB for `flacenc`.
- **Data, mostly less:** YAML decode of 50 000 records 45 against 309 MB for `serde_yaml`, TOML 79 against 303 MB, XML 32 against 61 MB for `roxmltree`; CSV 22 against 11 MB for `csv`.

## Reliability

| Suite | Primateria | Popular crate |
|---|---:|---:|
| PngSuite | 176 / 176 | `image` 176 / 176 |
| JSONTestSuite | 316 / 318 (2 duplicate-key cases refused by design) | `serde_json` 318 / 318 |
| toml-test 1.0 | 717 / 717 | `toml` 708 / 717 (its 9 wrong accepts are valid TOML 1.1, which it implements) |
| yaml-test-suite | 279 / 402 (89 use features Primateria leaves out; 34 wrong) | `serde_yaml` 317 / 402 |

7060 hostile inputs (truncated, byte-flipped and size-field-bombed copies of the corpus, and a 100 000-deep nesting file per data format), each decoded in a child process with a 1 GiB heap cap and a 5 s timeout: **0 panics, timeouts, over-memory or crashes for every library**. The test separates the libraries only by what they accept. Primateria checks every PNG chunk's CRC and so rejects all 1008 damaged PNGs, where `image` decodes 50 of them; it rejects 267 of 448 damaged JPEGs, where `image` decodes 350 with missing data filled in.

## Footprint

| | Primateria | The 10 libraries it was compared with |
|---|---:|---:|
| Runtime dependencies (no proc-macros) | 3: `adler2`, `miniz_oxide`, `thiserror` | 82 |
| Crates with `unsafe` code (comments not counted) | 0 | 43, with 3941 lines |
| CLI binary, all 40 formats | 2.3 MB | – |
| WASM module (`wasm32-unknown-unknown`, release, no `wasm-opt`), all 40 formats | 1.9 MB | – |

## Where Primateria loses, and why

1. **JPEG decode, about 2.5× slower:** a scalar integer IDCT per 8×8 block, with no SIMD.
2. **PNG and WebP encode, 20–33× slower than `image`:** PNG compresses at zlib level 6 and picks a filter per row, where `image` uses fast deflate (Primateria is about 2.5× slower than Pillow at the same level, most of it in `miniz_oxide`'s match search); WebP tries 14 predictors per 16×16 block and searches for LZ77 matches, where `image` uses one predictor for the whole image and codes only runs of one pixel. [Since that run](#since-that-run) WebP encodes 1.3–6× faster and PNG about 3× faster for smooth photos; detailed photos still take level 6.
3. **Image decode memory, 2–4× more:** the PNG decoder holds the compressed data, the whole inflated stream and the RGBA output at once. TIFF also peaks at about twice `image`; its cause was not measured.
4. **FLAC, MP3 and Vorbis decode, 1.6–1.8× slower:** not profiled further; for MP3 a Huffman lookahead table gave no measurable gain.
5. **XML decode, 1.3–1.5× slower than `roxmltree`:** Primateria builds a tree of maps and allocates an owned `@name` key for every attribute (370 000 allocations for records-50k); `roxmltree` keeps its nodes and attributes in flat arrays.
6. **JSON and CSV encode, 2–4× slower:** not profiled.

## Reproduce

```bash
compare/fetch.sh    # photos, conformance suites, Python venv
compare/inputs.sh   # inputs made from them
compare/run.sh      # about 40 minutes on an idle 2-core machine; writes compare/results/report.md
```

Or run the `Compare` workflow on GitHub Actions: the same three scripts on `ubuntu-24.04`, with the report in the run summary.

`compare/README.md` has the rules and the step-by-step commands. The tables below are `results/report.md` from the run described above.

## Full tables

Measured on:

    date: 2026-12-16T23:50Z
    cpu: Intel(R) Core(TM) i3-7100 CPU @ 3.90GHz
    os: MINGW64_NT-10.0-19045 3.4.7-ea781829.x86_64
    rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
    python: 3.13.9 Pillow 13.0.0 soundfile 0.14.0 libsndfile 1.2.2
    system python: 3.13.9 PyYAML 6.0.4 libyaml True
    crates: csv 1.4.0 flacenc 0.5.1 hound 3.5.1 image 0.25.10 quick-xml 0.42.0 roxmltree 0.21.3 serde_json 1.0.157 serde_yaml 0.9.34+deprecated symphonia 0.6.1 toml 1.2.3+spec-1.1.0
    passes: 5 (one run of run.sh), each cell the median across passes

### Speed: image

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| png | decode | kodim01 | 35.0 MP/s | 55.9 MP/s (image) | 0.63× | 30.3 MP/s (c:pillow) | **1.16×** | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim01 | 49.6 MP/s | 130.0 MP/s (image) | 0.38× | 163.5 MP/s (c:pillow) | 0.30× | 2.2 MB | 1.4 MB | max diff 13 mean 0.245 |
| webp | decode | kodim01.lossy | 20.9 MP/s | 24.5 MP/s (image) | 0.85× | 27.2 MP/s (c:pillow) | 0.77× | 2.2 MB | 2.0 MB | max diff 0 mean 0.000 |
| webp | decode | kodim01.lossless | 13.4 MP/s | 35.7 MP/s (image) | 0.38× | 24.5 MP/s (c:pillow) | 0.55× | 3.1 MB | 2.8 MB | exact |
| bmp | decode | kodim01 | 338.2 MP/s | 245.2 MP/s (image) | **1.38×** | 316.6 MP/s (c:pillow) | **1.07×** | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim01 | 42.0 MP/s | 79.3 MP/s (image) | 0.53× | 108.6 MP/s (c:pillow) | 0.39× | 2.6 MB | 2.0 MB | exact |
| tiff | decode | kodim01 | 16.4 MP/s | 33.4 MP/s (image) | 0.49× | 58.8 MP/s (c:pillow) | 0.28× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim01 | 111.3 MP/s | 142.3 MP/s (image) | 0.78× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim01 | 416.2 MP/s | 288.1 MP/s (image) | **1.44×** | 271.2 MP/s (c:pillow) | **1.53×** | 1.2 MB | 1.2 MB | exact |
| pnm | decode | kodim01 | 1052.2 MP/s | 1087.1 MP/s (image) | 0.97× | 502.8 MP/s (c:pillow) | **2.09×** | 1.2 MB | 1.2 MB | exact |
| png | decode | kodim05 | 36.9 MP/s | 61.8 MP/s (image) | 0.60× | 33.4 MP/s (c:pillow) | **1.11×** | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim05 | 61.0 MP/s | 142.4 MP/s (image) | 0.43× | 159.5 MP/s (c:pillow) | 0.38× | 2.2 MB | 1.4 MB | max diff 32 mean 0.573 |
| webp | decode | kodim05.lossy | 22.1 MP/s | 24.3 MP/s (image) | 0.91× | 27.0 MP/s (c:pillow) | 0.82× | 2.2 MB | 2.0 MB | max diff 0 mean 0.000 |
| webp | decode | kodim05.lossless | 12.4 MP/s | 37.2 MP/s (image) | 0.33× | 24.1 MP/s (c:pillow) | 0.52× | 3.1 MB | 2.9 MB | exact |
| bmp | decode | kodim05 | 330.4 MP/s | 254.8 MP/s (image) | **1.30×** | 318.1 MP/s (c:pillow) | **1.04×** | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim05 | 42.8 MP/s | 83.8 MP/s (image) | 0.51× | 109.4 MP/s (c:pillow) | 0.39× | 2.6 MB | 2.0 MB | exact |
| tiff | decode | kodim05 | 16.1 MP/s | 32.5 MP/s (image) | 0.50× | 59.7 MP/s (c:pillow) | 0.27× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim05 | 119.1 MP/s | 146.4 MP/s (image) | 0.81× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim05 | 448.7 MP/s | 301.3 MP/s (image) | **1.49×** | 285.6 MP/s (c:pillow) | **1.57×** | 1.2 MB | 1.2 MB | exact |
| pnm | decode | kodim05 | 1061.6 MP/s | 1079.7 MP/s (image) | 0.98× | 516.7 MP/s (c:pillow) | **2.05×** | 1.2 MB | 1.2 MB | exact |
| png | decode | kodim23 | 42.0 MP/s | 78.5 MP/s (image) | 0.53× | 45.4 MP/s (c:pillow) | 0.92× | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim23 | 87.7 MP/s | 222.4 MP/s (image) | 0.39× | 238.5 MP/s (c:pillow) | 0.37× | 2.2 MB | 1.4 MB | max diff 38 mean 0.358 |
| webp | decode | kodim23.lossy | 28.1 MP/s | 32.0 MP/s (image) | 0.88× | 39.0 MP/s (c:pillow) | 0.72× | 2.2 MB | 1.8 MB | max diff 0 mean 0.000 |
| webp | decode | kodim23.lossless | 13.1 MP/s | 40.0 MP/s (image) | 0.33× | 26.1 MP/s (c:pillow) | 0.50× | 3.1 MB | 2.9 MB | exact |
| bmp | decode | kodim23 | 333.6 MP/s | 251.9 MP/s (image) | **1.32×** | 310.4 MP/s (c:pillow) | **1.07×** | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim23 | 54.8 MP/s | 98.9 MP/s (image) | 0.55× | 113.0 MP/s (c:pillow) | 0.48× | 2.4 MB | 2.0 MB | exact |
| tiff | decode | kodim23 | 17.4 MP/s | 31.0 MP/s (image) | 0.56× | 56.0 MP/s (c:pillow) | 0.31× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim23 | 108.6 MP/s | 134.7 MP/s (image) | 0.81× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim23 | 312.9 MP/s | 221.6 MP/s (image) | **1.41×** | 209.3 MP/s (c:pillow) | **1.50×** | 1.2 MB | 1.2 MB | exact |
| pnm | decode | kodim23 | 1044.1 MP/s | 1008.2 MP/s (image) | **1.04×** | 502.8 MP/s (c:pillow) | **2.08×** | 1.2 MB | 1.2 MB | exact |
| png | decode | large | 42.8 MP/s | 95.9 MP/s (image) | 0.45× | 39.8 MP/s (c:pillow) | **1.08×** | 71.3 MB | 19.2 MB | exact |
| jpeg | decode | large | 90.8 MP/s | 243.5 MP/s (image) | 0.37× | 269.8 MP/s (c:pillow) | 0.34× | 34.6 MB | 19.7 MB | max diff 25 mean 0.084 |
| webp | decode | large.lossy | 31.8 MP/s | 39.5 MP/s (image) | 0.80× | 49.4 MP/s (c:pillow) | 0.64× | 34.6 MB | 29.2 MB | max diff 0 mean 0.000 |
| webp | decode | large.lossless | 19.0 MP/s | 64.3 MP/s (image) | 0.30× | 36.8 MP/s (c:pillow) | 0.52× | 50.3 MB | 44.5 MB | exact |
| bmp | decode | large | 304.0 MP/s | 226.2 MP/s (image) | **1.34×** | 290.7 MP/s (c:pillow) | **1.05×** | 25.2 MB | 18.9 MB | exact |
| gif | decode | large | 56.7 MP/s | 89.2 MP/s (image) | 0.64× | 120.5 MP/s (c:pillow) | 0.47× | 37.8 MB | 31.5 MB | exact |
| tiff | decode | large | 16.3 MP/s | 31.7 MP/s (image) | 0.51× | 57.8 MP/s (c:pillow) | 0.28× | 77.6 MB | 37.8 MB | exact |
| qoi | decode | large | 115.8 MP/s | 129.0 MP/s (image) | 0.90× | – | – | 18.9 MB | 18.9 MB | exact |
| tga | decode | large | 193.8 MP/s | 149.1 MP/s (image) | **1.30×** | 174.0 MP/s (c:pillow) | **1.11×** | 18.9 MB | 18.9 MB | exact |
| pnm | decode | large | 959.4 MP/s | 964.5 MP/s (image) | 0.99× | 474.2 MP/s (c:pillow) | **2.02×** | 18.9 MB | 18.9 MB | exact |
| png | encode | kodim23 | 2.8 MP/s | 89.8 MP/s (image) | 0.03× | 8.3 MP/s (c:pillow) | 0.34× | 4.7 MB | 2.1 MB | primateria: round trip exact / zlib level 6 / adaptive filter / smallest colour type; image: round trip exact / fast deflate / adaptive filter; c:pillow: round trip exact / zlib level 6 / adaptive filter |
| jpeg | encode | kodim23 | 22.4 MP/s | 17.8 MP/s (image) | **1.26×** | 272.5 MP/s (c:pillow) | 0.08× | 1.4 MB | 0.2 MB | primateria: q90 4:4:4; image: q90 4:2:2; c:pillow: q90 4:2:0 |
| webp | encode | kodim23 | 4.4 MP/s | 87.9 MP/s (image) | 0.05× | 1.0 MP/s (c:pillow) | **4.33×** | 7.1 MB | 2.1 MB | primateria: round trip exact / lossless / no transforms; image: round trip exact / lossless; c:pillow: round trip exact / libwebp method 4 |
| bmp | encode | kodim23 | 307.8 MP/s | 258.0 MP/s (image) | **1.19×** | 171.9 MP/s (c:pillow) | **1.79×** | 1.6 MB | 2.1 MB | primateria: round trip exact / 32 bpp; image: round trip exact / 24 bpp; c:pillow: round trip exact / 24 bpp |
| tiff | encode | kodim23 | 716.8 MP/s | 785.0 MP/s (image) | 0.91× | 165.8 MP/s (c:pillow) | **4.32×** | 1.6 MB | 2.0 MB | primateria: round trip exact / uncompressed / RGBA; image: round trip exact / uncompressed; c:pillow: round trip exact / uncompressed |
| qoi | encode | kodim23 | 61.1 MP/s | 113.2 MP/s (image) | 0.54× | – | – | 1.6 MB | 2.2 MB | primateria: round trip exact; image: round trip exact |
| tga | encode | kodim23 | 319.9 MP/s | 62.3 MP/s (image) | **5.14×** | 189.4 MP/s (c:pillow) | **1.69×** | 2.4 MB | 3.3 MB | primateria: round trip exact / uncompressed; image: round trip exact / RLE; c:pillow: round trip exact / uncompressed |
| pnm | encode | kodim23 | 193.9 MP/s | 1066.5 MP/s (image) | 0.18× | 212.2 MP/s (c:pillow) | 0.91× | 2.4 MB | 1.2 MB | primateria: round trip exact / P6; image: round trip exact / P7 PAM; c:pillow: round trip exact / P6 |
| png | encode | large | 3.0 MP/s | 87.3 MP/s (image) | 0.03× | 6.8 MP/s (c:pillow) | 0.44× | 61.3 MB | 18.1 MB | primateria: round trip exact / zlib level 6 / adaptive filter / smallest colour type; image: round trip exact / fast deflate / adaptive filter; c:pillow: round trip exact / zlib level 6 / adaptive filter |
| jpeg | encode | large | 23.8 MP/s | 21.1 MP/s (image) | **1.13×** | 286.6 MP/s (c:pillow) | 0.08× | 20.7 MB | 1.3 MB | primateria: q90 4:4:4; image: q90 4:2:2; c:pillow: q90 4:2:0 |
| webp | encode | large | 1.8 MP/s | 49.2 MP/s (image) | 0.04× | 0.9 MP/s (c:pillow) | **1.88×** | 55.8 MB | 33.6 MB | primateria: round trip exact / lossless / no transforms; image: round trip exact / lossless; c:pillow: round trip exact / libwebp method 4 |
| bmp | encode | large | 243.5 MP/s | 162.8 MP/s (image) | **1.50×** | 94.2 MP/s (c:pillow) | **2.58×** | 25.2 MB | 33.6 MB | primateria: round trip exact / 32 bpp; image: round trip exact / 24 bpp; c:pillow: round trip exact / 24 bpp |
| tiff | encode | large | 631.2 MP/s | 315.0 MP/s (image) | **2.00×** | 100.1 MP/s (c:pillow) | **6.30×** | 25.2 MB | 32.1 MB | primateria: round trip exact / uncompressed / RGBA; image: round trip exact / uncompressed; c:pillow: round trip exact / uncompressed |
| qoi | encode | large | 71.2 MP/s | 107.6 MP/s (image) | 0.66× | – | – | 25.2 MB | 32.1 MB | primateria: round trip exact; image: round trip exact |
| tga | encode | large | 277.2 MP/s | 41.2 MP/s (image) | **6.73×** | 92.9 MP/s (c:pillow) | **2.98×** | 37.7 MB | 52.4 MB | primateria: round trip exact / uncompressed; image: round trip exact / RLE; c:pillow: round trip exact / uncompressed |
| pnm | encode | large | 180.7 MP/s | 909.8 MP/s (image) | 0.20× | 98.8 MP/s (c:pillow) | **1.83×** | 37.7 MB | 18.9 MB | primateria: round trip exact / P6; image: round trip exact / P7 PAM; c:pillow: round trip exact / P6 |

- image decode, Primateria ÷ Rust crates: **0.70×** (geometric mean of 40 cases; above 1 Primateria is faster)
- image encode, Primateria ÷ Rust crates: **0.46×** (geometric mean of 16 cases; above 1 Primateria is faster)
- image decode, Primateria ÷ C via Python: **0.72×** (geometric mean of 36 cases; above 1 Primateria is faster)
- image encode, Primateria ÷ C via Python: **1.17×** (geometric mean of 14 cases; above 1 Primateria is faster)

### Speed: audio

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| wav | decode | music | 927.2 M samples/s | 234.6 M samples/s (symphonia) | **3.95×** | 1574.7 M samples/s (c:libsndfile) | 0.59× | 10.6 MB | 19.0 MB | exact vs symphonia; hound exact vs primateria |
| aiff | decode | music | 326.8 M samples/s | 202.5 M samples/s (symphonia) | **1.61×** | 1068.2 M samples/s (c:libsndfile) | 0.31× | 10.6 MB | 19.0 MB | exact vs symphonia; libsndfile exact vs wav |
| flac | decode | music | 54.9 M samples/s | 87.0 M samples/s (symphonia) | 0.63× | 71.0 M samples/s (c:libsndfile) | 0.77× | 18.9 MB | 19.0 MB | exact vs symphonia; libsndfile exact vs wav |
| mp3 | decode | music | 29.1 M samples/s | 51.3 M samples/s (symphonia) | 0.57× | 66.0 M samples/s (c:libsndfile) | 0.44× | 10.7 MB | 19.7 MB | max diff 1 LSB vs symphonia; sample counts match; libsndfile frames 2646000 vs wav 2646000 |
| vorbis | decode | music | 34.9 M samples/s | 55.6 M samples/s (symphonia) | 0.63× | 45.4 M samples/s (c:libsndfile) | 0.77× | 12.6 MB | 15.9 MB | max diff 1 LSB vs symphonia; sample counts match; libsndfile frames 2646000 vs wav 2646000 |
| wav | encode | music | 1336.2 M samples/s | 539.3 M samples/s (hound) | **2.48×** | 692.5 M samples/s (c:libsndfile) | **1.93×** | 10.6 MB | 21.2 MB | primateria round trip exact; hound round trip exact; libsndfile round trip exact |
| flac | encode | music | 2.5 M samples/s | 3.4 M samples/s (flacenc) | 0.72× | 16.8 M samples/s (c:libsndfile) | 0.15× | 6.0 MB | 64.1 MB | primateria round trip exact; size 4676503 vs flacenc 4384705; flacenc symphonia cannot read it (unexpected end of file); round trip exact with primateria; libsndfile round trip exact |
| aiff | encode | music | 577.0 M samples/s | – | – | 146.9 M samples/s (c:libsndfile) | **3.93×** | 10.6 MB | – | primateria round trip exact; libsndfile round trip exact |

- audio decode, Primateria ÷ Rust crates: **1.07×** (geometric mean of 5 cases; above 1 Primateria is faster)
- audio encode, Primateria ÷ Rust crates: **1.33×** (geometric mean of 2 cases; above 1 Primateria is faster)
- audio decode, Primateria ÷ C via Python: **0.54×** (geometric mean of 5 cases; above 1 Primateria is faster)
- audio encode, Primateria ÷ C via Python: **1.03×** (geometric mean of 3 cases; above 1 Primateria is faster)

### Speed: data

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| json | decode | records-1k | 64.4 MB/s | 40.5 MB/s (serde_json) | **1.59×** | 71.1 MB/s (c:cpython-json) | 0.91× | 0.9 MB | 1.5 MB | same values; compact: CPython's C encoder only runs without indent |
| json | encode | records-1k | 64.7 MB/s | 127.6 MB/s (serde_json) | 0.51× | 75.5 MB/s (c:cpython-json) | 0.86× | 0.3 MB | 0.3 MB | both indent 2; round trip same; compact: CPython's C encoder only runs without indent |
| yaml | decode | records-1k | 29.2 MB/s | 5.2 MB/s (serde_yaml) | **5.63×** | 1.5 MB/s (c:libyaml) | **19.84×** | 0.9 MB | 5.3 MB | same values; libyaml parses and emits; PyYAML builds the tree in Python |
| yaml | encode | records-1k | 42.8 MB/s | 18.8 MB/s (serde_yaml) | **2.28×** | 1.6 MB/s (c:libyaml) | **26.58×** | 0.3 MB | 0.3 MB | round trip same; libyaml parses and emits; PyYAML builds the tree in Python |
| toml | decode | records-1k | 21.0 MB/s | 18.4 MB/s (toml) | **1.14×** | – | – | 1.5 MB | 6.0 MB | same values |
| toml | encode | records-1k | 158.1 MB/s | 32.0 MB/s (toml) | **4.94×** | – | – | 0.3 MB | 0.3 MB | round trip same |
| csv | decode | records-1k | 249.5 MB/s | 168.8 MB/s (csv) | **1.48×** | 53.6 MB/s (c:cpython-csv) | **4.66×** | 0.4 MB | 0.2 MB | csv keeps each row in one buffer and the header once; same values |
| csv | encode | records-1k | 108.0 MB/s | 463.5 MB/s (csv) | 0.23× | 50.3 MB/s (c:cpython-csv) | **2.15×** | 0.1 MB | 0.1 MB | round trip same |
| xml | decode | records-1k | 96.2 MB/s | 143.0 MB/s (roxmltree) | 0.67× | 35.4 MB/s (c:expat) | **2.72×** | 0.6 MB | 1.2 MB | roxmltree borrows its text from the input; same values |
| xml | encode | records-1k | 120.5 MB/s | 120.9 MB/s (quick-xml) | 1.00× | – | – | 0.3 MB | 0.3 MB | quick-xml writes the roxmltree tree; both indent 2; round trip same |
| json | decode | records-50k | 55.3 MB/s | 44.0 MB/s (serde_json) | **1.26×** | 46.0 MB/s (c:cpython-json) | **1.20×** | 46.3 MB | 74.1 MB | same values; compact: CPython's C encoder only runs without indent |
| json | encode | records-50k | 71.2 MB/s | 172.3 MB/s (serde_json) | 0.41× | 62.3 MB/s (c:cpython-json) | **1.14×** | 16.8 MB | 16.8 MB | both indent 2; round trip same; compact: CPython's C encoder only runs without indent |
| yaml | decode | records-50k | 29.4 MB/s | 7.3 MB/s (serde_yaml) | **4.02×** | 1.0 MB/s (c:libyaml) | **30.88×** | 44.5 MB | 308.8 MB | same values; libyaml parses and emits; PyYAML builds the tree in Python |
| yaml | encode | records-50k | 35.4 MB/s | 21.1 MB/s (serde_yaml) | **1.68×** | 1.3 MB/s (c:libyaml) | **28.21×** | 8.4 MB | 8.4 MB | round trip same; libyaml parses and emits; PyYAML builds the tree in Python |
| toml | decode | records-50k | 23.6 MB/s | 18.6 MB/s (toml) | **1.27×** | – | – | 78.5 MB | 303.4 MB | same values |
| toml | encode | records-50k | 126.0 MB/s | 0.4 MB/s (toml) | **346.07×** | – | – | 8.4 MB | 17.6 MB | round trip same |
| csv | decode | records-50k | 165.6 MB/s | 131.6 MB/s (csv) | **1.26×** | 36.8 MB/s (c:cpython-csv) | **4.50×** | 21.7 MB | 10.9 MB | csv keeps each row in one buffer and the header once; same values |
| csv | encode | records-50k | 85.3 MB/s | 268.1 MB/s (csv) | 0.32× | 40.5 MB/s (c:cpython-csv) | **2.11×** | 4.2 MB | 4.2 MB | round trip same |
| xml | decode | records-50k | 80.4 MB/s | 106.5 MB/s (roxmltree) | 0.75× | 30.6 MB/s (c:expat) | **2.62×** | 31.5 MB | 60.5 MB | roxmltree borrows its text from the input; same values |
| xml | encode | records-50k | 110.6 MB/s | 95.7 MB/s (quick-xml) | **1.16×** | – | – | 20.4 MB | 18.9 MB | quick-xml writes the roxmltree tree; both indent 2; round trip same |

- data decode, Primateria ÷ Rust crates: **1.51×** (geometric mean of 10 cases; above 1 Primateria is faster)
- data encode, Primateria ÷ Rust crates: **1.61×** (geometric mean of 10 cases; above 1 Primateria is faster)
- data decode, Primateria ÷ C via Python: **4.22×** (geometric mean of 8 cases; above 1 Primateria is faster)
- data encode, Primateria ÷ C via Python: **3.86×** (geometric mean of 6 cases; above 1 Primateria is faster)

### Conformance suites

Correct: valid input accepted (with the expected value where the suite has one), invalid input rejected. Unsupported: Primateria refuses a valid input with `UnsupportedFeature`.

| Suite | Lib | Cases | Correct | Wrong accept | Wrong reject | Unsupported | Panics | Note |
|---|---|---:|---:|---:|---:|---:|---:|---|
| PngSuite | primateria | 176 | 176 (100.0%) | 0 | 0 | 0 | 0 | RGBA8 equal to image on 162 of 162 valid files both decode |
| PngSuite | image | 176 | 176 (100.0%) | 0 | 0 | 0 | 0 | accept/reject only |
| JSONTestSuite | primateria | 318 | 316 (99.4%) | 0 | 2 | 0 | 0 | accept/reject only (the suite has no expected values); i_ cases count as correct; duplicate keys are refused by design |
| JSONTestSuite | serde_json | 318 | 318 (100.0%) | 0 | 0 | 0 | 0 | accept/reject only (the suite has no expected values); i_ cases count as correct |
| toml-test 1.0 | primateria | 717 | 717 (100.0%) | 0 | 0 | 0 | 0 | accept/reject only |
| toml-test 1.0 | toml | 717 | 708 (98.7%) | 9 | 0 | 0 | 0 | accept/reject only; toml 1.x implements TOML 1.1: 9 of its wrong accepts are not invalid in 1.1 |
| yaml-test-suite | primateria | 402 | 279 (69.4%) | 19 | 13 | 89 | 0 | 2 accepted with a wrong value; unsupported: 29 yaml: complex keys + 19 yaml: directives + 12 yaml: multiple documents + 29 yaml: tags; values checked against in.json on 279 of 402 cases; the rest accept/reject only |
| yaml-test-suite | serde_yaml | 402 | 317 (78.9%) | 12 | 67 | 0 | 0 | 6 accepted with a wrong value; values checked against in.json on 279 of 402 cases; the rest accept/reject only; a multi-document stream is an error in serde_yaml::from_slice |

### Hostile inputs

Truncated, byte-flipped and size-field-bombed copies of the test corpus, plus one 100 000-deep nesting file per data format, each decoded in a child process with a 1 GiB heap cap and a 5 s timeout (a timeout counts only if a second run times out too). Ok and error are both safe outcomes. Max ms is the slowest case, process start included.

| Format | Lib | Cases | Ok | Error | Panic | Timeout | Over memory | Crash | Max ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| png | primateria | 1008 | 0 | 1008 | 0 | 0 | 0 | 0 | 48 |
| png | image | 1008 | 50 | 958 | 0 | 0 | 0 | 0 | 50 |
| jpeg | primateria | 448 | 181 | 267 | 0 | 0 | 0 | 0 | 82 |
| jpeg | image | 448 | 350 | 98 | 0 | 0 | 0 | 0 | 80 |
| webp | primateria | 448 | 188 | 260 | 0 | 0 | 0 | 0 | 47 |
| webp | image | 448 | 191 | 257 | 0 | 0 | 0 | 0 | 52 |
| bmp | primateria | 336 | 275 | 61 | 0 | 0 | 0 | 0 | 47 |
| bmp | image | 336 | 275 | 61 | 0 | 0 | 0 | 0 | 53 |
| gif | primateria | 224 | 160 | 64 | 0 | 0 | 0 | 0 | 52 |
| gif | image | 224 | 162 | 62 | 0 | 0 | 0 | 0 | 54 |
| tiff | primateria | 784 | 397 | 387 | 0 | 0 | 0 | 0 | 141 |
| tiff | image | 784 | 332 | 452 | 0 | 0 | 0 | 0 | 174 |
| ico | primateria | 224 | 92 | 132 | 0 | 0 | 0 | 0 | 179 |
| ico | image | 224 | 94 | 130 | 0 | 0 | 0 | 0 | 131 |
| pnm | primateria | 560 | 465 | 95 | 0 | 0 | 0 | 0 | 48 |
| pnm | image | 560 | 466 | 94 | 0 | 0 | 0 | 0 | 49 |
| qoi | primateria | 224 | 111 | 113 | 0 | 0 | 0 | 0 | 42 |
| qoi | image | 224 | 77 | 147 | 0 | 0 | 0 | 0 | 45 |
| tga | primateria | 560 | 431 | 129 | 0 | 0 | 0 | 0 | 56 |
| tga | image | 560 | 460 | 100 | 0 | 0 | 0 | 0 | 47 |
| wav | primateria | 560 | 454 | 106 | 0 | 0 | 0 | 0 | 43 |
| wav | symphonia | 560 | 450 | 110 | 0 | 0 | 0 | 0 | 48 |
| aiff | primateria | 448 | 355 | 93 | 0 | 0 | 0 | 0 | 273 |
| aiff | symphonia | 448 | 356 | 92 | 0 | 0 | 0 | 0 | 281 |
| flac | primateria | 224 | 154 | 70 | 0 | 0 | 0 | 0 | 43 |
| flac | symphonia | 224 | 188 | 36 | 0 | 0 | 0 | 0 | 43 |
| mp3 | primateria | 112 | 109 | 3 | 0 | 0 | 0 | 0 | 43 |
| mp3 | symphonia | 112 | 105 | 7 | 0 | 0 | 0 | 0 | 44 |
| vorbis | primateria | 112 | 1 | 111 | 0 | 0 | 0 | 0 | 41 |
| vorbis | symphonia | 112 | 1 | 111 | 0 | 0 | 0 | 0 | 41 |
| json | primateria | 113 | 8 | 105 | 0 | 0 | 0 | 0 | 43 |
| json | serde_json | 113 | 8 | 105 | 0 | 0 | 0 | 0 | 42 |
| yaml | primateria | 113 | 23 | 90 | 0 | 0 | 0 | 0 | 46 |
| yaml | serde_yaml | 113 | 23 | 90 | 0 | 0 | 0 | 0 | 610 |
| toml | primateria | 113 | 18 | 95 | 0 | 0 | 0 | 0 | 44 |
| toml | toml | 113 | 19 | 94 | 0 | 0 | 0 | 0 | 42 |
| csv | primateria | 336 | 132 | 204 | 0 | 0 | 0 | 0 | 44 |
| csv | csv | 336 | 53 | 283 | 0 | 0 | 0 | 0 | 46 |
| xml | primateria | 113 | 9 | 104 | 0 | 0 | 0 | 0 | 41 |
| xml | roxmltree | 113 | 11 | 102 | 0 | 0 | 0 | 0 | 46 |
