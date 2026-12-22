//! Codes and glyph names to characters, for fonts without a `ToUnicode` map.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Glyph names, as in Adobe's glyph list, and their characters in hexadecimal.
const GLYPHS: &str = include_str!("glyphs.txt");

/// A code nothing is assigned to in the tables below.
const NONE: char = '\0';

/// `StandardEncoding` from 0xA1 to 0xFF.
const STANDARD_HIGH: &str = "\
     ¡¢£⁄¥ƒ§¤'“«‹›\u{FB01}\u{FB02}\0–†‡·\0¶•‚„”»…‰\0¿\0`´ˆ˜¯˘˙¨\0˚¸\0˝˛ˇ—\0\0\0\0\0\0\0\0\
     \0\0\0\0\0\0\0\0Æ\0ª\0\0\0\0ŁØŒº\0\0\0\0\0æ\0\0\0ı\0\0łøœß\0\0\0\0";

/// `MacRomanEncoding` from 0x80 to 0xFF.
const MAC_HIGH: &str = "\
     ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{A0}ÀÃÕŒ\
     œ–—“”‘’÷◊ÿŸ⁄€‹›\u{FB01}\u{FB02}‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

/// The Symbol font from 0x20 to 0x7E and from 0xA0 to 0xFE.
const SYMBOL: &str = "\
     \u{20}!∀#∃%&∋()∗+,−./0123456789:;<=>?≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_‾αβχδεφγηιϕκλμνοπθρσ\
     τυϖωξψζ{|}∼€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…⏐⎯↵ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓◊〈®©™∑⎛⎜⎝\
     ⎡⎢⎣⎧⎨⎩⎪\0〉∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭";

/// The ZapfDingbats font from 0x20 to 0x7E and from 0xA0 to 0xFE.
const DINGBATS: &str = "\
     \u{20}✁✂✃✄☎✆✇✈✉☛☞✌✍✎✏✐✑✒✓✔✕✖✗✘✙✚✛✜✝✞✟✠✡✢✣✤✥✦✧★✩✪✫✬✭✮✯✰✱✲✳✴✵✶✷✸✹✺✻✼✽✾✿❀❁❂❃❄❅❆❇❈❉❊❋●❍■❏❐❑❒▲\
     ▼◆❖◗❘❙❚❛❜❝❞\0❡❢❣❤❥❦❧♣♦♥♠①②③④⑤⑥⑦⑧⑨⑩❶❷❸❹❺❻❼❽❾❿➀➁➂➃➄➅➆➇➈➉➊➋➌➍➎➏➐➑➒➓➔→↔↕➘➙➚➛➜➝➞➟➠➡➢➣➤➥➦➧\
     ➨➩➪➫➬➭➮➯\0➱➲➳➴➵➶➷➸➹➺➻➼➽➾";

/// What a font's codes mean before its `Differences`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Base {
    Standard,
    WinAnsi,
    MacRoman,
    Symbol,
    Dingbats,
    /// The font's own encoding, which this crate cannot read.
    Unknown,
}

/// The character `code` stands for.
pub(crate) fn base_char(base: Base, code: u8) -> Option<char> {
    let nth = |table: &str, first: u8| table.chars().nth(usize::from(code.checked_sub(first)?));
    let found = match (base, code) {
        (Base::Unknown, _) | (_, ..=0x1F | 0x7F) => None,
        (Base::Symbol | Base::Dingbats, _) => {
            let table = if base == Base::Symbol {
                SYMBOL
            } else {
                DINGBATS
            };
            // The second half of the table follows the 95 characters of the first.
            nth(table, if code >= 0xA0 { 0xA0 - 95 } else { 0x20 })
                .filter(|_| !(0x7F..0xA0).contains(&code))
        }
        (Base::Standard, b'\'') => Some('’'),
        (Base::Standard, b'`') => Some('‘'),
        (_, ..=0x7E) => Some(char::from(code)),
        (Base::Standard, _) => nth(STANDARD_HIGH, 0xA1),
        (Base::MacRoman, _) => nth(MAC_HIGH, 0x80),
        (Base::WinAnsi, _) => primateria_core::text::decode_windows_1252(&[code])
            .chars()
            .next(),
    };
    found.filter(|&c| c != NONE && !c.is_control())
}

/// The code of `c` in `WinAnsiEncoding`, which is Windows-1252.
pub(crate) fn win_ansi(c: char) -> Option<u8> {
    static MIDDLE: LazyLock<[Option<char>; 32]> =
        LazyLock::new(|| std::array::from_fn(|i| base_char(Base::WinAnsi, 0x80 + i as u8)));
    match c {
        '\u{20}'..='\u{7E}' | '\u{A0}'..='\u{FF}' => Some(c as u8),
        _ => {
            let place = MIDDLE.iter().position(|&middle| middle == Some(c))?;
            Some(0x80 + place as u8)
        }
    }
}

/// The characters glyph names stand for.
pub(crate) struct GlyphNames(HashMap<&'static str, char>);

pub(crate) static GLYPH_NAMES: LazyLock<GlyphNames> = LazyLock::new(GlyphNames::new);

impl GlyphNames {
    fn new() -> Self {
        let pairs = GLYPHS.lines().filter_map(|line| {
            let (name, code) = line.split_once(' ')?;
            Some((name, char::from_u32(u32::from_str_radix(code, 16).ok()?)?))
        });
        GlyphNames(pairs.collect())
    }

    /// As the Adobe Glyph List specification reads a name: what follows a `.`
    /// is a variant, `_` joins the parts of a ligature, and `uni0041` or
    /// `u1F600` name a character by its number.
    pub(crate) fn text(&self, name: &[u8]) -> Option<String> {
        let name = std::str::from_utf8(name).ok()?;
        let name = name.split('.').next().filter(|name| !name.is_empty())?;
        name.split('_').map(|part| self.part(part)).collect()
    }

    fn part(&self, name: &str) -> Option<String> {
        if let Some(&c) = self.0.get(name) {
            return Some(c.into());
        }
        let hex = |digits: &str| char::from_u32(u32::from_str_radix(digits, 16).ok()?);
        if let Some(digits) = name.strip_prefix("uni") {
            if digits.len() >= 4 && digits.len() % 4 == 0 && digits.is_ascii() {
                return (0..digits.len())
                    .step_by(4)
                    .map(|i| hex(&digits[i..i + 4]))
                    .collect();
            }
        }
        if let Some(digits) = name.strip_prefix('u') {
            if (4..=6).contains(&digits.len()) {
                return hex(digits).map(String::from);
            }
        }
        // TeX's larger brackets: `parenleftbig`, `bracketrightBigg`.
        let small = ["bigg", "Bigg", "big", "Big"]
            .iter()
            .find_map(|size| name.strip_suffix(size))?;
        self.0.get(small).map(|&c| c.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_line_up_with_their_codes() {
        for (base, code, want) in [
            (Base::Standard, 0xA1, Some('¡')),
            (Base::Standard, 0xAE, Some('\u{FB01}')),
            (Base::Standard, 0xB0, None),
            (Base::Standard, 0xD0, Some('—')),
            (Base::Standard, 0xE1, Some('Æ')),
            (Base::Standard, 0xFB, Some('ß')),
            (Base::Standard, 0xFF, None),
            (Base::Standard, b'\'', Some('’')),
            (Base::WinAnsi, b'\'', Some('\'')),
            (Base::WinAnsi, 0x80, Some('€')),
            (Base::WinAnsi, 0xE7, Some('ç')),
            (Base::WinAnsi, 0x81, None),
            (Base::MacRoman, 0x8D, Some('ç')),
            (Base::MacRoman, 0xFF, Some('ˇ')),
            (Base::Symbol, 0x61, Some('α')),
            (Base::Symbol, 0x80, None),
            (Base::Symbol, 0xB7, Some('•')),
            (Base::Symbol, 0xF0, None),
            (Base::Symbol, 0xFE, Some('⎭')),
            (Base::Dingbats, 0x33, Some('✓')),
            (Base::Dingbats, 0x6E, Some('■')),
            (Base::Dingbats, 0xE0, Some('➠')),
            (Base::Unknown, b'a', None),
            (Base::WinAnsi, 0x0A, None),
        ] {
            assert_eq!(base_char(base, code), want, "{base:?} {code:#x}");
        }
    }

    #[test]
    fn glyph_names_follow_the_adobe_rules() {
        let names = &GLYPH_NAMES;
        for (name, want) in [
            ("ccedilla", Some("ç")),
            ("afii10017", Some("А")),
            ("a.sc", Some("a")),
            ("f_f_i", Some("ffi")),
            ("uni00E70041", Some("çA")),
            ("u1F600", Some("😀")),
            ("parenleftBigg", Some("(")),
            ("g23", None),
            (".notdef", None),
            ("unié0", None),
        ] {
            assert_eq!(names.text(name.as_bytes()).as_deref(), want, "{name}");
        }
    }
}
