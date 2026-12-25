# Benchmarks: Primateria against the libraries people already use

Primateria writes its own readers and writers instead of wrapping existing ones. This page measures what that costs and what it buys, against the popular Rust crate for each format and, where one exists, the C library through Python. Every number here comes from [`compare/`](../compare/README.md) and can be reproduced with `compare/run.sh`.

A ratio is **Primateria's speed ÷ the other library's speed**: above 1 Primateria is faster, below 1 it is slower. 0.35× means Primateria runs at about a third of the other library's speed.

## The short answer

- **Faster? It depends on the format.** Against the popular Rust crates, Primateria is faster at YAML (2.5–4.5×), JSON5 (1.4–2.8×), writing TOML (4× and more), reading CSV (1.2–1.4×), PDF (1.5×), SVG (5×), BMP, TGA and WAV. It is slower at reading JPEG (0.25–0.37×), PNG (0.45–0.66×), FLAC, MP3, Vorbis and AAC (0.46–0.64×), XML (0.7×) and XLS (0.5×), at writing PNG and lossless WebP (0.08–0.19×) and CSV (0.2–0.3×), and at vCard, iCalendar, e-mail and MOBI (0.3–0.7×). HEIC decodes as fast as with libheif, and Opus 1.5× as fast as with libsndfile.
- **More reliable? As reliable, stricter, not more.** On 7508 hostile inputs no library panicked, hung, ran out of memory or crashed, Primateria included. Primateria passes all of toml-test 1.0 and PngSuite, 316 of 318 JSONTestSuite cases (it refuses duplicate keys on purpose) and fewer yaml-test-suite cases than `serde_yaml`, because it leaves out YAML tags, directives, complex keys and multiple documents.
- **Smaller and safer to embed? Yes.** Primateria needs 3 runtime crates, none with `unsafe` code. The 19 libraries it was compared with pull 190 crates, 95 of them with `unsafe` code. The CLI with the 63 formats that are on by default is 5.9 MB and the WASM module 4.9 MB.

## How it was measured

- **Machine:** GitHub's `ubuntu-24.04` runner with an AMD EPYC 9V74, Rust 1.100.1, release builds, on 2026-12-22. The `Compare` workflow ran twice at the same commit (`f501741`), and both runs got that processor: [the first](https://github.com/renan-aalmeida/primateria/actions/runs/51150680695), whose numbers are on this page, and [the second](https://github.com/renan-aalmeida/primateria/actions/runs/51150704333), which shows how much they move. Before 0.2.0 this page had numbers from an Intel i3-7100 with Windows, so the two do not compare one to one.
- **Rust libraries:** `image` 0.25.10 (without `rayon`, so one thread like Primateria), `resvg` 0.51.0, `icns` 0.5.0, `symphonia` 0.6.1, `hound` 3.5.1, `flacenc` 0.5.1, `serde_json` 1.0.157, `json5` 1.3.8, `serde_yaml` 0.9.34, `toml` 1.2.3, `csv` 1.4.0, `quick-xml` 0.42.0, `roxmltree` 0.21.3, `ical` 0.11.0, `calamine` 0.40.0, `pdf-extract` 0.12.1, `rtf-parser` 0.5.0, `mobi` 0.8.0 and `mail-parser` 1.0.6.
- **C libraries**, through Python 3.12.16: Pillow 13.0.0, libheif 1.23.7 (pillow-heif), libsndfile 1.2.2 (soundfile 0.14.0), CPython's `json` and `csv` modules, expat (`xml.etree`) and libyaml (PyYAML 6.0.5).
- **Inputs:** three Kodak photos (768×512) and kodim23 scaled to 3072×2048 ("large"), each made into every image format with ffmpeg and into HEIC (quality 80) with pillow-heif; an icon of 16 to 1024 pixels and a generated SVG drawing; 60 s of synthetic stereo music at 44.1 kHz in WAV, AIFF, FLAC, MP3 (192 kbit/s), Ogg Vorbis (q5), AAC (128 kbit/s, in M4A and alone), Apple Lossless and Opus (96 kbit/s, 48 kHz); 1 000 and 50 000 seeded records in JSON, JSON5, YAML, TOML, CSV, XML, vCard, iCalendar and XLS; one generated book of 76 052 words as PDF, RTF, MOBI and e-mail.
- **Same work:** same input bytes, one thread, decoded into memory and encoded back. Before timing, each case checks that both libraries produce the same pixels, samples, values or text; the difference goes in the row's note. Where the libraries do different work, the note says so (for example JPEG chroma subsampling or PNG compression level).
- **Timing:** 5 passes in one run of `run.sh`. Each pass runs every Rust crate and every C reference, a case for 0.6 s and at least 3 times; a case slower than 1 s gets 1 run. A cell is the median across passes.
- **Noise between the two runs:** of 187 ratios, 23 moved by more than 5% and 4 by more than 10%: XML decode of 50 000 records against `roxmltree` (0.68× and 0.94×), WAV encode against `hound` (6.9× and 5.9×), WAV decode against libsndfile (0.20× and 0.22×) and JSON decode of 50 000 records against CPython (1.75× and 1.92×). The averages below moved by at most 4%, but for audio encode against the Rust crates (1.89× and 1.74×).
- **Noise between processors is much larger.** Two runs of one commit on 2026-12-17, one on an Intel Xeon 8370C and one on an AMD EPYC 7763, disagreed by more than 5% in 114 of 156 ratios; the worst, WAV encode against libsndfile, was 8.5× on one and 36× on the other. On another machine, read a ratio here as an order of magnitude.

**What this does not cover:** one processor; single-threaded work only (Pillow, libvips and libjpeg-turbo can use more threads in real use); synthetic audio, data and documents; libjpeg-turbo, libvips and ffmpeg called directly. The data numbers against Python include building Python objects, so they compare Primateria with what a Python program gets, not with raw C. 33 formats are measured. The others, among them DOCX, XLSX, EPUB, Markdown, HTML and writing PDF, are listed with the reason in [`compare/README.md`](../compare/README.md#not-measured).

## Speed

Against the fastest popular Rust crate for each case. The average is a geometric mean, over the formats that have such a crate.

| Class | Op | Average | Range | Primateria faster at | Primateria slower at |
|---|---|---:|---|---|---|
| Image | decode | 0.78× | 0.25–4.99× | SVG 4.99× (`resvg`), BMP 2.1–2.4×, PNM 1.5×, TGA 1.25–1.37× | JPEG 0.25–0.37×, WebP lossless 0.28–0.38×, PNG 0.45–0.66×, TIFF 0.50–0.52×, GIF 0.56–0.60×, ICNS 0.61× (`icns`); lossy WebP 0.75–0.92×, QOI 0.83–0.86× |
| Image | encode | 0.53× | 0.02–8.13× | TGA 7.8–8.1× (`image` writes RLE), ICNS 4.0× (`icns`), TIFF 1.3–1.5× | PNM 0.02–0.04×, PNG 0.08–0.11× (zlib level 6 and a filter per row, against `image`'s fast deflate), WebP lossless 0.10–0.19×, QOI 0.69×, JPEG 0.71–0.74× (4:4:4 against `image`'s 4:2:2), BMP 0.88× |
| Audio | decode | 0.84× | 0.46–5.00× | WAV 5.0×, AIFF and Apple Lossless 1.06× (`symphonia`) | MP3 0.46×, AAC 0.51×, FLAC 0.58×, Vorbis 0.64× |
| Audio | encode | 1.89× | 0.52–6.86× | WAV 6.9× (`hound`) | FLAC 0.52× (`flacenc`) |
| Data | decode | 0.98× | 0.35–4.54× | YAML 3.8–4.5×, JSON5 1.35–1.51×, CSV 1.21–1.39×; on 1 000 and 50 000 records JSON is 0.92× and 1.92×, TOML 1.48× and 0.95× | iCalendar 0.35–0.44×, vCard 0.40–0.55× (`ical` leaves values as text), XLS 0.50–0.52× (`calamine` gives rows of cells, not records), XML 0.68–0.72× (`roxmltree`) |
| Data | encode | 0.92× without the `toml` outlier, 1.21× with it | 0.22–73.8× | TOML 4.0×, JSON5 2.6–2.8×, YAML 2.5–2.7×; the `toml` crate takes 2.5 s to write the 7.8 MB file (73.8×) | CSV 0.22–0.29×, iCalendar 0.42–0.49×, vCard 0.53–0.69×, JSON 0.57–0.90×, XML 0.74–0.78× |
| Document | decode | 0.54× | 0.30–1.45× | PDF 1.45× (`pdf-extract`) | e-mail 0.30× (`mail-parser`), MOBI 0.38× (`mobi` leaves the book's HTML unread), RTF 0.50× (`rtf-parser`) |

Against C libraries through Python:

| Class | Op | Average | Range | Note |
|---|---|---:|---|---|
| Image | decode | 0.85× | 0.24–9.0× | Pillow, and libheif for HEIC (0.84–1.07×); PNM 6–9×, PNG 1.16–1.50×, TGA and BMP 1.1–1.3×; WebP 0.47–0.66×, GIF 0.44–0.51×, JPEG (libjpeg-turbo) 0.27–0.42×, TIFF 0.24–0.26× |
| Image | encode | 0.97× | 0.07–11.6× | Pillow; lossless WebP 6.6–11.6× (libwebp method 4), TIFF 5–8×, PNG 4.2–5.2× at the same zlib level; lossy WebP 0.41–0.45×, PNM 0.19–0.26×, JPEG 0.07–0.08× (libjpeg-turbo, 4:2:0 against Primateria's 4:4:4) |
| Audio | decode | 0.78× | 0.20–1.48× | libsndfile; Opus 1.48×, AIFF 1.35×, Vorbis 1.19×, FLAC 0.86×, MP3 0.57×, WAV 0.20× |
| Audio | encode | 0.90× | 0.07–4.1× | libsndfile; AIFF 4.1×, WAV 2.5×, FLAC 0.07× |
| Data | decode and encode | – | 1.16–95× | CPython `json` 1.2–2.0×, `csv` 2.0–6.8×, expat 2.8–4.0×; PyYAML with libyaml 36–95×, because PyYAML builds the tree in Python |

The PNG and WebP encode cases are smooth photos, which Primateria's PNG encoder compresses with a faster setting. Detailed photos such as kodim01 and kodim05 are not in these tables: when that setting was added, they took about twice as long per pixel as kodim23.

### Output size of the encoders

Speed means little if the file is bigger. Bytes written for the same image or sound:

| Encoder | kodim23 (768×512) | large (3072×2048) |
|---|---:|---:|
| PNG: Primateria | 568 634 | 4 648 192 |
| PNG: `image` | 598 913 | 5 559 101 |
| PNG: Pillow | 560 949 | 4 668 926 |
| WebP lossless: Primateria (after 0.2.0) | 458 744 | 3 347 740 |
| WebP lossless: `image` | 494 004 | 4 365 966 |
| WebP lossless: Pillow (libwebp) | 426 338 | 3 302 744 |
| WebP lossy, quality 80: Primateria | 30 504 | 163 288 |
| WebP lossy, quality 80: Pillow (libwebp) | 29 232 | 170 132 |
| FLAC, 60 s stereo: Primateria | 4 676 503 | |
| FLAC: `flacenc` | 4 385 556 | |
| FLAC: libsndfile | 4 347 376 | |

Primateria's PNG is within 1.5% of Pillow's and smaller than `image`'s: it writes the smallest colour type that holds the pixels exactly and gives each row the filter libpng's heuristic picks, at zlib level 6 or, for smooth photos, the faster setting. Its lossless WebP files are 7–23% smaller than `image`'s and 1–8% bigger than libwebp's; those two sizes are from the code after 0.2.0, which the speeds on this page do not cover: on one PC it took 2–18% longer than 0.2.0 on kodim23 and 22–24% on large. Its FLAC encoder uses fixed predictors only, no LPC, so files are 7–8% bigger.

### Peak memory

Peak heap during one call, from a counting allocator (Rust libraries only).

- **Images, Primateria uses more:** PNG decode of the large photo 71 MB against 19 MB for `image`, TIFF 78 against 38 MB, JPEG encode 21 against 1.3 MB, lossless WebP encode 84 against 34 MB.
- **Audio, Primateria uses less:** WAV, AIFF and MP3 decode 10.6–10.7 MB against 19–20 MB for `symphonia`; FLAC encode 6 against 64 MB for `flacenc`.
- **Data, mostly less:** YAML decode of 50 000 records 45 against 309 MB for `serde_yaml`, TOML 79 against 303 MB, XML 32 against 61 MB for `roxmltree`; but CSV 22 against 11 MB for `csv`, and iCalendar 82 against 39 MB for `ical`.
- **Documents, mostly more:** PDF 4.7 against 1.3 MB for `pdf-extract`, MOBI 4.1 against 0.7 MB, e-mail 2.1 against 0.6 MB; RTF 1.2 against 3.1 MB.

## Reliability

| Suite | Primateria | Popular crate |
|---|---:|---:|
| PngSuite | 176 / 176 | `image` 176 / 176 |
| JSONTestSuite | 316 / 318 (2 duplicate-key cases refused by design) | `serde_json` 318 / 318 |
| toml-test 1.0 | 717 / 717 | `toml` 708 / 717 (its 9 wrong accepts are valid TOML 1.1, which it implements) |
| yaml-test-suite | 279 / 402 (89 use features Primateria leaves out; 34 wrong) | `serde_yaml` 317 / 402 |

7508 hostile inputs (truncated, byte-flipped and size-field-bombed copies of the corpus, and a 100 000-deep nesting file per data format), each decoded in a child process with a 1 GiB heap cap and a 5 s timeout: **0 panics, timeouts, over-memory or crashes for every library**. The test separates the libraries only by what they accept. Primateria checks every PNG chunk's CRC and so rejects all 1008 damaged PNGs, where `image` decodes 50 of them; it rejects 267 of 448 damaged JPEGs, where `image` decodes 350 with missing data filled in. The formats added in 0.2.0 are not in this test; each has a `cargo-fuzz` target instead.

## Footprint

| | Primateria | The 19 libraries it was compared with |
|---|---:|---:|
| Runtime dependencies (no proc-macros, on Linux) | 3: `adler2`, `miniz_oxide`, `thiserror` | 190 |
| Crates with `unsafe` code (comments not counted) | 0 | 95, with 11 168 lines |
| CLI binary (Windows), the 63 formats on by default (after 0.2.1) | 5.9 MB | – |
| WASM module (`wasm32-unknown-unknown`, release, no `wasm-opt`), the same 63 formats (after 0.2.1) | 4.9 MB | – |

## Where Primateria loses, and why

1. **JPEG, 3–4× slower to decode:** a scalar integer IDCT per 8×8 block, with no SIMD. Writing is 13–14× slower than libjpeg-turbo.
2. **PNG and lossless WebP encode, 5–12× slower than `image`:** PNG compresses at zlib level 6, or a faster setting for smooth photos, and picks a filter per row, where `image` uses fast deflate; WebP tries 14 predictors per 16×16 block and searches for LZ77 matches, where `image` uses one predictor for the whole image and codes only runs of one pixel. Both files are smaller than `image`'s.
3. **Image memory, 2–4× more:** the PNG decoder holds the compressed data, the whole inflated stream and the RGBA output at once. TIFF also peaks at about twice `image`; its cause was not measured.
4. **FLAC, MP3, Vorbis and AAC decode, 1.6–2.2× slower:** not profiled further; for MP3 a Huffman lookahead table gave no measurable gain.
5. **XML decode, 1.4–1.5× slower than `roxmltree`:** Primateria builds a tree of maps and allocates an owned `@name` key for every attribute (370 000 allocations for records-50k); `roxmltree` keeps its nodes and attributes in flat arrays.
6. **E-mail, MOBI, RTF, XLS, vCard and iCalendar, 1.5–3.3× slower:** new in 0.2.0 and not profiled. Part of it is work the other library leaves to its caller, as the notes in the tables say.
7. **CSV encode 3–5× slower, JSON encode up to 1.8×, PNM encode 23–40×:** not profiled. PNM still writes 380 million pixels a second.

## Reproduce

```bash
compare/fetch.sh    # photos, conformance suites, Python venv
compare/inputs.sh   # inputs made from them
compare/run.sh      # about 26 minutes on GitHub's runner; writes compare/results/report.md
```

Or run the `Compare` workflow on GitHub Actions: the same three scripts on `ubuntu-24.04`, with the report in the run summary.

`compare/README.md` has the rules and the step-by-step commands. The tables below are `results/report.md` from the first run described above, but for the two yaml-test-suite rows. On Linux the harness followed the links in the suite's `name/` folder and counted 333 of its 402 cases twice; those rows come from a run of the corrected harness on the same code.

## Full tables

Measured on:

    date: 2026-12-22T19:39Z
    cpu: AMD EPYC 9V74 80-Core Processor
    os: Linux 7.0.0-1020-azure
    rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
    python: 3.12.16 Pillow 13.0.0 libheif 1.23.7 soundfile 0.14.0 libsndfile 1.2.2
    system python: 3.12.16 PyYAML 6.0.5 libyaml True
    crates: calamine 0.40.0 csv 1.4.0 flacenc 0.5.1 hound 3.5.1 ical 0.11.0 icns 0.5.0 image 0.25.10 json5 1.3.8 mail-parser 1.0.6 mobi 0.8.0 pdf-extract 0.12.1 quick-xml 0.42.0 resvg 0.51.0 roxmltree 0.21.3 rtf-parser 0.5.0 serde_json 1.0.157 serde_yaml 0.9.34+deprecated symphonia 0.6.1 toml 1.2.3+spec-1.1.0

### Speed: image

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| png | decode | kodim01 | 44.8 MP/s | 83.6 MP/s (image) | 0.54× | 38.6 MP/s (c:pillow) | **1.16×** | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim01 | 95.3 MP/s | 255.8 MP/s (image) | 0.37× | 229.6 MP/s (c:pillow) | 0.42× | 2.2 MB | 1.4 MB | max diff 13 mean 0.245 |
| webp | decode | kodim01.lossy | 31.7 MP/s | 34.4 MP/s (image) | 0.92× | 49.3 MP/s (c:pillow) | 0.64× | 2.2 MB | 2.0 MB | max diff 0 mean 0.000 |
| webp | decode | kodim01.lossless | 19.4 MP/s | 51.1 MP/s (image) | 0.38× | 38.0 MP/s (c:pillow) | 0.51× | 3.1 MB | 2.8 MB | exact |
| bmp | decode | kodim01 | 1362.6 MP/s | 568.2 MP/s (image) | **2.40×** | 1189.9 MP/s (c:pillow) | **1.15×** | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim01 | 68.7 MP/s | 123.1 MP/s (image) | 0.56× | 155.1 MP/s (c:pillow) | 0.44× | 2.6 MB | 2.0 MB | exact |
| tiff | decode | kodim01 | 26.3 MP/s | 51.5 MP/s (image) | 0.51× | 99.9 MP/s (c:pillow) | 0.26× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim01 | 163.8 MP/s | 196.9 MP/s (image) | 0.83× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim01 | 731.1 MP/s | 540.9 MP/s (image) | **1.35×** | 563.6 MP/s (c:pillow) | **1.30×** | 1.2 MB | 1.2 MB | exact |
| pnm | decode | kodim01 | 15781.7 MP/s | 10666.7 MP/s (image) | **1.48×** | 1752.1 MP/s (c:pillow) | **9.01×** | 1.2 MB | 1.2 MB | exact |
| png | decode | kodim05 | 61.2 MP/s | 92.5 MP/s (image) | 0.66× | 46.4 MP/s (c:pillow) | **1.32×** | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim05 | 92.5 MP/s | 250.2 MP/s (image) | 0.37× | 230.5 MP/s (c:pillow) | 0.40× | 2.2 MB | 1.4 MB | max diff 32 mean 0.573 |
| webp | decode | kodim05.lossy | 32.1 MP/s | 35.4 MP/s (image) | 0.91× | 48.9 MP/s (c:pillow) | 0.66× | 2.2 MB | 2.0 MB | max diff 0 mean 0.000 |
| webp | decode | kodim05.lossless | 18.0 MP/s | 52.5 MP/s (image) | 0.34× | 38.0 MP/s (c:pillow) | 0.47× | 3.1 MB | 2.9 MB | exact |
| bmp | decode | kodim05 | 1360.3 MP/s | 568.6 MP/s (image) | **2.39×** | 1183.3 MP/s (c:pillow) | **1.15×** | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim05 | 69.7 MP/s | 123.6 MP/s (image) | 0.56× | 151.8 MP/s (c:pillow) | 0.46× | 2.6 MB | 2.0 MB | exact |
| tiff | decode | kodim05 | 24.7 MP/s | 47.7 MP/s (image) | 0.52× | 101.5 MP/s (c:pillow) | 0.24× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim05 | 167.1 MP/s | 196.7 MP/s (image) | 0.85× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim05 | 784.1 MP/s | 573.9 MP/s (image) | **1.37×** | 587.6 MP/s (c:pillow) | **1.33×** | 1.2 MB | 1.2 MB | exact |
| pnm | decode | kodim05 | 15661.6 MP/s | 10481.6 MP/s (image) | **1.49×** | 1782.4 MP/s (c:pillow) | **8.79×** | 1.2 MB | 1.2 MB | exact |
| png | decode | kodim23 | 77.5 MP/s | 122.2 MP/s (image) | 0.63× | 51.8 MP/s (c:pillow) | **1.50×** | 5.0 MB | 1.5 MB | exact |
| jpeg | decode | kodim23 | 129.5 MP/s | 441.0 MP/s (image) | 0.29× | 377.3 MP/s (c:pillow) | 0.34× | 2.2 MB | 1.4 MB | max diff 38 mean 0.358 |
| webp | decode | kodim23.lossy | 41.8 MP/s | 52.1 MP/s (image) | 0.80× | 75.2 MP/s (c:pillow) | 0.56× | 2.2 MB | 1.8 MB | max diff 0 mean 0.000 |
| webp | decode | kodim23.lossless | 19.5 MP/s | 56.5 MP/s (image) | 0.35× | 39.4 MP/s (c:pillow) | 0.50× | 3.1 MB | 2.9 MB | exact |
| bmp | decode | kodim23 | 1361.1 MP/s | 568.1 MP/s (image) | **2.40×** | 1175.1 MP/s (c:pillow) | **1.16×** | 1.6 MB | 1.2 MB | exact |
| gif | decode | kodim23 | 85.8 MP/s | 149.5 MP/s (image) | 0.57× | 168.4 MP/s (c:pillow) | 0.51× | 2.4 MB | 2.0 MB | exact |
| tiff | decode | kodim23 | 24.1 MP/s | 48.2 MP/s (image) | 0.50× | 97.0 MP/s (c:pillow) | 0.25× | 4.9 MB | 2.4 MB | exact |
| qoi | decode | kodim23 | 154.7 MP/s | 179.0 MP/s (image) | 0.86× | – | – | 1.2 MB | 1.2 MB | exact |
| tga | decode | kodim23 | 470.7 MP/s | 362.4 MP/s (image) | **1.30×** | 387.0 MP/s (c:pillow) | **1.22×** | 1.2 MB | 1.2 MB | exact |
| pnm | decode | kodim23 | 15762.7 MP/s | 10501.2 MP/s (image) | **1.50×** | 1776.6 MP/s (c:pillow) | **8.87×** | 1.2 MB | 1.2 MB | exact |
| png | decode | large | 62.3 MP/s | 138.7 MP/s (image) | 0.45× | 45.9 MP/s (c:pillow) | **1.36×** | 71.3 MB | 19.2 MB | exact |
| jpeg | decode | large | 150.2 MP/s | 596.2 MP/s (image) | 0.25× | 555.6 MP/s (c:pillow) | 0.27× | 34.6 MB | 19.7 MB | max diff 25 mean 0.084 |
| webp | decode | large.lossy | 47.2 MP/s | 63.4 MP/s (image) | 0.75× | 74.2 MP/s (c:pillow) | 0.64× | 34.6 MB | 29.2 MB | max diff 0 mean 0.000 |
| webp | decode | large.lossless | 26.6 MP/s | 96.8 MP/s (image) | 0.28× | 48.4 MP/s (c:pillow) | 0.55× | 50.3 MB | 44.5 MB | exact |
| bmp | decode | large | 1161.8 MP/s | 552.1 MP/s (image) | **2.10×** | 1048.6 MP/s (c:pillow) | **1.11×** | 25.2 MB | 18.9 MB | exact |
| gif | decode | large | 90.9 MP/s | 150.9 MP/s (image) | 0.60× | 178.3 MP/s (c:pillow) | 0.51× | 37.8 MB | 31.5 MB | exact |
| tiff | decode | large | 23.2 MP/s | 46.4 MP/s (image) | 0.50× | 98.3 MP/s (c:pillow) | 0.24× | 77.6 MB | 37.8 MB | exact |
| qoi | decode | large | 164.4 MP/s | 195.3 MP/s (image) | 0.84× | – | – | 18.9 MB | 18.9 MB | exact |
| tga | decode | large | 325.3 MP/s | 260.6 MP/s (image) | **1.25×** | 283.5 MP/s (c:pillow) | **1.15×** | 18.9 MB | 18.9 MB | exact |
| pnm | decode | large | 8767.4 MP/s | 5790.1 MP/s (image) | **1.51×** | 1457.8 MP/s (c:pillow) | **6.01×** | 18.9 MB | 18.9 MB | exact |
| png | encode | kodim23 | 14.2 MP/s | 170.4 MP/s (image) | 0.08× | 2.7 MP/s (c:pillow) | **5.18×** | 4.8 MB | 2.1 MB | primateria: round trip exact / zlib level 6; one probe if smooth / adaptive filter / smallest colour type; image: round trip exact / fast deflate / adaptive filter; c:pillow: round trip exact / zlib level 6 / adaptive filter |
| jpeg | encode | kodim23 | 31.6 MP/s | 44.3 MP/s (image) | 0.71× | 442.6 MP/s (c:pillow) | 0.07× | 1.4 MB | 0.2 MB | primateria: q90 4:4:4; image: q90 4:2:2; c:pillow: q90 4:2:0 |
| webp | encode | kodim23 | 13.6 MP/s | 140.1 MP/s (image) | 0.10× | 2.1 MP/s (c:pillow) | **6.60×** | 7.1 MB | 2.1 MB | primateria: round trip exact / lossless / subtract green + predictor; image: round trip exact / lossless; c:pillow: round trip exact / libwebp method 4 |
| bmp | encode | kodim23 | 594.7 MP/s | 671.3 MP/s (image) | 0.89× | 1191.4 MP/s (c:pillow) | 0.50× | 1.6 MB | 2.1 MB | primateria: round trip exact / 32 bpp; image: round trip exact / 24 bpp; c:pillow: round trip exact / 24 bpp |
| tiff | encode | kodim23 | 11837.1 MP/s | 7768.8 MP/s (image) | **1.52×** | 1543.8 MP/s (c:pillow) | **7.67×** | 1.6 MB | 2.0 MB | primateria: round trip exact / uncompressed / RGBA; image: round trip exact / uncompressed; c:pillow: round trip exact / uncompressed |
| qoi | encode | kodim23 | 105.2 MP/s | 152.3 MP/s (image) | 0.69× | – | – | 1.6 MB | 2.2 MB | primateria: round trip exact; image: round trip exact |
| tga | encode | kodim23 | 838.6 MP/s | 107.9 MP/s (image) | **7.77×** | 1293.6 MP/s (c:pillow) | 0.65× | 2.4 MB | 3.3 MB | primateria: round trip exact / uncompressed; image: round trip exact / RLE; c:pillow: round trip exact / uncompressed |
| pnm | encode | kodim23 | 385.6 MP/s | 15500.5 MP/s (image) | 0.02× | 2047.3 MP/s (c:pillow) | 0.19× | 2.4 MB | 1.2 MB | primateria: round trip exact / P6; image: round trip exact / P7 PAM; c:pillow: round trip exact / P6 |
| webp | encode | kodim23.lossy | 6.5 MP/s | – | – | 14.6 MP/s (c:pillow) | 0.45× | 3.4 MB | – | primateria: q80 / 30504 bytes; c:pillow: q80; libwebp method 4 / 29232 bytes |
| png | encode | large | 15.9 MP/s | 145.5 MP/s (image) | 0.11× | 3.8 MP/s (c:pillow) | **4.15×** | 56.7 MB | 18.1 MB | primateria: round trip exact / zlib level 6; one probe if smooth / adaptive filter / smallest colour type; image: round trip exact / fast deflate / adaptive filter; c:pillow: round trip exact / zlib level 6 / adaptive filter |
| jpeg | encode | large | 36.5 MP/s | 49.3 MP/s (image) | 0.74× | 466.4 MP/s (c:pillow) | 0.08× | 20.7 MB | 1.3 MB | primateria: q90 4:4:4; image: q90 4:2:2; c:pillow: q90 4:2:0 |
| webp | encode | large | 21.1 MP/s | 109.1 MP/s (image) | 0.19× | 1.8 MP/s (c:pillow) | **11.56×** | 84.3 MB | 33.6 MB | primateria: round trip exact / lossless / subtract green + predictor; image: round trip exact / lossless; c:pillow: round trip exact / libwebp method 4 |
| bmp | encode | large | 566.3 MP/s | 641.9 MP/s (image) | 0.88× | 848.0 MP/s (c:pillow) | 0.67× | 25.2 MB | 33.6 MB | primateria: round trip exact / 32 bpp; image: round trip exact / 24 bpp; c:pillow: round trip exact / 24 bpp |
| tiff | encode | large | 5954.1 MP/s | 4642.2 MP/s (image) | **1.28×** | 1170.4 MP/s (c:pillow) | **5.09×** | 25.2 MB | 32.1 MB | primateria: round trip exact / uncompressed / RGBA; image: round trip exact / uncompressed; c:pillow: round trip exact / uncompressed |
| qoi | encode | large | 117.6 MP/s | 169.3 MP/s (image) | 0.69× | – | – | 25.2 MB | 32.1 MB | primateria: round trip exact; image: round trip exact |
| tga | encode | large | 770.3 MP/s | 94.7 MP/s (image) | **8.13×** | 838.8 MP/s (c:pillow) | 0.92× | 37.7 MB | 52.4 MB | primateria: round trip exact / uncompressed; image: round trip exact / RLE; c:pillow: round trip exact / uncompressed |
| pnm | encode | large | 377.5 MP/s | 8821.9 MP/s (image) | 0.04× | 1435.5 MP/s (c:pillow) | 0.26× | 37.7 MB | 18.9 MB | primateria: round trip exact / P6; image: round trip exact / P7 PAM; c:pillow: round trip exact / P6 |
| webp | encode | large.lossy | 7.2 MP/s | – | – | 17.7 MP/s (c:pillow) | 0.41× | 53.7 MB | – | primateria: q80 / 163288 bytes; c:pillow: q80; libwebp method 4 / 170132 bytes |
| heic | decode | kodim01 | 15.3 MP/s | – | – | 14.9 MP/s (c:libheif) | **1.02×** | 2.4 MB | – |  |
| heic | decode | kodim05 | 15.1 MP/s | – | – | 14.5 MP/s (c:libheif) | **1.05×** | 2.4 MB | – |  |
| heic | decode | kodim23 | 16.9 MP/s | – | – | 15.8 MP/s (c:libheif) | **1.07×** | 2.4 MB | – |  |
| heic | decode | large | 27.9 MP/s | – | – | 33.3 MP/s (c:libheif) | 0.84× | 37.8 MB | – |  |
| svg | decode | drawing | 5.6 MP/s | 1.1 MP/s (resvg) | **4.99×** | – | – | 7.1 MB | 6.7 MB | max diff 85 mean 0.661 |
| icns | decode | icon | 83.2 MP/s | 135.7 MP/s (icns) | 0.61× | – | – | 11.5 MB | 5.1 MB | exact |
| icns | encode | icon | 15.2 MP/s | 3.8 MP/s (icns) | **4.00×** | – | – | 14.3 MB | 2.8 MB | primateria: round trip exact; icns: round trip exact |

- image decode, Primateria ÷ Rust crates: **0.78×** (geometric mean of 42 cases; above 1 Primateria is faster)
- image encode, Primateria ÷ Rust crates: **0.53×** (geometric mean of 17 cases; above 1 Primateria is faster)
- image decode, Primateria ÷ C via Python: **0.85×** (geometric mean of 40 cases; above 1 Primateria is faster)
- image encode, Primateria ÷ C via Python: **0.97×** (geometric mean of 16 cases; above 1 Primateria is faster)

### Speed: audio

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| wav | decode | music | 3031.9 M samples/s | 606.0 M samples/s (symphonia) | **5.00×** | 15457.2 M samples/s (c:libsndfile) | 0.20× | 10.6 MB | 19.0 MB | exact vs symphonia; hound exact vs primateria |
| aiff | decode | music | 608.6 M samples/s | 573.9 M samples/s (symphonia) | **1.06×** | 451.9 M samples/s (c:libsndfile) | **1.35×** | 10.6 MB | 19.0 MB | exact vs symphonia; libsndfile exact vs wav |
| flac | decode | music | 85.7 M samples/s | 148.6 M samples/s (symphonia) | 0.58× | 99.8 M samples/s (c:libsndfile) | 0.86× | 18.9 MB | 19.0 MB | exact vs symphonia; libsndfile exact vs wav |
| mp3 | decode | music | 46.7 M samples/s | 102.2 M samples/s (symphonia) | 0.46× | 81.5 M samples/s (c:libsndfile) | 0.57× | 10.7 MB | 19.7 MB | max diff 1 LSB vs symphonia; sample counts match; libsndfile frames 2646000 vs wav 2646000 |
| vorbis | decode | music | 72.0 M samples/s | 112.5 M samples/s (symphonia) | 0.64× | 60.3 M samples/s (c:libsndfile) | **1.19×** | 12.6 MB | 15.9 MB | max diff 1 LSB vs symphonia; sample counts match; libsndfile frames 2646000 vs wav 2646000 |
| m4a | decode | music | 69.5 M samples/s | 135.5 M samples/s (symphonia) | 0.51× | – | – | 12.0 MB | 16.9 MB | max diff 1 LSB vs symphonia; sample counts match; symphonia keeps 2048 samples of silence first |
| m4a | decode | music.alac | 47.7 M samples/s | 45.1 M samples/s (symphonia) | **1.06×** | – | – | 16.8 MB | 16.9 MB | exact vs symphonia |
| aac | decode | music | 69.8 M samples/s | 135.2 M samples/s (symphonia) | 0.52× | – | – | 10.7 MB | 16.9 MB | max diff 1 LSB vs symphonia; sample counts match |
| opus | decode | music | 27.0 M samples/s | – | – | 18.2 M samples/s (c:libsndfile) | **1.48×** | 13.6 MB | – | primateria frames 2880000 at 48000 Hz; libsndfile frames 2880000 at 48 kHz |
| wav | encode | music | 16481.9 M samples/s | 2401.7 M samples/s (hound) | **6.86×** | 6562.9 M samples/s (c:libsndfile) | **2.51×** | 10.6 MB | 21.2 MB | primateria round trip exact; hound round trip exact; libsndfile round trip exact |
| flac | encode | music | 5.8 M samples/s | 11.1 M samples/s (flacenc) | 0.52× | 79.8 M samples/s (c:libsndfile) | 0.07× | 6.0 MB | 64.1 MB | primateria round trip exact; size 4676503 vs flacenc 4385556; flacenc symphonia cannot read it (unexpected end of file); round trip exact with primateria; libsndfile round trip exact |
| aiff | encode | music | 1801.8 M samples/s | – | – | 440.7 M samples/s (c:libsndfile) | **4.09×** | 10.6 MB | – | primateria round trip exact; libsndfile round trip exact |

- audio decode, Primateria ÷ Rust crates: **0.84×** (geometric mean of 8 cases; above 1 Primateria is faster)
- audio encode, Primateria ÷ Rust crates: **1.89×** (geometric mean of 2 cases; above 1 Primateria is faster)
- audio decode, Primateria ÷ C via Python: **0.78×** (geometric mean of 6 cases; above 1 Primateria is faster)
- audio encode, Primateria ÷ C via Python: **0.90×** (geometric mean of 3 cases; above 1 Primateria is faster)

### Speed: data

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| json | decode | records-1k | 143.0 MB/s | 155.9 MB/s (serde_json) | 0.92× | 123.0 MB/s (c:cpython-json) | **1.16×** | 0.9 MB | 1.5 MB | same values; compact: CPython's C encoder only runs without indent |
| json | encode | records-1k | 230.1 MB/s | 402.3 MB/s (serde_json) | 0.57× | 119.2 MB/s (c:cpython-json) | **1.93×** | 0.3 MB | 0.3 MB | both indent 2; round trip same; compact: CPython's C encoder only runs without indent |
| yaml | decode | records-1k | 86.4 MB/s | 22.5 MB/s (serde_yaml) | **3.84×** | 2.4 MB/s (c:libyaml) | **35.84×** | 0.9 MB | 5.3 MB | same values; libyaml parses and emits; PyYAML builds the tree in Python |
| yaml | encode | records-1k | 120.2 MB/s | 48.1 MB/s (serde_yaml) | **2.50×** | 2.5 MB/s (c:libyaml) | **47.50×** | 0.3 MB | 0.3 MB | round trip same; libyaml parses and emits; PyYAML builds the tree in Python |
| toml | decode | records-1k | 65.8 MB/s | 44.3 MB/s (toml) | **1.48×** | – | – | 1.5 MB | 6.0 MB | same values |
| toml | encode | records-1k | 329.9 MB/s | 83.0 MB/s (toml) | **3.97×** | – | – | 0.3 MB | 0.3 MB | round trip same |
| csv | decode | records-1k | 439.0 MB/s | 314.7 MB/s (csv) | **1.39×** | 78.5 MB/s (c:cpython-csv) | **5.59×** | 0.4 MB | 0.2 MB | csv keeps each row in one buffer and the header once; same values |
| csv | encode | records-1k | 169.5 MB/s | 759.8 MB/s (csv) | 0.22× | 84.5 MB/s (c:cpython-csv) | **2.01×** | 0.1 MB | 0.1 MB | round trip same |
| xml | decode | records-1k | 162.9 MB/s | 226.7 MB/s (roxmltree) | 0.72× | 58.4 MB/s (c:expat) | **2.79×** | 0.6 MB | 1.2 MB | roxmltree borrows its text from the input; same values |
| xml | encode | records-1k | 257.6 MB/s | 348.5 MB/s (quick-xml) | 0.74× | – | – | 0.3 MB | 0.3 MB | quick-xml writes the roxmltree tree; both indent 2; round trip same |
| json5 | decode | records-1k | 119.0 MB/s | 88.2 MB/s (json5) | **1.35×** | – | – | 0.9 MB | 1.5 MB | same values |
| json5 | encode | records-1k | 211.2 MB/s | 80.5 MB/s (json5) | **2.62×** | – | – | 0.3 MB | 0.3 MB | json5 writes 5.0 as 5; round trip primateria same json5 differs |
| vcf | decode | records-1k | 49.8 MB/s | 91.4 MB/s (ical) | 0.55× | – | – | 2.2 MB | 1.3 MB | ical leaves values as text; same values |
| vcf | encode | records-1k | 72.7 MB/s | 105.7 MB/s (ical) | 0.69× | – | – | 0.6 MB | 0.4 MB | round trip same |
| ics | decode | records-1k | 50.1 MB/s | 114.1 MB/s (ical) | 0.44× | – | – | 2.2 MB | 0.8 MB | ical leaves values as text; same values |
| ics | encode | records-1k | 62.6 MB/s | 127.2 MB/s (ical) | 0.49× | – | – | 0.6 MB | 0.6 MB | round trip same |
| json | decode | records-50k | 124.0 MB/s | 64.6 MB/s (serde_json) | **1.92×** | 71.1 MB/s (c:cpython-json) | **1.75×** | 46.3 MB | 74.1 MB | same values; compact: CPython's C encoder only runs without indent |
| json | encode | records-50k | 226.0 MB/s | 252.4 MB/s (serde_json) | 0.90× | 115.2 MB/s (c:cpython-json) | **1.96×** | 16.8 MB | 16.8 MB | both indent 2; round trip same; compact: CPython's C encoder only runs without indent |
| yaml | decode | records-50k | 79.0 MB/s | 17.4 MB/s (serde_yaml) | **4.54×** | 0.9 MB/s (c:libyaml) | **87.23×** | 44.5 MB | 308.8 MB | same values; libyaml parses and emits; PyYAML builds the tree in Python |
| yaml | encode | records-50k | 124.5 MB/s | 46.8 MB/s (serde_yaml) | **2.66×** | 1.3 MB/s (c:libyaml) | **94.90×** | 8.4 MB | 8.4 MB | round trip same; libyaml parses and emits; PyYAML builds the tree in Python |
| toml | decode | records-50k | 29.5 MB/s | 31.2 MB/s (toml) | 0.95× | – | – | 78.5 MB | 303.4 MB | same values |
| toml | encode | records-50k | 235.3 MB/s | 3.2 MB/s (toml) | **73.81×** | – | – | 8.4 MB | 17.6 MB | round trip same |
| csv | decode | records-50k | 368.6 MB/s | 305.7 MB/s (csv) | **1.21×** | 54.0 MB/s (c:cpython-csv) | **6.82×** | 21.7 MB | 10.9 MB | csv keeps each row in one buffer and the header once; same values |
| csv | encode | records-50k | 162.5 MB/s | 562.2 MB/s (csv) | 0.29× | 81.5 MB/s (c:cpython-csv) | **2.00×** | 4.2 MB | 4.2 MB | round trip same |
| xml | decode | records-50k | 148.4 MB/s | 218.5 MB/s (roxmltree) | 0.68× | 37.1 MB/s (c:expat) | **4.00×** | 31.5 MB | 60.5 MB | roxmltree borrows its text from the input; same values |
| xml | encode | records-50k | 256.4 MB/s | 326.9 MB/s (quick-xml) | 0.78× | – | – | 20.4 MB | 18.9 MB | quick-xml writes the roxmltree tree; both indent 2; round trip same |
| json5 | decode | records-50k | 105.4 MB/s | 70.0 MB/s (json5) | **1.51×** | – | – | 46.3 MB | 74.1 MB | same values |
| json5 | encode | records-50k | 210.0 MB/s | 74.8 MB/s (json5) | **2.81×** | – | – | 16.8 MB | 16.8 MB | json5 writes 5.0 as 5; round trip primateria same json5 differs |
| vcf | decode | records-50k | 32.9 MB/s | 81.4 MB/s (ical) | 0.40× | – | – | 80.8 MB | 67.1 MB | ical leaves values as text; same values |
| vcf | encode | records-50k | 56.1 MB/s | 105.9 MB/s (ical) | 0.53× | – | – | 28.5 MB | 12.5 MB | round trip same |
| ics | decode | records-50k | 35.1 MB/s | 99.7 MB/s (ical) | 0.35× | – | – | 82.3 MB | 39.2 MB | ical leaves values as text; same values |
| ics | encode | records-50k | 53.5 MB/s | 127.8 MB/s (ical) | 0.42× | – | – | 28.2 MB | 21.3 MB | round trip same |
| xls | decode | records-1k | 89.5 MB/s | 171.8 MB/s (calamine) | 0.52× | – | – | 0.9 MB | 0.7 MB | same values; calamine gives rows of cells; not records |
| xls | decode | records-50k | 66.9 MB/s | 132.7 MB/s (calamine) | 0.50× | – | – | 36.9 MB | 42.6 MB | same values; calamine gives rows of cells; not records |

- data decode, Primateria ÷ Rust crates: **0.98×** (geometric mean of 18 cases; above 1 Primateria is faster)
- data encode, Primateria ÷ Rust crates: **1.21×** (geometric mean of 16 cases; above 1 Primateria is faster)
- data decode, Primateria ÷ C via Python: **6.37×** (geometric mean of 8 cases; above 1 Primateria is faster)
- data encode, Primateria ÷ C via Python: **6.39×** (geometric mean of 6 cases; above 1 Primateria is faster)

### Speed: document

| Format | Op | Input | Primateria | Rust crate | Primateria ÷ Rust | C via Python | Primateria ÷ C | Peak Primateria | Peak Rust | Note |
|---|---|---|---:|---|---:|---|---:|---:|---:|---|
| pdf | decode | book | 3.3 MB/s | 2.3 MB/s (pdf-extract) | **1.45×** | – | – | 4.7 MB | 1.3 MB | same text |
| rtf | decode | book | 55.8 MB/s | 112.3 MB/s (rtf-parser) | 0.50× | – | – | 1.2 MB | 3.1 MB | same text; rtf-parser puts nothing between paragraphs and loses the second of two accented letters in a row |
| mobi | decode | book | 25.5 MB/s | 67.3 MB/s (mobi) | 0.38× | – | – | 4.1 MB | 0.7 MB | same text; mobi leaves the HTML unread |
| eml | decode | book | 283.2 MB/s | 940.2 MB/s (mail-parser) | 0.30× | – | – | 2.1 MB | 0.6 MB | same text |

- document decode, Primateria ÷ Rust crates: **0.54×** (geometric mean of 4 cases; above 1 Primateria is faster)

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
| png | primateria | 1008 | 0 | 1008 | 0 | 0 | 0 | 0 | 3 |
| png | image | 1008 | 50 | 958 | 0 | 0 | 0 | 0 | 3 |
| jpeg | primateria | 448 | 181 | 267 | 0 | 0 | 0 | 0 | 3 |
| jpeg | image | 448 | 350 | 98 | 0 | 0 | 0 | 0 | 3 |
| webp | primateria | 448 | 188 | 260 | 0 | 0 | 0 | 0 | 3 |
| webp | image | 448 | 191 | 257 | 0 | 0 | 0 | 0 | 3 |
| bmp | primateria | 336 | 275 | 61 | 0 | 0 | 0 | 0 | 3 |
| bmp | image | 336 | 275 | 61 | 0 | 0 | 0 | 0 | 3 |
| gif | primateria | 224 | 160 | 64 | 0 | 0 | 0 | 0 | 3 |
| gif | image | 224 | 162 | 62 | 0 | 0 | 0 | 0 | 11 |
| tiff | primateria | 784 | 397 | 387 | 0 | 0 | 0 | 0 | 3 |
| tiff | image | 784 | 332 | 452 | 0 | 0 | 0 | 0 | 3 |
| ico | primateria | 224 | 92 | 132 | 0 | 0 | 0 | 0 | 3 |
| ico | image | 224 | 94 | 130 | 0 | 0 | 0 | 0 | 3 |
| pnm | primateria | 560 | 465 | 95 | 0 | 0 | 0 | 0 | 3 |
| pnm | image | 560 | 466 | 94 | 0 | 0 | 0 | 0 | 3 |
| qoi | primateria | 224 | 111 | 113 | 0 | 0 | 0 | 0 | 3 |
| qoi | image | 224 | 77 | 147 | 0 | 0 | 0 | 0 | 3 |
| tga | primateria | 560 | 431 | 129 | 0 | 0 | 0 | 0 | 3 |
| tga | image | 560 | 460 | 100 | 0 | 0 | 0 | 0 | 3 |
| wav | primateria | 784 | 629 | 155 | 0 | 0 | 0 | 0 | 3 |
| wav | symphonia | 784 | 536 | 248 | 0 | 0 | 0 | 0 | 3 |
| aiff | primateria | 560 | 443 | 117 | 0 | 0 | 0 | 0 | 3 |
| aiff | symphonia | 560 | 445 | 115 | 0 | 0 | 0 | 0 | 3 |
| flac | primateria | 224 | 154 | 70 | 0 | 0 | 0 | 0 | 3 |
| flac | symphonia | 224 | 188 | 36 | 0 | 0 | 0 | 0 | 3 |
| mp3 | primateria | 112 | 109 | 3 | 0 | 0 | 0 | 0 | 3 |
| mp3 | symphonia | 112 | 105 | 7 | 0 | 0 | 0 | 0 | 3 |
| vorbis | primateria | 112 | 1 | 111 | 0 | 0 | 0 | 0 | 2 |
| vorbis | symphonia | 112 | 1 | 111 | 0 | 0 | 0 | 0 | 4 |
| json | primateria | 113 | 8 | 105 | 0 | 0 | 0 | 0 | 3 |
| json | serde_json | 113 | 8 | 105 | 0 | 0 | 0 | 0 | 3 |
| yaml | primateria | 113 | 23 | 90 | 0 | 0 | 0 | 0 | 2 |
| yaml | serde_yaml | 113 | 23 | 90 | 0 | 0 | 0 | 0 | 344 |
| toml | primateria | 113 | 18 | 95 | 0 | 0 | 0 | 0 | 4 |
| toml | toml | 113 | 19 | 94 | 0 | 0 | 0 | 0 | 13 |
| csv | primateria | 448 | 262 | 186 | 0 | 0 | 0 | 0 | 2 |
| csv | csv | 448 | 60 | 388 | 0 | 0 | 0 | 0 | 3 |
| xml | primateria | 113 | 9 | 104 | 0 | 0 | 0 | 0 | 3 |
| xml | roxmltree | 113 | 11 | 102 | 0 | 0 | 0 | 0 | 11 |
