# Formats

What each format decodes and encodes, and the rules every conversion follows. The [README](../README.md) has the overview; [crates.md](crates.md) has each crate's internals.

Formats come in four classes: image, audio, data and document. A file converts to any format of its own class that has an encoder.

## How classes work

- **Same class only.** Every format has one class (`FormatId::class()`), and `prima formats` prints it. A target of another class is `Error::ClassMismatch`, raised before anything is decoded: PNG → WAV fails with `cannot convert image to audio`.
- **No silent loss.** A value the target can't hold is `Error::WouldLoseData` (`conversion would lose data: <what>`), never a quiet change: JSON `null` into TOML, `null` or nested values into CSV, float audio into FLAC, NaN or infinity into JSON, binary data (MessagePack `bin`, CBOR byte strings) into any text format, anything but a one-key map into XML, and the other cases in the tables below. Lossy audio is the one exception: decoding MP3 or Vorbis to PCM, and encoding to MP3, which you ask for by choosing it. Some types become text: datetimes are strings outside TOML, and CSV and XML read every scalar back as a string.
- **Detection.** Binary formats have a magic number and their probes answer `Certain`. Text formats have none, and a JSON file is also valid YAML, so JSON, YAML, TOML and CSV probes answer at most `Weak`, as does XML unless it starts with `<?xml`. When no probe is `Certain`, a hint decides: the CLI passes the input file's extension, so a `data.yaml` that holds JSON reads as YAML. `--from <format>` in the CLI, `from` in wasm and `Registry::convert_from` force the source and skip detection. Otherwise the first `Weak` probe in registration order wins: JSON, JSON Lines, XML, TOML, CSV, YAML, MessagePack, CBOR, then Markdown, which claims any other text. JSON Lines answers as JSON does, so JSON wins without a hint: the `.jsonl` or `.ndjson` extension, or `--from jsonl`, picks it. MessagePack and CBOR have no magic number: their probes answer `Weak` only when the whole input is exactly one well-formed value, and CBOR answers `Certain` after its self-describe tag `d9 d9 f7`.

## Images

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
| PCX | version 0–5, RLE or raw: 1/2/4/8 bits in one plane (black and white, header palette, VGA palette), 1-bit EGA in 2–4 planes, 8-bit RGB/RGBA in 3/4 planes; palette images whose colours are all grey come out grey | version 5 RLE: 8-bit grey with a grey palette, else 24-bit RGB in 3 planes (alpha composited onto the background) |
| PSD/PSB | the composite image (Photoshop's flattened copy), not the layers: bitmap, grayscale, duotone (as grey), indexed (with its transparent index) and RGB, 1/8/16-bit, raw or PackBits; alpha from the first extra channel when the layer count is negative, other extra channels skipped. CMYK, Lab, multichannel, 32-bit and ZIP-compressed composites are `UnsupportedFeature` | version 1, 8-bit, PackBits: grey, RGB, or RGB plus alpha with one layer holding the pixels (so Photoshop opens it transparent); up to 30000 pixels a side |

**EXIF orientation.** JPEG (`APP1`), PNG (`eXIf`), WebP (`EXIF` chunk) and TIFF (the `Orientation` tag) report it in `Metadata.orientation`. `Registry::convert*` turns the image upright before encoding; `Registry::decode` and direct decoder calls keep the stored pixels.

**ICC, EXIF and DPI pass through.** Each format reads what it can hold into `Metadata` and writes it back, so a phone photo keeps its colour profile when converted:

| Format | ICC | EXIF | DPI |
|---|---|---|---|
| PNG | `iCCP` | `eXIf` | `pHYs` |
| JPEG | `APP2` `ICC_PROFILE` | `APP1` `Exif` | JFIF density |
| TIFF | tag 34675 | read for orientation only | `XResolution`/`YResolution` |
| WebP | `ICCP` | `EXIF` | — |
| BMP | — | — | pixels per metre |
| PSD | resource 1039 | resource 1058 | resource 1005 |
| PCX | — | — | header DPI (read only when both values are equal and at least 10: ffmpeg stores the aspect ratio there) |

The profile is passed through, never applied, and is written only where it describes the colour type: JPEG, TIFF and WebP take an RGB profile, PNG an RGB or (on grey pixels) a grey one. EXIF in TIFF is a sub-IFD whose offsets point into the file, so it isn't copied. GIF, ICO, PNM, QOI and TGA carry no metadata.

## Audio

Sample rate and channel count are kept as they are: there is no resampling or remixing. Integer samples keep their bit depth, so WAV, AIFF and FLAC convert among themselves losslessly; depths other than 8, 16, 24 and 32 bits are left-justified into the next of those. Tags and other metadata chunks are skipped, not kept.

| Format | Decode | Encode |
|---|---|---|
| WAV | PCM 8/16/24/32-bit and 32-bit float, plain or `WAVE_FORMAT_EXTENSIBLE`; A-law, μ-law, Microsoft ADPCM and 4-bit IMA ADPCM into 16-bit PCM, sample for sample as ffmpeg; 64-bit float and RF64/BW64 are `UnsupportedFeature` | every sample format as it is, byte-identical to `ffmpeg -bitexact`; a size its header fields can't hold, such as a file over 4 GiB, is `WouldLoseData` |
| AIFF / AIFF-C | integer PCM of 1–32 bits; AIFF-C `NONE`, `twos`, `sowt`, `fl32`, `ulaw` and `alaw`; whole-number sample rates only | integers as AIFF, 32-bit float as AIFF-C `fl32`; byte-identical to `ffmpeg -bitexact` for one or two channels |
| AU (`.au`, `.snd`) | Sun/NeXT AU: 8/16/24/32-bit PCM, 32-bit float, μ-law and A-law (into 16-bit PCM); a data size of `0xFFFFFFFF` reads to the end; 64-bit float and G.72x ADPCM are `UnsupportedFeature` | every sample format as its PCM or float encoding, big-endian, with ffmpeg's 32-byte header |
| FLAC | native FLAC at 4–32 bits, every subframe type, both CRCs checked (the MD5 is not) | 8/16/24/32-bit, fixed predictors (no LPC), up to 8 channels; float samples are `WouldLoseData` |
| MP3 | MPEG-1, 2 and 2.5 Layer III, CBR and VBR, with the LAME/Xing gapless trim as ffmpeg applies it; a damaged frame becomes silence of the same length; Layer I/II, free-format bitrate and a sample rate or channel count change mid-stream are `UnsupportedFeature`; output is 16-bit PCM like ffmpeg's default | MPEG-1 Layer III at 32, 44.1 or 48 kHz, mono or stereo, constant bitrate (`--bitrate`, 32–320 kbit/s, default 192), with an `Info` frame and LAME tag so gapless decoders give back the exact sample count. No psychoacoustic model: long blocks only, no scalefactors, no M/S stereo and no bit reservoir, so the noise is white; other rates and more than 2 channels are `WouldLoseData` |
| Ogg Vorbis | Vorbis I in Ogg with floor 1, channels in WAV order, the end trim from the last granule as ffmpeg applies it; floor 0 and chained streams are `UnsupportedFeature`; output is 16-bit PCM like ffmpeg's default | none: decode only |

## Data

Every data format decodes to one `Value` tree, and maps keep their key order, so output is deterministic. Text input is UTF-8, or UTF-16 with a BOM (Excel's "Unicode text" export), read as UTF-8; a UTF-8 BOM is skipped. TOML is UTF-8 only, as its spec says; UTF-16 without a BOM and UTF-32 are `UnsupportedFeature` or `Corrupt`. Text encoders write UTF-8.

| Format | Decode | Encode |
|---|---|---|
| JSON | strict RFC 8259: no comments, trailing commas or `NaN`; an integer outside i64 is `WouldLoseData` | byte-identical to Python's `json.dumps(indent=2, ensure_ascii=False)` plus a final newline; NaN and infinity are `WouldLoseData` |
| JSON Lines (`jsonl`, `ndjson`) | one JSON value per line, read as a list; blank lines are skipped, and limits count the whole file | one value per line in JSON's one-line form (`, ` and `: `), each ending in `\n`; the top level must be a list |
| YAML | one YAML 1.2 document, a safe subset: block and flow collections, every scalar style, comments, anchors and aliases (expanded, and counted against the node limit), the core schema (`yes` and `no` are strings); tags, multiple documents and complex keys are `UnsupportedFeature` | block style, 2-space indent, strings quoted only when needed |
| TOML | all of TOML 1.0, datetimes included | key order kept; the top level must be a map, and `null` is `WouldLoseData` |
| INI (`.ini`) | as Python's `configparser` reads it: `[section]` headers over `key = value` or `key: value` lines, a map of sections with top-level keys first; values are text (INI has no types) and not unquoted; a key without `=` is null; `;` and `#` start comment lines only; an indented line continues the value above; a section named twice is merged, a key twice in one section is `Corrupt`. UTF-8, or UTF-16 with a BOM (Windows `desktop.ini`). Detected by the `.ini` name or `--from ini`, as TOML looks the same | scalar top-level keys, then each map as a section; numbers, booleans and dates as their text, null as a bare key, multi-line values as indented lines. `WouldLoseData` for lists, bytes, maps in sections, and keys or values that would read back differently |
| SRT, WebVTT (`.srt`, `.vtt`) | subtitles as a list of cues: `start` and `end` as `HH:MM:SS.mmm`, then `text` with its lines joined by `\n` and its tags (`<i>`, `<v Ana>`) kept; WebVTT adds `id` and `settings` columns when any cue has one, and its character references (`&amp;`) become the characters, as SRT writes them. SRT's cue numbers are not kept; its position coordinates are dropped. SRT that is not UTF-8 is read as Windows-1252; WebVTT must be UTF-8. WebVTT's header text, `NOTE`, `STYLE` and `REGION` blocks are left out | a list of cue maps (`start`, `end`, `text`; `id`, `settings` for WebVTT) from any format; SRT numbers cues from 1 and drops ids and settings; WebVTT escapes `&` and a `<` that starts no tag. `WouldLoseData` for other keys, a timestamp that is not `HH:MM:SS.mmm` or `MM:SS.mmm`, text with a blank line, or `-->` in WebVTT text |
| CSV | RFC 4180 with a header row; the delimiter, `,` `;` or tab, is detected from the header; every value is a string, with no type guessing | an array of flat maps with the same keys, written with `,` and CRLF like Python's `csv.writer`; `null` and nested values are `WouldLoseData` |
| TSV | CSV's reader with the delimiter fixed to tab, quoted fields allowed as Excel's tab-delimited export writes them; tab-separated text with no name is detected as TSV, since its probe runs before CSV's | CSV's rules with a tab for the comma (Python's `excel-tab` dialect); header names containing `,` or `;` are quoted |
| XML | well-formed XML 1.0 in UTF-8, or UTF-16 with a BOM, by the Primateria XML convention below; any `DOCTYPE` is `UnsupportedFeature`, so there are no external entities (XXE) and no entity expansion | the top level must be a one-key map, the root element; `null`, nested arrays and empty arrays are `WouldLoseData` |
| MessagePack | one value, every type but extensions (`UnsupportedFeature`); map keys must be strings; a `uint 64` above i64 is `WouldLoseData` | integers and lengths in their smallest form, every float as `float 64`, datetimes as strings |
| CBOR | one RFC 8949 data item, definite or indefinite length, half, single and double floats; tag 0 is a datetime and the self-describe tag is skipped; other tags, `undefined` and simple values are `UnsupportedFeature`; map keys must be text | shortest-form integers and lengths, definite lengths, every float as a double; a full RFC 3339 datetime with an offset as tag 0, other datetimes as text |
| BSON | BSON 1.1: one document is a map, documents back to back (`mongodump` output) a list of maps, empty input an empty list. ObjectId → its 24 hex digits, UTC datetime → RFC 3339 `DateTime`, timestamp → integer, binary → bytes (old subtype 2 unwrapped), undefined → null, symbol → string. Decimal128, regular expressions, JavaScript code, DBPointer and min/max keys are `UnsupportedFeature`; a duplicate key is `Corrupt`. No magic number: the probe walks the first document's structure | a map as one document, a list of maps as one document each (anything else is `WouldLoseData`); int32 when the integer fits, else int64; bytes as binary subtype 0; a `DateTime` with a time zone and at most millisecond precision as a UTC datetime, any other as a string |
| Property list (`.plist`) | Apple's XML (`<plist>`, PropertyList-1.0 DTD) and binary (`bplist00`) forms: dict → map (string keys), array and set → list, `<date>` → RFC 3339 `DateTime` in UTC (binary dates to the millisecond), `<data>` → bytes, integers up to 64 bits (128-bit ones within range). Binary null → null; a UID (NSKeyedArchiver) is `UnsupportedFeature`; a shared object is read for each reference, a cycle is `Corrupt`. Its probe runs before XML's | XML, as `plistlib.dumps` and `plutil -convert xml1` write it (tab indentation, base64 `<data>` on one line). A `DateTime` with a time zone and whole seconds is a `<date>` in UTC, any other a `<string>`; non-finite reals are `nan`/`+infinity`/`-infinity`. Null is `WouldLoseData`, as is a control character XML cannot hold |
| XLSX | an Excel workbook's saved values (formula results, not formulas): each non-empty sheet a list of maps keyed by its first row, as CSV decodes (an empty header cell is keyed by its column letters; a missing cell is `""`); several non-empty sheets a map from sheet name to that list. Numbers are integers when written without a fraction or exponent, else floats; cells formatted as dates or times become `DateTime` text (`2024-05-01`, `2024-05-01T12:30:00`, `12:30:00`) in the 1900 or 1904 date system; shared, inline and formula strings, booleans and error texts (`#DIV/0!`) are kept. A duplicate column name is `UnsupportedFeature`, as in CSV; encrypted or ZIP64 packages too | a list of maps as sheet `Sheet1`, or a map from sheet name to lists, as decoded; every row needs the first row's keys, as CSV. Cells are typed: numbers, booleans, text, and dates or times formatted `yyyy-mm-dd`, `yyyy-mm-dd hh:mm:ss`, `hh:mm:ss`; a null is an empty cell. Integers past 2^53, zoned date-times and dates before 1900-03-01 are written as text; characters XML cannot hold as Excel's `_xHHHH_` escapes. `WouldLoseData` for nested values, bytes, NaN or infinity, text over 32,767 characters, sheet names Excel refuses, more than 1,048,576 rows or 16,384 columns |
| ODS | a LibreOffice (OpenDocument) spreadsheet, as XLSX decodes: each non-empty sheet a list of maps keyed by its first row, several a map by sheet name. Cells keep the type the file states: numbers (integers without a fraction or exponent), percentages and currency as numbers, booleans, dates and date-times as written, times as `12:30:00`, text with its spaces, tabs and line breaks; formulas give their saved results; repeated rows and columns expand (trailing blank ones do not); comments are left out | — |

**The Primateria XML convention:**

- The document is a one-key map, `{root name: root content}`.
- An element with no attributes and no child elements is the string of its text, `""` when empty.
- Any other element is a map: `"@name"` per attribute, then one entry per child element name (an array when the name repeats), then `"#text"` for its text.
- Mixed content keeps its text but not where it sat: `<p>a <b>x</b> c</p>` is `{"p": {"b": "x", "#text": "a  c"}}`.
- Namespaces are not resolved: `svg:rect` stays `svg:rect`.

## Documents

Markdown and plain text decode to a tree of blocks (paragraphs, headings, lists, quotes, code) and inlines (emphasis, code, links, images, line breaks); Markdown, HTML and plain text are written from it.

| Format | Decode | Encode |
|---|---|---|
| Markdown | CommonMark 0.31.2, after the reference implementation commonmark.js: all 580 spec examples without raw HTML pass. Raw HTML is not recognized: `<div>` stays text, so it comes out escaped instead of reaching the page. UTF-8 only | CommonMark that reads back to the same document (all 652 spec examples round-trip): ATX headings (setext when a level 1–2 heading holds line breaks), `*`/`**` (`_`/`__` around nested emphasis), `-` and `1.` lists (`*` and `)` for a list right after another), `>` quotes, fenced code, `* * *` breaks; text is backslash-escaped where it would read as markup |
| HTML | a page or fragment, forgiving like a browser (implied `</p>`, `</li>`, `</head>`): headings, paragraphs, lists (`start`), quotes, `pre` (`language-*` class as info), `hr`, emphasis, strong, code, links, images and `br`; a table row becomes a paragraph with ` \| ` between cells; `head`, `script`, `style`, `noscript`, `iframe`, `svg`, media and form controls are dropped with their content; `div`, `span` and other elements pass their content through. Whitespace collapses as a browser shows it. UTF-8 or UTF-16 with a BOM; other bytes are read as Windows-1252, as browsers do; `<meta charset>` is not followed. Its probe is `Certain` for `<!DOCTYPE html>` or `<html>` and `Weak` for other text, so a `.html` name always picks HTML; an unnamed fragment goes to XML or Markdown | an HTML5 page with `<meta charset="utf-8">` and the first heading as `<title>`; the body is the reference renderer's output, byte for byte. As in cmark's safe mode, `javascript:`, `vbscript:`, `file:` and non-image `data:` URLs become an empty `href` or `src` |
| Plain text (`.txt`) | UTF-8, or UTF-16 with a BOM; paragraphs split at blank lines, the lines of a paragraph joined by soft breaks; nothing is markup (`*a*` stays `*a*`). Its probe runs after Markdown's, so text with no name is Markdown and a `.txt` name picks plain text | readable layout that keeps every word and URL: level 1–2 headings underlined with `=`/`-`, quotes prefixed `> `, list items `- ` or numbered, code indented four spaces, `* * *` for a break, links and images as `text <url>`; emphasis and code-span markers are dropped |
| DOCX | a Word document's body: paragraphs; headings, quotes and code blocks by style name (`heading 1`–`6` and `Title`; `Quote` and `Block Text`; `Source Code` and `HTML Preformatted`), so translated style ids work; numbered and bulleted paragraphs as nested lists, numbering continued across interruptions as Word does; bold, italic, code (a `Verbatim Char` style or a monospace font), external hyperlinks, line breaks, tabs; a horizontal line as a thematic break; a table row as one paragraph with cells joined by ` | `. Left out: headers, footers, footnotes, comments, text boxes, drawings, deleted text, field codes (their results stay) | the same elements, with the style names the decoder and pandoc read (`heading N`, `Quote`, `Source Code`, `Verbatim Char`); Word numbering per list, restarting at its start; a link's title as its tooltip; an image as a link to its URL showing its alt text (images are not fetched). `WouldLoseData` for control characters or lists nested past Word's nine levels |
| ODT | a LibreOffice (OpenDocument) text document, as DOCX decodes: headings by outline level; quotes, code blocks and horizontal lines by paragraph style (`Quotations`, `Preformatted Text`, `Horizontal Line`, as LibreOffice and pandoc name them) or an empty bordered paragraph; lists numbered or bulleted as their list style says, from its start value, continued where the file continues them; bold, italic and code (a `Source Text` style or a fixed-pitch font) from styles, links, line breaks, tabs; a table row as one paragraph with cells joined by ` | `. Left out: footnotes, comments, frames (images, text boxes), indexes, tracked deletions | — |
| EPUB | an e-book (EPUB 2 or 3): its pages in reading order (the spine, without items marked non-linear such as covers), each read as the HTML decoder reads a page; images stay references to their paths in the book. Books that lay out text with styled `<p>`/`<span>` only (LibreOffice's EPUB export) come out as plain paragraphs: CSS is not read. A DRM-encrypted book is `UnsupportedFeature` | an EPUB 3 book: a chapter page for each level-1 heading (and one for what comes before the first), each written as the HTML encoder writes a page body, with a table of contents of the chapters. The title is the first heading's text ("Untitled" without one), the language `und` (the IR has none). The identifier comes from the content and the dates are fixed, so the same document gives the same bytes. Images become links to their URLs showing the alt text, as in DOCX: they are not fetched, and a book may not point at images outside it. `WouldLoseData` for control characters XML cannot hold |

## Not present yet

- No animation: GIF decodes its first frame, APNG its default image, animated WebP is `UnsupportedFeature`, and nothing writes animation.
- The IR is 8 bits per channel: 16-bit PNG, TIFF and PNM input is reduced to 8 bits, and nothing encodes 16-bit.
- No colour-space conversion: ICC profiles pass through untouched. TIFF doesn't keep EXIF, and GIF, ICO, PNM, QOI and TGA keep no metadata.
- No lossy WebP encoding: the WebP encoder is lossless `VP8L` only.
- No BigTIFF, CMYK, or JPEG-compressed TIFF; no arithmetic-coded, 12-bit, lossless or hierarchical JPEG.
- No HEIC, AVIF or JPEG XL. PSD gives its composite image only, never layers, and no CMYK.
- No BMP output other than 32-bpp V4.
- No conversion across classes: an image never becomes audio or data.
- No Vorbis encoding, no psychoacoustic model in the MP3 encoder, and no Opus, AAC, ALAC or WMA. No resampling, channel remixing or bit-depth conversion. Audio tags are not kept.
- No YAML tags, multiple documents or complex keys; no XML DTDs or namespace resolution; no text encoding other than UTF-8 and UTF-16 with a BOM.
- HTML's `<meta charset>` is not followed: a page is UTF-8, UTF-16 with a BOM, or else Windows-1252; no GitHub extensions (tables, task lists, strikethrough); raw HTML in Markdown is escaped, never passed through; no PDF; DOCX and XLSX carry no formulas, styles beyond the ones above, tables in DOCX, or images.
