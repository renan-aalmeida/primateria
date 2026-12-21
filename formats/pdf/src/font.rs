//! Fonts: how to split shown strings into codes, and each code's text and width.

use primateria_core::{Error, Result};

use crate::cmap::CMap;
use crate::encoding::{base_char, Base, GLYPH_NAMES};
use crate::file::File;
use crate::object::{Dict, Obj};

/// Advance widths of Helvetica from 0x20 to 0x7E, for the standard fonts, which
/// files may name without widths.
// shortcut: used for Times too, whose letters are up to a fifth narrower; add its
// own widths if words run together in files that place them without spaces.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// How a shown string splits into codes.
enum Codes {
    One,
    Two,
    /// By the code spaces of an embedded map, which also gives glyph numbers.
    Map(CMap),
    /// By the code spaces of the `ToUnicode` map.
    ToUnicode,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
}

pub(crate) struct Font {
    codes: Codes,
    to_unicode: Option<CMap>,
    /// Text per code of a simple font.
    simple: Vec<Option<String>>,
    /// Codes are UTF-16 themselves.
    utf16: bool,
    /// Width runs by first and last glyph number, sorted, in text space units.
    widths: Vec<(u32, u32, f64)>,
    default_width: f64,
    /// Text height over font size: 1, but for Type 3 fonts.
    pub(crate) height: f64,
    pub(crate) style: Style,
}

/// One shown code.
pub(crate) struct Glyph {
    /// `None` when the font does not say.
    pub(crate) text: Option<String>,
    pub(crate) width: f64,
    /// A single-byte 32, which word spacing widens.
    pub(crate) is_space: bool,
}

const NO_MAP: Error = Error::UnsupportedFeature("pdf: font without a Unicode map");

impl Font {
    /// `NO_MAP` for a font that gives no way from its codes to text;
    /// `UnsupportedFeature("pdf: vertical text")`.
    pub(crate) fn load(file: &File, dict: &Dict, max: u64) -> Result<Font> {
        let composite = file.get(dict, "Subtype").name() == Some(b"Type0");
        let to_unicode = match file.get(dict, "ToUnicode") {
            Obj::Stream(dict, data) => {
                Some(CMap::parse(&file.data(dict, data.clone())?, max)?).filter(CMap::has_text)
            }
            _ => None,
        };
        let mut font = Font {
            codes: Codes::One,
            to_unicode,
            simple: Vec::new(),
            utf16: false,
            widths: Vec::new(),
            default_width: 0.0,
            height: 1.0,
            style: Style::default(),
        };
        if composite {
            font.load_composite(file, dict, max)?;
        } else {
            font.load_simple(file, dict)?;
        }
        font.widths
            .sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        // Not every fixed-width font says so in its name or flags.
        let mut widths = font.widths.iter().map(|&(.., width)| width);
        if let Some(width) = widths.next().filter(|_| font.widths.len() >= 8) {
            font.style.mono |= width > 0.0 && widths.all(|w| (w - width).abs() < 0.001);
        }
        Ok(font)
    }

    fn load_composite(&mut self, file: &File, dict: &Dict, max: u64) -> Result<()> {
        let fonts = file.get(dict, "DescendantFonts").array();
        let descendant = fonts.first().and_then(|font| file.resolve(font).dict());
        let descendant = descendant.ok_or(Error::Corrupt("pdf: font without its descendant"))?;
        let identity = |name: &[u8]| name.starts_with(b"Identity");
        self.utf16 = file.get(dict, "ToUnicode").name().is_some_and(identity);
        self.codes = match file.get(dict, "Encoding") {
            Obj::Stream(dict, data) => {
                Codes::Map(CMap::parse(&file.data(dict, data.clone())?, max)?)
            }
            Obj::Name(name) if name.ends_with(b"-V") => {
                return Err(Error::UnsupportedFeature("pdf: vertical text"));
            }
            Obj::Name(name) if identity(name) => Codes::Two,
            Obj::Name(name)
                if name.starts_with(b"Uni")
                    && !name.windows(4).any(|w| w == b"UTF8" || w == b"UTF3") =>
            {
                self.utf16 = true;
                Codes::Two
            }
            // shortcut: the other predefined maps, for East Asian encodings, are not
            // built in, so such a font needs a `ToUnicode` map.
            _ if self.to_unicode.is_some() => Codes::ToUnicode,
            _ => return Err(NO_MAP),
        };
        if self.to_unicode.is_none() && !self.utf16 {
            return Err(NO_MAP);
        }
        self.default_width = file.get(descendant, "DW").num().unwrap_or(1000.0) / 1000.0;
        // `first [w w w]` or `first last w`.
        let mut runs = file
            .get(descendant, "W")
            .array()
            .iter()
            .map(|w| file.resolve(w));
        while let (Some(first), Some(second)) = (runs.next().and_then(Obj::num), runs.next()) {
            let first = first as u32;
            if let Some(last) = second.num() {
                let width = runs.next().and_then(Obj::num).unwrap_or(0.0);
                self.widths.push((first, last as u32, width / 1000.0));
            } else {
                for (i, width) in second.array().iter().enumerate() {
                    let glyph = first.saturating_add(i as u32);
                    let width = file.resolve(width).num().unwrap_or(0.0);
                    self.widths.push((glyph, glyph, width / 1000.0));
                }
            }
        }
        self.set_style(file, descendant);
        Ok(())
    }

    fn load_simple(&mut self, file: &File, dict: &Dict) -> Result<()> {
        let name = self.set_style(file, dict);
        let empty = Dict::new();
        let descriptor = file.get(dict, "FontDescriptor").dict().unwrap_or(&empty);

        let encoding = file.get(dict, "Encoding");
        let base_name = match encoding {
            Obj::Dict(encoding) => file.get(encoding, "BaseEncoding").name(),
            encoding => encoding.name(),
        };
        let mut own_names = Vec::new();
        let base = match base_name {
            Some(b"WinAnsiEncoding") => Base::WinAnsi,
            Some(b"MacRomanEncoding") => Base::MacRoman,
            Some(b"StandardEncoding") => Base::Standard,
            _ if name.contains("Symbol") => Base::Symbol,
            _ if name.contains("Dingbats") => Base::Dingbats,
            _ => {
                if let Obj::Stream(dict, data) = file.get(descriptor, "FontFile") {
                    own_names = type_1_encoding(&file.data(dict, data.clone())?);
                }
                let has = |key| *file.get(descriptor, key) != Obj::Null;
                let symbolic = file.get(descriptor, "Flags").num().unwrap_or(0.0) as u32 & 4 != 0;
                // shortcut: the encoding inside an embedded TrueType or CFF font is not
                // read; read its tables if files without a `ToUnicode` map turn up.
                if symbolic && (has("FontFile2") || has("FontFile3")) {
                    Base::Unknown
                } else if file.get(dict, "Subtype").name() == Some(b"TrueType") {
                    Base::WinAnsi
                } else {
                    Base::Standard
                }
            }
        };
        self.simple = (0..=255u8)
            .map(|code| base_char(base, code).map(String::from))
            .collect();
        let mut rename = |code: usize, name: &[u8]| {
            if let Some(text) = self.simple.get_mut(code) {
                *text = GLYPH_NAMES.text(name);
            }
        };
        for (code, name) in &own_names {
            rename(*code, name);
        }
        if let Obj::Dict(encoding) = encoding {
            let mut code = 0usize;
            for item in file.get(encoding, "Differences").array() {
                match file.resolve(item) {
                    Obj::Num(n) => code = *n as usize,
                    Obj::Name(name) => {
                        rename(code, name);
                        code = code.saturating_add(1);
                    }
                    _ => {}
                }
            }
        }
        if self.to_unicode.is_none() && self.simple.iter().all(Option::is_none) {
            return Err(NO_MAP);
        }

        let type_3 = file.get(dict, "Subtype").name() == Some(b"Type3");
        let mut unit = 0.001;
        if type_3 {
            let matrix = file.get(dict, "FontMatrix").array();
            let nth = |list: &[Obj], i: usize| list.get(i).and_then(|n| file.resolve(n).num());
            unit = nth(matrix, 0).unwrap_or(0.001);
            let bbox = file.get(dict, "FontBBox").array();
            let tall = (nth(bbox, 3).unwrap_or(0.0) - nth(bbox, 1).unwrap_or(0.0)).abs();
            let scale = nth(matrix, 3).unwrap_or(0.001).abs();
            self.height = if tall > 0.0 {
                tall * scale
            } else {
                1000.0 * scale
            };
        }
        let first = file.get(dict, "FirstChar").num().unwrap_or(0.0) as u32;
        let widths = file.get(dict, "Widths").array();
        self.default_width = file.get(descriptor, "MissingWidth").num().unwrap_or(0.0) * unit;
        for (i, width) in widths.iter().enumerate().take(256) {
            let width = file.resolve(width).num().unwrap_or(0.0);
            let code = first.saturating_add(i as u32);
            self.widths.push((code, code, width * unit));
        }
        if widths.is_empty() {
            self.default_width = if self.style.mono { 0.6 } else { 0.556 };
            if !self.style.mono {
                let known = (0x20..).zip(HELVETICA);
                self.widths = known
                    .map(|(code, w)| (code, code, f64::from(w) / 1000.0))
                    .collect();
            }
        }
        Ok(())
    }

    /// Reads the style off the font's name and flags; returns the name without
    /// its subset prefix.
    fn set_style(&mut self, file: &File, dict: &Dict) -> String {
        let name = file.get(dict, "BaseFont").name().unwrap_or_default();
        let name = String::from_utf8_lossy(name).into_owned();
        let name = match name.split_once('+') {
            Some((prefix, name)) if prefix.len() == 6 => name.to_owned(),
            _ => name,
        };
        let of_descriptor = |key| match file.get(dict, "FontDescriptor") {
            Obj::Dict(descriptor) => file.get(descriptor, key).num().unwrap_or(0.0),
            _ => 0.0,
        };
        let flags = of_descriptor("Flags") as u32;
        // Regular stems are 60 to 120 thousandths of the size wide.
        let heavy = of_descriptor("StemV") >= 140.0;
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        // CM and SF are TeX's fonts, whose names spell a style in two letters.
        const BOLD: [&str; 6] = ["Bold", "bold", "Black", "Heavy", "CMBX", "SFBX"];
        const ITALIC: [&str; 6] = ["Ital", "ital", "Oblique", "oblique", "CMTI", "SFTI"];
        const MONO: [&str; 8] = [
            "Courier",
            "Mono",
            "Consol",
            "Menlo",
            "Monaco",
            "CMTT",
            "SFTT",
            "NimbusMon",
        ];
        self.style = Style {
            bold: heavy || flags & 1 << 18 != 0 || has(&BOLD),
            italic: flags & 1 << 6 != 0 || has(&ITALIC),
            mono: flags & 1 != 0 || has(&MONO),
        };
        name
    }

    /// The first glyph of `bytes`, which is not empty, and the rest.
    pub(crate) fn glyph<'b>(&self, bytes: &'b [u8]) -> (Glyph, &'b [u8]) {
        let len = match (&self.codes, &self.to_unicode) {
            (Codes::One, _) => 1,
            (Codes::Two, _) => 2,
            (Codes::Map(map), _) | (Codes::ToUnicode, Some(map)) => map.code_len(bytes),
            (Codes::ToUnicode, None) => 1,
        };
        let (code, rest) = bytes.split_at(len.min(bytes.len()));
        let code = code.iter().fold(0, |code, &b| code << 8 | u32::from(b));
        let mapped = self.to_unicode.as_ref().and_then(|map| map.text(len, code));
        let text = mapped.or_else(|| {
            if self.utf16 {
                return char::from_u32(code).map(String::from);
            }
            self.simple.get(code as usize).cloned().flatten()
        });
        let id = match &self.codes {
            Codes::Map(map) => map.glyph(len, code).unwrap_or(0),
            _ => code,
        };
        let after = self.widths.partition_point(|&(first, ..)| first <= id);
        let width = match after.checked_sub(1).map(|i| self.widths[i]) {
            Some((_, last, width)) if id <= last => width,
            _ => self.default_width,
        };
        let glyph = Glyph {
            text: text.and_then(clean),
            width,
            is_space: len == 1 && code == 32,
        };
        (glyph, rest)
    }
}

/// Text as letters: ligature characters spelled out, line breaks and tabs as
/// spaces, no other controls. `None` for the marks of an unknown character.
fn clean(text: String) -> Option<String> {
    if text.contains(['\0', char::REPLACEMENT_CHARACTER]) {
        return None;
    }
    if text
        .chars()
        .all(|c| !c.is_control() && !('\u{FB00}'..='\u{FB06}').contains(&c))
    {
        return Some(text);
    }
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\u{FB00}'..='\u{FB06}' => {
                let ligature = ["ff", "fi", "fl", "ffi", "ffl", "st", "st"];
                out.push_str(ligature[c as usize - 0xFB00]);
            }
            '\t' | '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// The codes and glyph names an embedded Type 1 font program gives itself, in
/// lines such as `dup 65 /A put`. TeX's symbol fonts have no other encoding.
fn type_1_encoding(program: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let end = program
        .windows(5)
        .position(|w| w == b"eexec")
        .unwrap_or(program.len());
    let clear = String::from_utf8_lossy(&program[..end]).replace('/', " /");
    let words: Vec<&str> = clear.split_ascii_whitespace().collect();
    let entry = |words: &[&str]| match words {
        ["dup", code, name, "put"] => Some((
            code.parse().ok()?,
            name.strip_prefix('/')?.as_bytes().to_vec(),
        )),
        _ => None,
    };
    words.windows(4).filter_map(entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_1_program_names_its_codes() {
        let program = b"%!PS-AdobeFont-1.0: CMSY10\n/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\ndup 0 /minus put\ndup 15/bullet put\nreadonly def\ncurrentfile eexec dup 1 /x put";
        assert_eq!(
            type_1_encoding(program),
            [(0, b"minus".to_vec()), (15, b"bullet".to_vec())]
        );
    }

    #[test]
    fn cleaned_text_has_letters_only() {
        assert_eq!(clean("o\u{FB01}cina".into()).as_deref(), Some("oficina"));
        assert_eq!(clean("a\tb\u{2}".into()).as_deref(), Some("a b"));
        assert_eq!(clean("\0".into()), None);
        assert_eq!(clean("\u{FFFD}".into()), None);
    }
}
