/// A format. [`FormatId::ALL`] lists them; [`FormatId::from_name`] reads names and extensions such as `"jpg"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum FormatId {
    /// PNG.
    Png,
    /// WebP.
    Webp,
    /// JPEG.
    Jpeg,
    /// Windows BMP.
    Bmp,
    /// GIF.
    Gif,
    /// TIFF.
    Tiff,
    /// ICO and CUR icons.
    Ico,
    /// macOS icons.
    Icns,
    /// Netpbm: PBM, PGM, PPM and PAM.
    Pnm,
    /// QOI.
    Qoi,
    /// Truevision TGA.
    Tga,
    /// PCX, ZSoft Paintbrush.
    Pcx,
    /// Photoshop document (composite image).
    Psd,
    /// Scalable Vector Graphics, drawn as pixels.
    Svg,
    /// HEIC, photos coded as HEVC.
    Heic,
    /// AVIF, images coded as AV1.
    Avif,
    /// WAV.
    Wav,
    /// AIFF and AIFF-C.
    Aiff,
    /// FLAC.
    Flac,
    /// MP3 (MPEG audio Layer III).
    Mp3,
    /// Ogg Vorbis.
    Vorbis,
    /// Sun/NeXT AU.
    Au,
    /// The sound of M4A, MP4 and QuickTime files.
    M4a,
    /// AAC in ADTS frames.
    Aac,
    /// Opus in Ogg.
    Opus,
    /// The sound of WebM and Matroska (MKA, MKV) files.
    Mka,
    /// JSON.
    Json,
    /// YAML.
    Yaml,
    /// TOML.
    Toml,
    /// INI configuration file.
    Ini,
    /// SubRip subtitles.
    Srt,
    /// WebVTT subtitles.
    Vtt,
    /// Advanced SubStation Alpha and SubStation Alpha subtitles.
    Ass,
    /// vCard contacts.
    Vcf,
    /// iCalendar events and tasks.
    Ics,
    /// CSV.
    Csv,
    /// Tab-separated values.
    Tsv,
    /// XML.
    Xml,
    /// JSON Lines: one JSON value per line.
    Jsonl,
    /// JSON5, and JSON with comments.
    Json5,
    /// MessagePack.
    Msgpack,
    /// CBOR.
    Cbor,
    /// BSON, MongoDB's binary JSON.
    Bson,
    /// Apple property list, XML or binary.
    Plist,
    /// Excel workbook (Office Open XML).
    Xlsx,
    /// OpenDocument spreadsheet.
    Ods,
    /// Excel 97 to 2003 workbook.
    Xls,
    /// Markdown (CommonMark).
    Markdown,
    /// HTML.
    Html,
    /// Plain text.
    Text,
    /// AsciiDoc.
    Adoc,
    /// Word document (Office Open XML).
    Docx,
    /// OpenDocument text document.
    Odt,
    /// Rich Text Format.
    Rtf,
    /// Word 97 to 2003 document.
    Doc,
    /// PowerPoint presentation (Office Open XML).
    Pptx,
    /// OpenDocument presentation.
    Odp,
    /// EPUB e-book.
    Epub,
    /// Mobipocket and old Kindle books.
    Mobi,
    /// PDF.
    Pdf,
    /// Jupyter notebooks.
    Ipynb,
    /// E-mail messages.
    Eml,
    /// TrueType and OpenType fonts, with the extensions `ttf` and `otf`.
    Ttf,
    /// Web Open Font Format 1.0.
    Woff,
    /// Web Open Font Format 2.0.
    Woff2,
}

/// What kind of object a format holds. Conversion stays within one class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Class {
    /// Still images.
    Image,
    /// Sampled audio.
    Audio,
    /// Structured data: values, arrays and maps.
    Data,
    /// Text with structure: headings, lists, links. Markdown and HTML.
    Document,
    /// Fonts: the shapes of letters.
    Font,
}

impl Class {
    /// `"image" | "audio" | "data" | "document" | "font"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Class::Image => "image",
            Class::Audio => "audio",
            Class::Data => "data",
            Class::Document => "document",
            Class::Font => "font",
        }
    }
}

impl std::fmt::Display for Class {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FormatId {
    /// Every format, in declaration order.
    pub const ALL: &'static [FormatId] = &[
        FormatId::Png,
        FormatId::Webp,
        FormatId::Jpeg,
        FormatId::Bmp,
        FormatId::Gif,
        FormatId::Tiff,
        FormatId::Ico,
        FormatId::Icns,
        FormatId::Pnm,
        FormatId::Qoi,
        FormatId::Tga,
        FormatId::Pcx,
        FormatId::Psd,
        FormatId::Svg,
        FormatId::Heic,
        FormatId::Avif,
        FormatId::Wav,
        FormatId::Aiff,
        FormatId::Flac,
        FormatId::Mp3,
        FormatId::Vorbis,
        FormatId::Au,
        FormatId::M4a,
        FormatId::Aac,
        FormatId::Opus,
        FormatId::Mka,
        FormatId::Json,
        FormatId::Yaml,
        FormatId::Toml,
        FormatId::Ini,
        FormatId::Srt,
        FormatId::Vtt,
        FormatId::Ass,
        FormatId::Vcf,
        FormatId::Ics,
        FormatId::Csv,
        FormatId::Tsv,
        FormatId::Xml,
        FormatId::Jsonl,
        FormatId::Json5,
        FormatId::Msgpack,
        FormatId::Cbor,
        FormatId::Bson,
        FormatId::Plist,
        FormatId::Xlsx,
        FormatId::Ods,
        FormatId::Xls,
        FormatId::Markdown,
        FormatId::Html,
        FormatId::Text,
        FormatId::Adoc,
        FormatId::Docx,
        FormatId::Odt,
        FormatId::Rtf,
        FormatId::Doc,
        FormatId::Pptx,
        FormatId::Odp,
        FormatId::Epub,
        FormatId::Mobi,
        FormatId::Pdf,
        FormatId::Ipynb,
        FormatId::Eml,
        FormatId::Ttf,
        FormatId::Woff,
        FormatId::Woff2,
    ];

    /// The lowercase name: `"png"`, `"wav"`, `"json"`, ... (`Vorbis` is `"vorbis"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            FormatId::Png => "png",
            FormatId::Webp => "webp",
            FormatId::Jpeg => "jpeg",
            FormatId::Bmp => "bmp",
            FormatId::Gif => "gif",
            FormatId::Tiff => "tiff",
            FormatId::Ico => "ico",
            FormatId::Icns => "icns",
            FormatId::Pnm => "pnm",
            FormatId::Qoi => "qoi",
            FormatId::Tga => "tga",
            FormatId::Pcx => "pcx",
            FormatId::Psd => "psd",
            FormatId::Svg => "svg",
            FormatId::Heic => "heic",
            FormatId::Avif => "avif",
            FormatId::Wav => "wav",
            FormatId::Aiff => "aiff",
            FormatId::Flac => "flac",
            FormatId::Mp3 => "mp3",
            FormatId::Vorbis => "vorbis",
            FormatId::Au => "au",
            FormatId::M4a => "m4a",
            FormatId::Aac => "aac",
            FormatId::Opus => "opus",
            FormatId::Mka => "mka",
            FormatId::Json => "json",
            FormatId::Yaml => "yaml",
            FormatId::Toml => "toml",
            FormatId::Ini => "ini",
            FormatId::Srt => "srt",
            FormatId::Vtt => "vtt",
            FormatId::Ass => "ass",
            FormatId::Vcf => "vcf",
            FormatId::Ics => "ics",
            FormatId::Csv => "csv",
            FormatId::Tsv => "tsv",
            FormatId::Xml => "xml",
            FormatId::Jsonl => "jsonl",
            FormatId::Json5 => "json5",
            FormatId::Msgpack => "msgpack",
            FormatId::Cbor => "cbor",
            FormatId::Bson => "bson",
            FormatId::Plist => "plist",
            FormatId::Xlsx => "xlsx",
            FormatId::Ods => "ods",
            FormatId::Xls => "xls",
            FormatId::Markdown => "markdown",
            FormatId::Html => "html",
            FormatId::Text => "text",
            FormatId::Adoc => "adoc",
            FormatId::Docx => "docx",
            FormatId::Odt => "odt",
            FormatId::Rtf => "rtf",
            FormatId::Doc => "doc",
            FormatId::Pptx => "pptx",
            FormatId::Odp => "odp",
            FormatId::Epub => "epub",
            FormatId::Mobi => "mobi",
            FormatId::Pdf => "pdf",
            FormatId::Ipynb => "ipynb",
            FormatId::Eml => "eml",
            FormatId::Ttf => "ttf",
            FormatId::Woff => "woff",
            FormatId::Woff2 => "woff2",
        }
    }

    /// Case-insensitive; also accepts `"jpg"` (= Jpeg), `"tif"` (= Tiff),
    /// the Netpbm extensions `"pbm"`, `"pgm"`, `"ppm"`, `"pam"` (= Pnm),
    /// `"aif"`, `"aifc"` (= Aiff), `"ogg"`, `"oga"` (= Vorbis), `"snd"` (= Au), `"yml"` (= Yaml),
    /// `"ndjson"` (= Jsonl), `"md"` (= Markdown) and `"htm"` (= Html).
    pub fn from_name(name: &str) -> Option<FormatId> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "png" => Some(FormatId::Png),
            "webp" => Some(FormatId::Webp),
            "jpeg" | "jpg" => Some(FormatId::Jpeg),
            "bmp" => Some(FormatId::Bmp),
            "gif" => Some(FormatId::Gif),
            "tiff" | "tif" => Some(FormatId::Tiff),
            "ico" => Some(FormatId::Ico),
            "icns" => Some(FormatId::Icns),
            "pnm" | "pbm" | "pgm" | "ppm" | "pam" => Some(FormatId::Pnm),
            "qoi" => Some(FormatId::Qoi),
            "tga" => Some(FormatId::Tga),
            "pcx" => Some(FormatId::Pcx),
            "psd" => Some(FormatId::Psd),
            "svg" => Some(FormatId::Svg),
            "heic" | "heif" => Some(FormatId::Heic),
            "avif" => Some(FormatId::Avif),
            "wav" => Some(FormatId::Wav),
            "aiff" | "aif" | "aifc" => Some(FormatId::Aiff),
            "flac" => Some(FormatId::Flac),
            "mp3" => Some(FormatId::Mp3),
            "vorbis" | "ogg" | "oga" => Some(FormatId::Vorbis),
            "au" | "snd" => Some(FormatId::Au),
            "m4a" | "m4b" | "mp4" | "m4v" | "mov" => Some(FormatId::M4a),
            "aac" => Some(FormatId::Aac),
            "opus" => Some(FormatId::Opus),
            "mka" | "mkv" | "webm" => Some(FormatId::Mka),
            "json" => Some(FormatId::Json),
            "yaml" | "yml" => Some(FormatId::Yaml),
            "toml" => Some(FormatId::Toml),
            "ini" => Some(FormatId::Ini),
            "srt" => Some(FormatId::Srt),
            "vtt" => Some(FormatId::Vtt),
            "ass" | "ssa" => Some(FormatId::Ass),
            "vcf" | "vcard" => Some(FormatId::Vcf),
            "ics" | "ical" => Some(FormatId::Ics),
            "csv" => Some(FormatId::Csv),
            "tsv" => Some(FormatId::Tsv),
            "xml" => Some(FormatId::Xml),
            "jsonl" | "ndjson" => Some(FormatId::Jsonl),
            "json5" | "jsonc" => Some(FormatId::Json5),
            "msgpack" => Some(FormatId::Msgpack),
            "cbor" => Some(FormatId::Cbor),
            "bson" => Some(FormatId::Bson),
            "plist" => Some(FormatId::Plist),
            "xlsx" => Some(FormatId::Xlsx),
            "ods" => Some(FormatId::Ods),
            "xls" => Some(FormatId::Xls),
            "markdown" | "md" => Some(FormatId::Markdown),
            "html" | "htm" => Some(FormatId::Html),
            "text" | "txt" => Some(FormatId::Text),
            "adoc" | "asciidoc" => Some(FormatId::Adoc),
            "docx" => Some(FormatId::Docx),
            "odt" => Some(FormatId::Odt),
            "rtf" => Some(FormatId::Rtf),
            "doc" => Some(FormatId::Doc),
            "pptx" => Some(FormatId::Pptx),
            "odp" => Some(FormatId::Odp),
            "epub" => Some(FormatId::Epub),
            "mobi" | "prc" | "azw" => Some(FormatId::Mobi),
            "pdf" => Some(FormatId::Pdf),
            "ipynb" | "jupyter" => Some(FormatId::Ipynb),
            "eml" => Some(FormatId::Eml),
            "ttf" | "otf" => Some(FormatId::Ttf),
            "woff" => Some(FormatId::Woff),
            "woff2" => Some(FormatId::Woff2),
            _ => None,
        }
    }
}

impl FormatId {
    /// The class of this format's objects.
    pub const fn class(self) -> Class {
        match self {
            FormatId::Png
            | FormatId::Webp
            | FormatId::Jpeg
            | FormatId::Bmp
            | FormatId::Gif
            | FormatId::Tiff
            | FormatId::Ico
            | FormatId::Icns
            | FormatId::Pnm
            | FormatId::Qoi
            | FormatId::Tga
            | FormatId::Pcx
            | FormatId::Psd
            | FormatId::Svg
            | FormatId::Heic
            | FormatId::Avif => Class::Image,
            FormatId::Wav
            | FormatId::Aiff
            | FormatId::Flac
            | FormatId::Mp3
            | FormatId::Vorbis
            | FormatId::Au
            | FormatId::M4a
            | FormatId::Aac
            | FormatId::Opus
            | FormatId::Mka => Class::Audio,
            FormatId::Json
            | FormatId::Yaml
            | FormatId::Toml
            | FormatId::Ini
            | FormatId::Srt
            | FormatId::Vtt
            | FormatId::Ass
            | FormatId::Vcf
            | FormatId::Ics
            | FormatId::Csv
            | FormatId::Tsv
            | FormatId::Xml
            | FormatId::Jsonl
            | FormatId::Json5
            | FormatId::Msgpack
            | FormatId::Cbor
            | FormatId::Bson
            | FormatId::Plist
            | FormatId::Xlsx
            | FormatId::Ods
            | FormatId::Xls => Class::Data,
            FormatId::Markdown
            | FormatId::Html
            | FormatId::Text
            | FormatId::Adoc
            | FormatId::Docx
            | FormatId::Odt
            | FormatId::Rtf
            | FormatId::Doc
            | FormatId::Pptx
            | FormatId::Odp
            | FormatId::Epub
            | FormatId::Mobi
            | FormatId::Pdf
            | FormatId::Ipynb
            | FormatId::Eml => Class::Document,
            FormatId::Ttf | FormatId::Woff | FormatId::Woff2 => Class::Font,
        }
    }

    /// Whether a file of this format can become one of `to`: a format of its own class,
    /// a PDF page of an image, a document of data, or data of a document's tables.
    pub const fn converts_to(self, to: FormatId) -> bool {
        match (self.class(), to.class()) {
            (Class::Image, Class::Document) => matches!(to, FormatId::Pdf),
            (Class::Image, Class::Image)
            | (Class::Audio, Class::Audio)
            | (Class::Font, Class::Font)
            | (Class::Data | Class::Document, Class::Data | Class::Document) => true,
            _ => false,
        }
    }
}

impl std::fmt::Display for FormatId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_str_roundtrip() {
        for &id in FormatId::ALL {
            assert_eq!(FormatId::from_name(id.as_str()), Some(id));
        }
    }

    #[test]
    fn from_name_is_case_insensitive() {
        assert_eq!(FormatId::from_name("PNG"), Some(FormatId::Png));
        assert_eq!(FormatId::from_name("WebP"), Some(FormatId::Webp));
        assert_eq!(FormatId::from_name("TiFf"), Some(FormatId::Tiff));
    }

    #[test]
    fn from_name_accepts_short_aliases() {
        assert_eq!(FormatId::from_name("jpg"), Some(FormatId::Jpeg));
        assert_eq!(FormatId::from_name("tif"), Some(FormatId::Tiff));
        for netpbm in ["pbm", "pgm", "ppm", "pam"] {
            assert_eq!(FormatId::from_name(netpbm), Some(FormatId::Pnm));
        }
        for (alias, id) in [
            ("aif", FormatId::Aiff),
            ("aifc", FormatId::Aiff),
            ("ogg", FormatId::Vorbis),
            ("snd", FormatId::Au),
            ("mp4", FormatId::M4a),
            ("mov", FormatId::M4a),
            ("mkv", FormatId::Mka),
            ("webm", FormatId::Mka),
            ("oga", FormatId::Vorbis),
            ("yml", FormatId::Yaml),
            ("ndjson", FormatId::Jsonl),
            ("md", FormatId::Markdown),
            ("htm", FormatId::Html),
        ] {
            assert_eq!(FormatId::from_name(alias), Some(id));
        }
    }

    #[test]
    fn class_of_every_format() {
        let class_of = |name: &str| FormatId::from_name(name).unwrap().class();
        for name in [
            "png", "webp", "jpeg", "bmp", "gif", "tiff", "ico", "pnm", "qoi", "tga", "pcx", "psd",
            "svg", "heic", "avif",
        ] {
            assert_eq!(class_of(name), Class::Image, "{name}");
        }
        for name in [
            "wav", "aiff", "flac", "mp3", "vorbis", "au", "m4a", "aac", "opus", "mka",
        ] {
            assert_eq!(class_of(name), Class::Audio, "{name}");
        }
        for name in [
            "json", "yaml", "toml", "ini", "srt", "vtt", "csv", "tsv", "xml", "jsonl", "msgpack",
            "cbor", "bson", "plist", "xlsx", "ods", "xls",
        ] {
            assert_eq!(class_of(name), Class::Data, "{name}");
        }
        for name in [
            "markdown", "html", "text", "docx", "odt", "rtf", "doc", "pptx", "odp", "epub", "pdf",
        ] {
            assert_eq!(class_of(name), Class::Document, "{name}");
        }
        for name in ["ttf", "otf", "woff", "woff2"] {
            assert_eq!(class_of(name), Class::Font, "{name}");
        }
        assert_eq!(FormatId::ALL.len(), 65);
    }

    #[test]
    fn what_converts_to_what() {
        use FormatId::{Csv, Docx, Markdown, Pdf, Png, Ttf, Wav, Webp, Woff2, Xlsx};
        for (from, to) in [
            (Png, Webp),
            (Png, Pdf),
            (Xlsx, Docx),
            (Docx, Csv),
            (Docx, Markdown),
            (Ttf, Woff2),
        ] {
            assert!(from.converts_to(to), "{from} to {to}");
        }
        for (from, to) in [
            (Png, Wav),
            (Png, Docx),
            (Pdf, Png),
            (Csv, Png),
            (Wav, Csv),
            (Ttf, Pdf),
        ] {
            assert!(!from.converts_to(to), "{from} to {to}");
        }
    }

    #[test]
    fn class_display() {
        assert_eq!(Class::Audio.to_string(), "audio");
    }

    #[test]
    fn from_name_rejects_unknown() {
        assert_eq!(FormatId::from_name("xyz"), None);
        assert_eq!(FormatId::from_name(""), None);
        assert_eq!(FormatId::from_name("png "), None);
    }

    #[test]
    fn display_matches_as_str() {
        assert_eq!(format!("{}", FormatId::Png), "png");
    }
}
