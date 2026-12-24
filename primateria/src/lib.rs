#![deny(unsafe_code)]
#![warn(missing_docs)]
//! Converts files between formats in pure Rust: images, audio, data, documents
//! and fonts, through one API. This facade re-exports `primateria-core` and
//! builds a [`Registry`] with every format compiled in.
//!
//! A file converts to any format of its own [`Class`] that has an encoder. A
//! value the target can't hold is [`Error::WouldLoseData`], never a silent
//! change; presentation it has no place for, such as document styling, is left
//! out.
//!
//! ```
//! use primateria::{Class, EncodeOptions, Error, FormatId, Image, ImageBuffer, Object};
//!
//! let registry = primateria::registry();
//!
//! // The source format is detected; the target is named.
//! let json = br#"{"name": "prima", "formats": 40}"#;
//! let yaml = registry.convert(json, FormatId::Yaml)?;
//! assert_eq!(yaml, b"name: prima\nformats: 40\n");
//!
//! // Conversion stays within a class, but for images to PDF: data never becomes an image.
//! let err = registry.convert(json, FormatId::Png).unwrap_err();
//! assert!(matches!(err, Error::ClassMismatch { from: Class::Data, to: Class::Image }));
//!
//! // Pixels in memory: encode them, then convert the file.
//! let red_and_blue = ImageBuffer::rgba8(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255])?;
//! let png = registry
//!     .encoder(FormatId::Png)
//!     .expect("png is a default feature")
//!     .encode(&Object::Image(Image::new(red_and_blue)), &EncodeOptions::default())?;
//! let bmp = registry.convert(&png, FormatId::Bmp)?;
//! assert_eq!(registry.probe(&bmp), Some(FormatId::Bmp));
//! # Ok::<(), Error>(())
//! ```

pub use primateria_core::{
    apply_orientation, exif, Animation, Audio, AudioBuffer, AudioMeta, Block, Canvas, Class,
    ColorSpace, Confidence, DecodeContext, Decoder, Dispose, Document, EncodeOptions, Encoder,
    Error, Font, FormatId, Frame, Image, ImageBuffer, Inline, Limits, Metadata, Object,
    PixelFormat, Probe, Registry, Result, Samples, Sequence, Subsampling, Value,
};

/// Builds a `Registry` containing every format compiled into this build.
///
/// With default features that is every format but HEIC and AVIF, which the
/// `heic` and `avif` features add (decode only):
/// - images: PNG, WebP, JPEG, BMP, GIF, TIFF, ICO, ICNS, PNM, QOI, TGA, PCX,
///   PSD and SVG (decode only);
/// - audio: WAV, AIFF, FLAC, MP3, Ogg Vorbis and Ogg Opus (decode only), AU, AAC (decode only),
///   and the sound of M4A, MP4 and QuickTime files (ALAC and AAC) and of WebM and Matroska
///   ones (decode only);
/// - data: JSON, JSON Lines, JSON5, property lists, XML, TOML, INI, TSV, CSV, YAML, MessagePack,
///   CBOR, BSON, XLSX, ODS, XLS (decode only), vCard and iCalendar, and SRT,
///   WebVTT and ASS subtitles;
/// - documents: Markdown, AsciiDoc, HTML, plain text, DOCX, ODT, RTF, EPUB and PDF (text and tables); DOC,
///   PPTX, ODP, MOBI, Jupyter notebooks and e-mail (decode only);
/// - fonts: TTF and OTF, WOFF and WOFF2.
///
/// With no format features it is empty and every `convert` returns
/// `Error::UnsupportedFormat`.
pub fn registry() -> Registry {
    // Unused when no format feature is enabled.
    #[allow(unused_mut)]
    let mut registry = Registry::new();

    #[cfg(feature = "png")]
    {
        registry
            .register_probe(FormatId::Png, Box::new(primateria_format_png::PngProbe))
            .register_decoder(FormatId::Png, Box::new(primateria_format_png::PngDecoder))
            .register_encoder(FormatId::Png, Box::new(primateria_format_png::PngEncoder));
    }

    #[cfg(feature = "webp")]
    {
        registry
            .register_probe(FormatId::Webp, Box::new(primateria_format_webp::WebpProbe))
            .register_decoder(
                FormatId::Webp,
                Box::new(primateria_format_webp::WebpDecoder),
            )
            .register_encoder(
                FormatId::Webp,
                Box::new(primateria_format_webp::WebpEncoder),
            );
    }

    #[cfg(feature = "jpeg")]
    {
        registry
            .register_probe(FormatId::Jpeg, Box::new(primateria_format_jpeg::JpegProbe))
            .register_decoder(
                FormatId::Jpeg,
                Box::new(primateria_format_jpeg::JpegDecoder),
            )
            .register_encoder(
                FormatId::Jpeg,
                Box::new(primateria_format_jpeg::JpegEncoder),
            );
    }

    #[cfg(feature = "bmp")]
    {
        registry
            .register_probe(FormatId::Bmp, Box::new(primateria_format_bmp::BmpProbe))
            .register_decoder(FormatId::Bmp, Box::new(primateria_format_bmp::BmpDecoder))
            .register_encoder(FormatId::Bmp, Box::new(primateria_format_bmp::BmpEncoder));
    }

    #[cfg(feature = "gif")]
    {
        registry
            .register_probe(FormatId::Gif, Box::new(primateria_format_gif::GifProbe))
            .register_decoder(FormatId::Gif, Box::new(primateria_format_gif::GifDecoder))
            .register_encoder(FormatId::Gif, Box::new(primateria_format_gif::GifEncoder));
    }

    #[cfg(feature = "tiff")]
    {
        registry
            .register_probe(FormatId::Tiff, Box::new(primateria_format_tiff::TiffProbe))
            .register_decoder(
                FormatId::Tiff,
                Box::new(primateria_format_tiff::TiffDecoder),
            )
            .register_encoder(
                FormatId::Tiff,
                Box::new(primateria_format_tiff::TiffEncoder),
            );
    }

    #[cfg(feature = "ico")]
    {
        registry
            .register_probe(FormatId::Ico, Box::new(primateria_format_ico::IcoProbe))
            .register_decoder(FormatId::Ico, Box::new(primateria_format_ico::IcoDecoder))
            .register_encoder(FormatId::Ico, Box::new(primateria_format_ico::IcoEncoder));
    }

    #[cfg(feature = "icns")]
    {
        registry
            .register_probe(FormatId::Icns, Box::new(primateria_format_icns::IcnsProbe))
            .register_decoder(
                FormatId::Icns,
                Box::new(primateria_format_icns::IcnsDecoder),
            )
            .register_encoder(
                FormatId::Icns,
                Box::new(primateria_format_icns::IcnsEncoder),
            );
    }

    #[cfg(feature = "pnm")]
    {
        registry
            .register_probe(FormatId::Pnm, Box::new(primateria_format_pnm::PnmProbe))
            .register_decoder(FormatId::Pnm, Box::new(primateria_format_pnm::PnmDecoder))
            .register_encoder(FormatId::Pnm, Box::new(primateria_format_pnm::PnmEncoder));
    }

    #[cfg(feature = "qoi")]
    {
        registry
            .register_probe(FormatId::Qoi, Box::new(primateria_format_qoi::QoiProbe))
            .register_decoder(FormatId::Qoi, Box::new(primateria_format_qoi::QoiDecoder))
            .register_encoder(FormatId::Qoi, Box::new(primateria_format_qoi::QoiEncoder));
    }

    // TGA has no magic number, so its probe answers at most `Weak` without the
    // 2.0 footer. Registered last: on a tie the first registered probe wins.
    #[cfg(feature = "tga")]
    {
        registry
            .register_probe(FormatId::Tga, Box::new(primateria_format_tga::TgaProbe))
            .register_decoder(FormatId::Tga, Box::new(primateria_format_tga::TgaDecoder))
            .register_encoder(FormatId::Tga, Box::new(primateria_format_tga::TgaEncoder));
    }

    #[cfg(feature = "pcx")]
    {
        registry
            .register_probe(FormatId::Pcx, Box::new(primateria_format_pcx::PcxProbe))
            .register_decoder(FormatId::Pcx, Box::new(primateria_format_pcx::PcxDecoder))
            .register_encoder(FormatId::Pcx, Box::new(primateria_format_pcx::PcxEncoder));
    }

    #[cfg(feature = "psd")]
    {
        registry
            .register_probe(FormatId::Psd, Box::new(primateria_format_psd::PsdProbe))
            .register_decoder(FormatId::Psd, Box::new(primateria_format_psd::PsdDecoder))
            .register_encoder(FormatId::Psd, Box::new(primateria_format_psd::PsdEncoder));
    }

    // Before XML: an SVG file is XML too, and the first registered probe wins.
    #[cfg(feature = "svg")]
    {
        registry
            .register_probe(FormatId::Svg, Box::new(primateria_format_svg::SvgProbe))
            .register_decoder(FormatId::Svg, Box::new(primateria_format_svg::SvgDecoder));
    }

    #[cfg(feature = "heic")]
    {
        registry
            .register_probe(FormatId::Heic, Box::new(primateria_format_heic::HeicProbe))
            .register_decoder(
                FormatId::Heic,
                Box::new(primateria_format_heic::HeicDecoder),
            );
    }

    #[cfg(feature = "avif")]
    {
        registry
            .register_probe(FormatId::Avif, Box::new(primateria_format_avif::AvifProbe))
            .register_decoder(
                FormatId::Avif,
                Box::new(primateria_format_avif::AvifDecoder),
            );
    }

    #[cfg(feature = "wav")]
    {
        registry
            .register_probe(FormatId::Wav, Box::new(primateria_format_wav::WavProbe))
            .register_decoder(FormatId::Wav, Box::new(primateria_format_wav::WavDecoder))
            .register_encoder(FormatId::Wav, Box::new(primateria_format_wav::WavEncoder));
    }

    #[cfg(feature = "aiff")]
    {
        registry
            .register_probe(FormatId::Aiff, Box::new(primateria_format_aiff::AiffProbe))
            .register_decoder(
                FormatId::Aiff,
                Box::new(primateria_format_aiff::AiffDecoder),
            )
            .register_encoder(
                FormatId::Aiff,
                Box::new(primateria_format_aiff::AiffEncoder),
            );
    }

    #[cfg(feature = "flac")]
    {
        registry
            .register_probe(FormatId::Flac, Box::new(primateria_format_flac::FlacProbe))
            .register_decoder(
                FormatId::Flac,
                Box::new(primateria_format_flac::FlacDecoder),
            )
            .register_encoder(
                FormatId::Flac,
                Box::new(primateria_format_flac::FlacEncoder),
            );
    }

    #[cfg(feature = "mp3")]
    {
        registry
            .register_probe(FormatId::Mp3, Box::new(primateria_format_mp3::Mp3Probe))
            .register_decoder(FormatId::Mp3, Box::new(primateria_format_mp3::Mp3Decoder))
            .register_encoder(FormatId::Mp3, Box::new(primateria_format_mp3::Mp3Encoder));
    }

    #[cfg(feature = "vorbis")]
    {
        registry
            .register_probe(
                FormatId::Vorbis,
                Box::new(primateria_format_vorbis::VorbisProbe),
            )
            .register_decoder(
                FormatId::Vorbis,
                Box::new(primateria_format_vorbis::VorbisDecoder),
            );
    }

    #[cfg(feature = "au")]
    {
        registry
            .register_probe(FormatId::Au, Box::new(primateria_format_au::AuProbe))
            .register_decoder(FormatId::Au, Box::new(primateria_format_au::AuDecoder))
            .register_encoder(FormatId::Au, Box::new(primateria_format_au::AuEncoder));
    }

    #[cfg(feature = "m4a")]
    {
        registry
            .register_probe(FormatId::M4a, Box::new(primateria_format_mp4::M4aProbe))
            .register_decoder(FormatId::M4a, Box::new(primateria_format_mp4::M4aDecoder))
            .register_encoder(FormatId::M4a, Box::new(primateria_format_mp4::M4aEncoder));
    }

    #[cfg(feature = "aac")]
    {
        registry
            .register_probe(FormatId::Aac, Box::new(primateria_format_aac::AacProbe))
            .register_decoder(FormatId::Aac, Box::new(primateria_format_aac::AacDecoder));
    }

    #[cfg(feature = "opus")]
    {
        registry
            .register_probe(FormatId::Opus, Box::new(primateria_format_opus::OpusProbe))
            .register_decoder(
                FormatId::Opus,
                Box::new(primateria_format_opus::OpusDecoder),
            );
    }

    #[cfg(feature = "mka")]
    {
        registry
            .register_probe(
                FormatId::Mka,
                Box::new(primateria_format_matroska::MatroskaProbe),
            )
            .register_decoder(
                FormatId::Mka,
                Box::new(primateria_format_matroska::MatroskaDecoder),
            );
    }

    #[cfg(feature = "json")]
    {
        registry
            .register_probe(FormatId::Json, Box::new(primateria_format_json::JsonProbe))
            .register_decoder(
                FormatId::Json,
                Box::new(primateria_format_json::JsonDecoder),
            )
            .register_encoder(
                FormatId::Json,
                Box::new(primateria_format_json::JsonEncoder),
            );
    }

    // JSON Lines answers as JSON does, so JSON wins without a hint.
    #[cfg(feature = "jsonl")]
    {
        registry
            .register_probe(
                FormatId::Jsonl,
                Box::new(primateria_format_json::JsonlProbe),
            )
            .register_decoder(
                FormatId::Jsonl,
                Box::new(primateria_format_json::JsonlDecoder),
            )
            .register_encoder(
                FormatId::Jsonl,
                Box::new(primateria_format_json::JsonlEncoder),
            );
    }

    // JSON is JSON5 too, so JSON wins without a hint.
    #[cfg(feature = "json5")]
    {
        registry
            .register_probe(
                FormatId::Json5,
                Box::new(primateria_format_json::Json5Probe),
            )
            .register_decoder(
                FormatId::Json5,
                Box::new(primateria_format_json::Json5Decoder),
            )
            .register_encoder(
                FormatId::Json5,
                Box::new(primateria_format_json::Json5Encoder),
            );
    }

    #[cfg(feature = "plist")]
    {
        registry
            .register_probe(
                FormatId::Plist,
                Box::new(primateria_format_plist::PlistProbe),
            )
            .register_decoder(
                FormatId::Plist,
                Box::new(primateria_format_plist::PlistDecoder),
            )
            .register_encoder(
                FormatId::Plist,
                Box::new(primateria_format_plist::PlistEncoder),
            );
    }

    #[cfg(feature = "xlsx")]
    {
        registry
            .register_probe(
                FormatId::Xlsx,
                Box::new(primateria_format_office::XlsxProbe),
            )
            .register_decoder(
                FormatId::Xlsx,
                Box::new(primateria_format_office::XlsxDecoder),
            )
            .register_encoder(
                FormatId::Xlsx,
                Box::new(primateria_format_office::XlsxEncoder),
            );
    }

    #[cfg(feature = "ods")]
    {
        registry
            .register_probe(FormatId::Ods, Box::new(primateria_format_office::OdsProbe))
            .register_decoder(
                FormatId::Ods,
                Box::new(primateria_format_office::OdsDecoder),
            )
            .register_encoder(
                FormatId::Ods,
                Box::new(primateria_format_office::OdsEncoder),
            );
    }

    #[cfg(feature = "xls")]
    {
        registry
            .register_probe(FormatId::Xls, Box::new(primateria_format_office::XlsProbe))
            .register_decoder(
                FormatId::Xls,
                Box::new(primateria_format_office::XlsDecoder),
            );
    }

    #[cfg(feature = "xml")]
    {
        registry
            .register_probe(FormatId::Xml, Box::new(primateria_format_xml::XmlProbe))
            .register_decoder(FormatId::Xml, Box::new(primateria_format_xml::XmlDecoder))
            .register_encoder(FormatId::Xml, Box::new(primateria_format_xml::XmlEncoder));
    }

    #[cfg(feature = "toml")]
    {
        registry
            .register_probe(FormatId::Toml, Box::new(primateria_format_toml::TomlProbe))
            .register_decoder(
                FormatId::Toml,
                Box::new(primateria_format_toml::TomlDecoder),
            )
            .register_encoder(
                FormatId::Toml,
                Box::new(primateria_format_toml::TomlEncoder),
            );
    }

    #[cfg(feature = "ini")]
    {
        registry
            .register_probe(FormatId::Ini, Box::new(primateria_format_ini::IniProbe))
            .register_decoder(FormatId::Ini, Box::new(primateria_format_ini::IniDecoder))
            .register_encoder(FormatId::Ini, Box::new(primateria_format_ini::IniEncoder));
    }

    #[cfg(feature = "srt")]
    {
        registry
            .register_probe(
                FormatId::Srt,
                Box::new(primateria_format_subtitle::SrtProbe),
            )
            .register_decoder(
                FormatId::Srt,
                Box::new(primateria_format_subtitle::SrtDecoder),
            )
            .register_encoder(
                FormatId::Srt,
                Box::new(primateria_format_subtitle::SrtEncoder),
            );
    }

    #[cfg(feature = "vtt")]
    {
        registry
            .register_probe(
                FormatId::Vtt,
                Box::new(primateria_format_subtitle::VttProbe),
            )
            .register_decoder(
                FormatId::Vtt,
                Box::new(primateria_format_subtitle::VttDecoder),
            )
            .register_encoder(
                FormatId::Vtt,
                Box::new(primateria_format_subtitle::VttEncoder),
            );
    }

    #[cfg(feature = "ass")]
    {
        registry
            .register_probe(
                FormatId::Ass,
                Box::new(primateria_format_subtitle::AssProbe),
            )
            .register_decoder(
                FormatId::Ass,
                Box::new(primateria_format_subtitle::AssDecoder),
            )
            .register_encoder(
                FormatId::Ass,
                Box::new(primateria_format_subtitle::AssEncoder),
            );
    }

    #[cfg(feature = "vcf")]
    {
        registry
            .register_probe(FormatId::Vcf, Box::new(primateria_format_vobject::VcfProbe))
            .register_decoder(
                FormatId::Vcf,
                Box::new(primateria_format_vobject::VcfDecoder),
            )
            .register_encoder(
                FormatId::Vcf,
                Box::new(primateria_format_vobject::VcfEncoder),
            );
    }

    #[cfg(feature = "ics")]
    {
        registry
            .register_probe(FormatId::Ics, Box::new(primateria_format_vobject::IcsProbe))
            .register_decoder(
                FormatId::Ics,
                Box::new(primateria_format_vobject::IcsDecoder),
            )
            .register_encoder(
                FormatId::Ics,
                Box::new(primateria_format_vobject::IcsEncoder),
            );
    }

    #[cfg(feature = "tsv")]
    {
        registry
            .register_probe(FormatId::Tsv, Box::new(primateria_format_csv::TsvProbe))
            .register_decoder(FormatId::Tsv, Box::new(primateria_format_csv::TsvDecoder))
            .register_encoder(FormatId::Tsv, Box::new(primateria_format_csv::TsvEncoder));
    }

    #[cfg(feature = "csv")]
    {
        registry
            .register_probe(FormatId::Csv, Box::new(primateria_format_csv::CsvProbe))
            .register_decoder(FormatId::Csv, Box::new(primateria_format_csv::CsvDecoder))
            .register_encoder(FormatId::Csv, Box::new(primateria_format_csv::CsvEncoder));
    }

    #[cfg(feature = "yaml")]
    {
        registry
            .register_probe(FormatId::Yaml, Box::new(primateria_format_yaml::YamlProbe))
            .register_decoder(
                FormatId::Yaml,
                Box::new(primateria_format_yaml::YamlDecoder),
            )
            .register_encoder(
                FormatId::Yaml,
                Box::new(primateria_format_yaml::YamlEncoder),
            );
    }

    // Binary formats with no magic: the text data formats above claim short text first.
    #[cfg(feature = "msgpack")]
    {
        registry
            .register_probe(
                FormatId::Msgpack,
                Box::new(primateria_format_msgpack::MsgpackProbe),
            )
            .register_decoder(
                FormatId::Msgpack,
                Box::new(primateria_format_msgpack::MsgpackDecoder),
            )
            .register_encoder(
                FormatId::Msgpack,
                Box::new(primateria_format_msgpack::MsgpackEncoder),
            );
    }

    #[cfg(feature = "cbor")]
    {
        registry
            .register_probe(FormatId::Cbor, Box::new(primateria_format_cbor::CborProbe))
            .register_decoder(
                FormatId::Cbor,
                Box::new(primateria_format_cbor::CborDecoder),
            )
            .register_encoder(
                FormatId::Cbor,
                Box::new(primateria_format_cbor::CborEncoder),
            );
    }

    #[cfg(feature = "bson")]
    {
        registry
            .register_probe(FormatId::Bson, Box::new(primateria_format_bson::BsonProbe))
            .register_decoder(
                FormatId::Bson,
                Box::new(primateria_format_bson::BsonDecoder),
            )
            .register_encoder(
                FormatId::Bson,
                Box::new(primateria_format_bson::BsonEncoder),
            );
    }

    // Any text is Markdown, so its `Weak` probe goes last: it decides only for
    // a `.md` name or text no other format claims.
    #[cfg(feature = "markdown")]
    {
        registry
            .register_probe(
                FormatId::Markdown,
                Box::new(primateria_format_markdown::MarkdownProbe),
            )
            .register_decoder(
                FormatId::Markdown,
                Box::new(primateria_format_markdown::MarkdownDecoder),
            )
            .register_encoder(
                FormatId::Markdown,
                Box::new(primateria_format_markdown::MarkdownEncoder),
            );
    }

    // A page with `<!DOCTYPE html>` or `<html>` is `Certain`; other text is
    // `Weak`, so XML's and Markdown's probes, earlier, take an unnamed fragment.
    #[cfg(feature = "html")]
    {
        registry
            .register_probe(FormatId::Html, Box::new(primateria_format_html::HtmlProbe))
            .register_decoder(
                FormatId::Html,
                Box::new(primateria_format_html::HtmlDecoder),
            )
            .register_encoder(
                FormatId::Html,
                Box::new(primateria_format_html::HtmlEncoder),
            );
    }

    #[cfg(feature = "text")]
    {
        registry
            .register_probe(FormatId::Text, Box::new(primateria_format_text::TextProbe))
            .register_decoder(
                FormatId::Text,
                Box::new(primateria_format_text::TextDecoder),
            )
            .register_encoder(
                FormatId::Text,
                Box::new(primateria_format_text::TextEncoder),
            );
    }

    // Most text could be AsciiDoc, so Markdown and plain text win without a hint.
    #[cfg(feature = "adoc")]
    {
        registry
            .register_probe(
                FormatId::Adoc,
                Box::new(primateria_format_asciidoc::AdocProbe),
            )
            .register_decoder(
                FormatId::Adoc,
                Box::new(primateria_format_asciidoc::AdocDecoder),
            )
            .register_encoder(
                FormatId::Adoc,
                Box::new(primateria_format_asciidoc::AdocEncoder),
            );
    }

    #[cfg(feature = "docx")]
    {
        registry
            .register_probe(
                FormatId::Docx,
                Box::new(primateria_format_office::DocxProbe),
            )
            .register_decoder(
                FormatId::Docx,
                Box::new(primateria_format_office::DocxDecoder),
            )
            .register_encoder(
                FormatId::Docx,
                Box::new(primateria_format_office::DocxEncoder),
            );
    }

    #[cfg(feature = "odt")]
    {
        registry
            .register_probe(FormatId::Odt, Box::new(primateria_format_office::OdtProbe))
            .register_decoder(
                FormatId::Odt,
                Box::new(primateria_format_office::OdtDecoder),
            )
            .register_encoder(
                FormatId::Odt,
                Box::new(primateria_format_office::OdtEncoder),
            );
    }

    #[cfg(feature = "rtf")]
    {
        registry
            .register_probe(FormatId::Rtf, Box::new(primateria_format_office::RtfProbe))
            .register_decoder(
                FormatId::Rtf,
                Box::new(primateria_format_office::RtfDecoder),
            )
            .register_encoder(
                FormatId::Rtf,
                Box::new(primateria_format_office::RtfEncoder),
            );
    }

    #[cfg(feature = "doc")]
    {
        registry
            .register_probe(FormatId::Doc, Box::new(primateria_format_office::DocProbe))
            .register_decoder(
                FormatId::Doc,
                Box::new(primateria_format_office::DocDecoder),
            );
    }

    #[cfg(feature = "pptx")]
    {
        registry
            .register_probe(
                FormatId::Pptx,
                Box::new(primateria_format_office::PptxProbe),
            )
            .register_decoder(
                FormatId::Pptx,
                Box::new(primateria_format_office::PptxDecoder),
            );
    }

    #[cfg(feature = "odp")]
    {
        registry
            .register_probe(FormatId::Odp, Box::new(primateria_format_office::OdpProbe))
            .register_decoder(
                FormatId::Odp,
                Box::new(primateria_format_office::OdpDecoder),
            );
    }

    #[cfg(feature = "epub")]
    {
        registry
            .register_probe(
                FormatId::Epub,
                Box::new(primateria_format_office::EpubProbe),
            )
            .register_decoder(
                FormatId::Epub,
                Box::new(primateria_format_office::EpubDecoder),
            )
            .register_encoder(
                FormatId::Epub,
                Box::new(primateria_format_office::EpubEncoder),
            );
    }

    #[cfg(feature = "mobi")]
    {
        registry
            .register_probe(
                FormatId::Mobi,
                Box::new(primateria_format_office::MobiProbe),
            )
            .register_decoder(
                FormatId::Mobi,
                Box::new(primateria_format_office::MobiDecoder),
            );
    }
    #[cfg(feature = "pdf")]
    {
        registry
            .register_probe(FormatId::Pdf, Box::new(primateria_format_pdf::PdfProbe))
            .register_decoder(FormatId::Pdf, Box::new(primateria_format_pdf::PdfDecoder))
            .register_encoder(FormatId::Pdf, Box::new(primateria_format_pdf::PdfEncoder));
    }

    #[cfg(feature = "ipynb")]
    {
        registry
            .register_probe(
                FormatId::Ipynb,
                Box::new(primateria_format_jupyter::IpynbProbe),
            )
            .register_decoder(
                FormatId::Ipynb,
                Box::new(primateria_format_jupyter::IpynbDecoder),
            );
    }

    #[cfg(feature = "eml")]
    {
        registry
            .register_probe(FormatId::Eml, Box::new(primateria_format_eml::EmlProbe))
            .register_decoder(FormatId::Eml, Box::new(primateria_format_eml::EmlDecoder));
    }

    #[cfg(feature = "ttf")]
    {
        registry
            .register_probe(FormatId::Ttf, Box::new(primateria_format_font::TtfProbe))
            .register_decoder(FormatId::Ttf, Box::new(primateria_format_font::TtfDecoder))
            .register_encoder(FormatId::Ttf, Box::new(primateria_format_font::TtfEncoder));
    }

    #[cfg(feature = "woff")]
    {
        registry
            .register_probe(FormatId::Woff, Box::new(primateria_format_font::WoffProbe))
            .register_decoder(
                FormatId::Woff,
                Box::new(primateria_format_font::WoffDecoder),
            )
            .register_encoder(
                FormatId::Woff,
                Box::new(primateria_format_font::WoffEncoder),
            );
    }

    #[cfg(feature = "woff2")]
    {
        registry
            .register_probe(
                FormatId::Woff2,
                Box::new(primateria_format_font::Woff2Probe),
            )
            .register_decoder(
                FormatId::Woff2,
                Box::new(primateria_format_font::Woff2Decoder),
            )
            .register_encoder(
                FormatId::Woff2,
                Box::new(primateria_format_font::Woff2Encoder),
            );
    }

    registry
}
