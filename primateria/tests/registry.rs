//! Facade integration tests. Every assertion is driven by the crate's own
//! feature set, so the file compiles and passes under any combination.

use primateria::FormatId;

/// Committed fixture bytes; same convention as `cli/tests/cli.rs`.
fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

/// Ids the enabled features must produce, in `FormatId` declaration order so it
/// matches `Registry::formats()`, which sorts.
#[allow(unused_mut, clippy::vec_init_then_push)]
fn enabled_formats() -> Vec<FormatId> {
    let mut ids = Vec::new();
    #[cfg(feature = "png")]
    ids.push(FormatId::Png);
    #[cfg(feature = "webp")]
    ids.push(FormatId::Webp);
    #[cfg(feature = "jpeg")]
    ids.push(FormatId::Jpeg);
    #[cfg(feature = "bmp")]
    ids.push(FormatId::Bmp);
    #[cfg(feature = "gif")]
    ids.push(FormatId::Gif);
    #[cfg(feature = "tiff")]
    ids.push(FormatId::Tiff);
    #[cfg(feature = "ico")]
    ids.push(FormatId::Ico);
    #[cfg(feature = "icns")]
    ids.push(FormatId::Icns);
    #[cfg(feature = "pnm")]
    ids.push(FormatId::Pnm);
    #[cfg(feature = "qoi")]
    ids.push(FormatId::Qoi);
    #[cfg(feature = "tga")]
    ids.push(FormatId::Tga);
    #[cfg(feature = "pcx")]
    ids.push(FormatId::Pcx);
    #[cfg(feature = "psd")]
    ids.push(FormatId::Psd);
    #[cfg(feature = "svg")]
    ids.push(FormatId::Svg);
    #[cfg(feature = "heic")]
    ids.push(FormatId::Heic);
    #[cfg(feature = "avif")]
    ids.push(FormatId::Avif);
    #[cfg(feature = "wav")]
    ids.push(FormatId::Wav);
    #[cfg(feature = "aiff")]
    ids.push(FormatId::Aiff);
    #[cfg(feature = "flac")]
    ids.push(FormatId::Flac);
    #[cfg(feature = "mp3")]
    ids.push(FormatId::Mp3);
    #[cfg(feature = "vorbis")]
    ids.push(FormatId::Vorbis);
    #[cfg(feature = "au")]
    ids.push(FormatId::Au);
    #[cfg(feature = "m4a")]
    ids.push(FormatId::M4a);
    #[cfg(feature = "aac")]
    ids.push(FormatId::Aac);
    #[cfg(feature = "opus")]
    ids.push(FormatId::Opus);
    #[cfg(feature = "mka")]
    ids.push(FormatId::Mka);
    #[cfg(feature = "json")]
    ids.push(FormatId::Json);
    #[cfg(feature = "yaml")]
    ids.push(FormatId::Yaml);
    #[cfg(feature = "toml")]
    ids.push(FormatId::Toml);
    #[cfg(feature = "ini")]
    ids.push(FormatId::Ini);
    #[cfg(feature = "srt")]
    ids.push(FormatId::Srt);
    #[cfg(feature = "vtt")]
    ids.push(FormatId::Vtt);
    #[cfg(feature = "ass")]
    ids.push(FormatId::Ass);
    #[cfg(feature = "vcf")]
    ids.push(FormatId::Vcf);
    #[cfg(feature = "ics")]
    ids.push(FormatId::Ics);
    #[cfg(feature = "csv")]
    ids.push(FormatId::Csv);
    #[cfg(feature = "tsv")]
    ids.push(FormatId::Tsv);
    #[cfg(feature = "xml")]
    ids.push(FormatId::Xml);
    #[cfg(feature = "jsonl")]
    ids.push(FormatId::Jsonl);
    #[cfg(feature = "json5")]
    ids.push(FormatId::Json5);
    #[cfg(feature = "msgpack")]
    ids.push(FormatId::Msgpack);
    #[cfg(feature = "cbor")]
    ids.push(FormatId::Cbor);
    #[cfg(feature = "bson")]
    ids.push(FormatId::Bson);
    #[cfg(feature = "plist")]
    ids.push(FormatId::Plist);
    #[cfg(feature = "xlsx")]
    ids.push(FormatId::Xlsx);
    #[cfg(feature = "ods")]
    ids.push(FormatId::Ods);
    #[cfg(feature = "xls")]
    ids.push(FormatId::Xls);
    #[cfg(feature = "markdown")]
    ids.push(FormatId::Markdown);
    #[cfg(feature = "html")]
    ids.push(FormatId::Html);
    #[cfg(feature = "text")]
    ids.push(FormatId::Text);
    #[cfg(feature = "adoc")]
    ids.push(FormatId::Adoc);
    #[cfg(feature = "docx")]
    ids.push(FormatId::Docx);
    #[cfg(feature = "odt")]
    ids.push(FormatId::Odt);
    #[cfg(feature = "rtf")]
    ids.push(FormatId::Rtf);
    #[cfg(feature = "doc")]
    ids.push(FormatId::Doc);
    #[cfg(feature = "pptx")]
    ids.push(FormatId::Pptx);
    #[cfg(feature = "odp")]
    ids.push(FormatId::Odp);
    #[cfg(feature = "epub")]
    ids.push(FormatId::Epub);
    #[cfg(feature = "mobi")]
    ids.push(FormatId::Mobi);
    #[cfg(feature = "pdf")]
    ids.push(FormatId::Pdf);
    #[cfg(feature = "ipynb")]
    ids.push(FormatId::Ipynb);
    #[cfg(feature = "eml")]
    ids.push(FormatId::Eml);
    #[cfg(feature = "ttf")]
    ids.push(FormatId::Ttf);
    #[cfg(feature = "woff")]
    ids.push(FormatId::Woff);
    #[cfg(feature = "woff2")]
    ids.push(FormatId::Woff2);
    ids
}

#[test]
fn registry_lists_every_enabled_format() {
    assert_eq!(primateria::registry().formats(), enabled_formats());
}

#[cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff",
    feature = "ico",
    feature = "icns",
    feature = "pnm",
    feature = "qoi",
    feature = "tga",
    feature = "pcx",
    feature = "psd",
    feature = "svg",
    feature = "wav",
    feature = "aiff",
    feature = "flac",
    feature = "mp3",
    feature = "vorbis",
    feature = "au",
    feature = "m4a",
    feature = "aac",
    feature = "opus",
    feature = "mka",
    feature = "json",
    feature = "yaml",
    feature = "toml",
    feature = "ini",
    feature = "srt",
    feature = "vtt",
    feature = "ass",
    feature = "vcf",
    feature = "ics",
    feature = "csv",
    feature = "tsv",
    feature = "xml",
    feature = "jsonl",
    feature = "json5",
    feature = "msgpack",
    feature = "cbor",
    feature = "bson",
    feature = "plist",
    feature = "xlsx",
    feature = "ods",
    feature = "xls",
    feature = "markdown",
    feature = "html",
    feature = "text",
    feature = "adoc",
    feature = "docx",
    feature = "odt",
    feature = "rtf",
    feature = "doc",
    feature = "pptx",
    feature = "odp",
    feature = "epub",
    feature = "mobi",
    feature = "pdf",
    feature = "ipynb",
    feature = "eml",
    feature = "ttf",
    feature = "woff",
    feature = "woff2"
))]
#[test]
fn default_features_register_every_format() {
    let registry = primateria::registry();
    // These are there only for those who ask for them.
    let mut all = FormatId::ALL.to_vec();
    all.retain(|id| *id != FormatId::Heic || cfg!(feature = "heic"));
    all.retain(|id| *id != FormatId::Avif || cfg!(feature = "avif"));
    assert_eq!(registry.formats(), all);
    for id in all {
        assert!(registry.decoder(id).is_some(), "decoder for {id}");
        let decode_only = matches!(
            id,
            FormatId::Svg
                | FormatId::Heic
                | FormatId::Avif
                | FormatId::Vorbis
                | FormatId::Aac
                | FormatId::Opus
                | FormatId::Mka
                | FormatId::Xls
                | FormatId::Doc
                | FormatId::Pptx
                | FormatId::Odp
                | FormatId::Mobi
                | FormatId::Ipynb
                | FormatId::Eml
        );
        assert_eq!(
            registry.encoder(id).is_some(),
            !decode_only,
            "encoder for {id}"
        );
    }
}

#[cfg(not(any(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff",
    feature = "ico",
    feature = "icns",
    feature = "pnm",
    feature = "qoi",
    feature = "tga",
    feature = "pcx",
    feature = "psd",
    feature = "svg",
    feature = "heic",
    feature = "avif",
    feature = "wav",
    feature = "aiff",
    feature = "flac",
    feature = "mp3",
    feature = "vorbis",
    feature = "au",
    feature = "m4a",
    feature = "aac",
    feature = "opus",
    feature = "mka",
    feature = "json",
    feature = "yaml",
    feature = "toml",
    feature = "ini",
    feature = "srt",
    feature = "vtt",
    feature = "ass",
    feature = "vcf",
    feature = "ics",
    feature = "csv",
    feature = "tsv",
    feature = "xml",
    feature = "jsonl",
    feature = "json5",
    feature = "msgpack",
    feature = "cbor",
    feature = "bson",
    feature = "plist",
    feature = "xlsx",
    feature = "ods",
    feature = "xls",
    feature = "markdown",
    feature = "html",
    feature = "text",
    feature = "adoc",
    feature = "docx",
    feature = "odt",
    feature = "rtf",
    feature = "doc",
    feature = "pptx",
    feature = "odp",
    feature = "epub",
    feature = "mobi",
    feature = "pdf",
    feature = "ipynb",
    feature = "eml",
    feature = "ttf",
    feature = "woff",
    feature = "woff2"
)))]
#[test]
fn no_features_registers_nothing() {
    assert!(primateria::registry().formats().is_empty());
    let err = primateria::registry()
        .convert(&[], FormatId::Png)
        .unwrap_err();
    assert!(matches!(err, primateria::Error::UnsupportedFormat));
}

#[test]
fn empty_input_is_unsupported_format() {
    let err = primateria::registry()
        .convert(&[], FormatId::Png)
        .unwrap_err();
    assert!(matches!(err, primateria::Error::UnsupportedFormat));
}

#[cfg(not(feature = "webp"))]
#[test]
fn webp_fixture_without_webp_feature_is_unsupported_format() {
    let err = primateria::registry()
        .convert(&fixture("lossless.webp"), FormatId::Png)
        .unwrap_err();
    assert!(matches!(err, primateria::Error::UnsupportedFormat));
}

#[cfg(all(feature = "webp", not(feature = "tiff")))]
#[test]
fn target_format_feature_off_is_unsupported_format() {
    let err = primateria::registry()
        .convert(&fixture("lossless.webp"), FormatId::Tiff)
        .unwrap_err();
    assert!(matches!(err, primateria::Error::UnsupportedFormat));
}

/// One committed fixture per format that has one; PNG has no committed fixture
/// and is covered by `converts_lossless_webp_to_png`.
#[allow(unused_mut, clippy::vec_init_then_push)]
fn known_fixtures() -> Vec<(&'static str, FormatId)> {
    let mut cases = Vec::new();
    #[cfg(feature = "webp")]
    cases.push(("lossless.webp", FormatId::Webp));
    #[cfg(feature = "jpeg")]
    cases.push(("baseline-444.jpg", FormatId::Jpeg));
    #[cfg(feature = "bmp")]
    cases.push(("bmp-rgb24.bmp", FormatId::Bmp));
    #[cfg(feature = "gif")]
    cases.push(("gif87a-static.gif", FormatId::Gif));
    #[cfg(feature = "tiff")]
    cases.push(("tiff-rgb8-none.tif", FormatId::Tiff));
    #[cfg(feature = "ico")]
    cases.push(("ico-png.ico", FormatId::Ico));
    #[cfg(feature = "ico")]
    cases.push(("ico-cursor.cur", FormatId::Ico));
    #[cfg(feature = "pnm")]
    cases.push(("pnm-p6.ppm", FormatId::Pnm));
    #[cfg(feature = "qoi")]
    cases.push(("qoi-rgb.qoi", FormatId::Qoi));
    #[cfg(feature = "tga")]
    cases.push(("tga-ffmpeg-bgr24-64x48.tga", FormatId::Tga));
    // No 2.0 footer: the TGA probe only answers `Weak`, and still wins.
    #[cfg(feature = "tga")]
    cases.push(("tga-origin-top-left.tga", FormatId::Tga));
    #[cfg(feature = "wav")]
    cases.push(("wav-s16-stereo-44k.wav", FormatId::Wav));
    #[cfg(feature = "aiff")]
    cases.push(("aiff-s16-stereo.aiff", FormatId::Aiff));
    #[cfg(feature = "aiff")]
    cases.push(("aiff-sowt.aifc", FormatId::Aiff));
    #[cfg(feature = "flac")]
    cases.push(("flac-s16-stereo-44k-l5.flac", FormatId::Flac));
    #[cfg(feature = "mp3")]
    cases.push(("mp3-id3v2-44k.mp3", FormatId::Mp3));
    #[cfg(feature = "vorbis")]
    cases.push(("vorbis-stereo44-q3.ogg", FormatId::Vorbis));
    #[cfg(feature = "json")]
    cases.push(("json-api.json", FormatId::Json));
    #[cfg(feature = "toml")]
    cases.push(("toml-cargo.toml", FormatId::Toml));
    #[cfg(feature = "csv")]
    cases.push(("csv-simple.csv", FormatId::Csv));
    #[cfg(feature = "xml")]
    cases.push(("xml-rss.xml", FormatId::Xml));
    // YAML reads almost any text, so it answers `Weak` and is registered last.
    #[cfg(feature = "yaml")]
    cases.push(("yaml-docker-compose.yaml", FormatId::Yaml));
    cases
}

#[test]
fn probes_committed_fixtures() {
    let registry = primateria::registry();
    for (name, id) in known_fixtures() {
        assert_eq!(registry.probe(&fixture(name)), Some(id), "{name}");
    }
}

/// Unused when neither `png` nor `webp` is enabled; kept unconditional so the
/// file has one signature source of truth.
#[allow(dead_code)]
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[cfg(all(feature = "webp", feature = "png"))]
#[test]
fn converts_lossless_webp_to_png() {
    let input = fixture("lossless.webp");
    let out = primateria::registry()
        .convert(&input, FormatId::Png)
        .expect("convert to png");
    assert_eq!(out[..8], PNG_SIGNATURE);
    assert_eq!(primateria::registry().probe(&out), Some(FormatId::Png));
}

#[cfg(all(feature = "webp", feature = "bmp"))]
#[test]
fn converts_lossless_webp_to_bmp() {
    let input = fixture("lossless.webp");
    let out = primateria::registry()
        .convert(&input, FormatId::Bmp)
        .expect("convert to bmp");
    assert_eq!(&out[..2], b"BM");
    // BmpEncoder always writes a 32-bpp BITMAPV4HEADER with bfOffBits = 134.
    assert_eq!(
        u32::from_le_bytes([out[10], out[11], out[12], out[13]]),
        134
    );
    assert!(out.len() > 134);
}

#[cfg(all(feature = "webp", feature = "png"))]
#[test]
fn output_is_deterministic() {
    let input = fixture("lossless.webp");
    let first = primateria::registry()
        .convert(&input, FormatId::Png)
        .unwrap();
    let second = primateria::registry()
        .convert(&input, FormatId::Png)
        .unwrap();
    assert_eq!(
        first, second,
        "two registry() instances must agree byte for byte"
    );

    // Same facade call chain, a second target format, same guarantee.
    #[cfg(feature = "bmp")]
    {
        let a = primateria::registry()
            .convert(&input, FormatId::Bmp)
            .unwrap();
        let b = primateria::registry()
            .convert(&input, FormatId::Bmp)
            .unwrap();
        assert_eq!(a, b);
    }
}

struct StubProbe;

impl primateria::Probe for StubProbe {
    fn probe(&self, _input: &[u8]) -> primateria::Confidence {
        primateria::Confidence::No
    }
}

struct StubDecoder;

impl primateria::Decoder for StubDecoder {
    fn decode<'a>(
        &self,
        _input: &'a [u8],
        _ctx: &primateria::DecodeContext<'_>,
    ) -> primateria::Result<primateria::Object<'a>> {
        Err(primateria::Error::UnsupportedFormat)
    }
}

struct StubEncoder;

impl primateria::Encoder for StubEncoder {
    fn encode(
        &self,
        _obj: &primateria::Object,
        _opts: &primateria::EncodeOptions,
    ) -> primateria::Result<Vec<u8>> {
        Ok(Vec::new())
    }
}

#[test]
fn core_api_is_re_exported() {
    fn assert_traits<P: primateria::Probe, D: primateria::Decoder, E: primateria::Encoder>() {}
    assert_traits::<StubProbe, StubDecoder, StubEncoder>();

    let buffer = primateria::ImageBuffer::rgba8(1, 1, vec![1, 2, 3, 4]).unwrap();
    let image = primateria::Image::new(buffer);
    let object = primateria::Object::Image(image);
    let _pixels: &primateria::ImageBuffer = &object.as_image().unwrap().buffer;
    let _color = primateria::ColorSpace::Srgb;
    let _format = primateria::PixelFormat::Rgba8;
    let _meta = primateria::Metadata::default();
    let _limits = primateria::Limits::default();
    let _ctx = primateria::DecodeContext::new(&_limits);
    let _confidence = primateria::Confidence::Certain;
    let _opts = primateria::EncodeOptions::default();
    let _id = primateria::FormatId::Png;
    let _registry = primateria::Registry::new();
    let _result: primateria::Result<()> = Ok(());
    let _error = primateria::Error::UnsupportedFormat;
}

#[cfg(all(feature = "png", feature = "jpeg"))]
#[test]
fn convert_with_passes_quality_to_the_encoder() {
    let input = fixture("photo-like.png");
    let registry = primateria::registry();
    let default = registry.convert(&input, FormatId::Jpeg).unwrap();
    let opts = primateria::EncodeOptions::default().with_quality(50);
    let q50 = registry
        .convert_with(
            &input,
            FormatId::Jpeg,
            &primateria::Limits::default(),
            &opts,
        )
        .unwrap();
    assert!(
        q50.len() < default.len(),
        "{} vs {}",
        q50.len(),
        default.len()
    );
}

#[cfg(all(feature = "png", feature = "jpeg", feature = "webp"))]
#[test]
fn a_jpeg_becomes_a_lossy_webp_and_a_png_a_lossless_one() {
    let registry = primateria::registry();
    let limits = primateria::Limits::default();
    let to_webp = |bytes: &[u8], opts: &primateria::EncodeOptions| {
        registry
            .convert_with(bytes, FormatId::Webp, &limits, opts)
            .unwrap()
    };
    let default = primateria::EncodeOptions::default();
    let png = fixture("photo-like.png");
    let jpeg = registry.convert(&png, FormatId::Jpeg).unwrap();
    assert_eq!(&to_webp(&png, &default)[12..16], b"VP8L");
    assert_eq!(&to_webp(&jpeg, &default)[12..16], b"VP8 ");
    assert_eq!(
        to_webp(&jpeg, &default),
        to_webp(&jpeg, &default.with_quality(80))
    );
}

#[cfg(all(feature = "heic", feature = "jpeg", feature = "webp", feature = "pdf"))]
#[test]
fn a_heic_photo_converts_as_a_photo() {
    converts_as_a_photo(FormatId::Heic);
}

#[cfg(all(feature = "avif", feature = "jpeg", feature = "webp", feature = "pdf"))]
#[test]
fn an_avif_photo_converts_as_a_photo() {
    converts_as_a_photo(FormatId::Avif);
}

/// Upright, with what the photo has beside its pixels, and without a file
/// several times its size where the target can be lossy.
#[cfg(all(
    any(feature = "heic", feature = "avif"),
    feature = "jpeg",
    feature = "webp",
    feature = "pdf"
))]
fn converts_as_a_photo(from: FormatId) {
    let registry = primateria::registry();
    let path = format!(
        "{}/../formats/{from}/tests/fixtures/{from}-grid.{from}",
        env!("CARGO_MANIFEST_DIR")
    );
    let photo = std::fs::read(path).unwrap();
    assert_eq!(registry.probe(&photo), Some(from));

    let jpeg = registry.convert(&photo, FormatId::Jpeg).unwrap();
    let primateria::Object::Image(image) = registry
        .decode(&jpeg, &primateria::Limits::default())
        .unwrap()
    else {
        panic!("not an image");
    };
    // Stored as 149 by 99 and turned.
    assert_eq!((image.buffer.width, image.buffer.height), (99, 149));
    assert_eq!(image.meta.orientation, Some(1));
    assert!(image.meta.icc.is_some());

    let webp = registry.convert(&photo, FormatId::Webp).unwrap();
    assert!(webp.windows(4).any(|kind| kind == b"VP8 "));
    let pdf = registry.convert(&photo, FormatId::Pdf).unwrap();
    assert!(pdf.windows(9).any(|filter| filter == b"DCTDecode"));
}
