//! HTML character references: `&amp;`, `&#35;`, `&#x22;`. Shared by the
//! Markdown and HTML decoders.

/// U+00A0 to U+00FF, in order.
const LATIN1: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
    "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro",
    "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute",
    "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute",
    "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute",
    "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
    "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde",
    "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc",
    "uuml", "yacute", "thorn", "yuml",
];

/// Greek letters from U+0391 (`Alpha`) to U+03C9 (`omega`); `""` is a gap.
const GREEK: [&str; 57] = [
    "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa",
    "Lambda", "Mu", "Nu", "Xi", "Omicron", "Pi", "Rho", "", "Sigma", "Tau", "Upsilon", "Phi",
    "Chi", "Psi", "Omega", "", "", "", "", "", "", "", "alpha", "beta", "gamma", "delta",
    "epsilon", "zeta", "eta", "theta", "iota", "kappa", "lambda", "mu", "nu", "xi", "omicron",
    "pi", "rho", "sigmaf", "sigma", "tau", "upsilon", "phi", "chi", "psi", "omega",
];

// shortcut: the HTML 4 set plus the few HTML 5 names the CommonMark spec
// uses, not all 2,231 HTML 5 names. An unknown name stays literal text;
// take the WHATWG entities.json table if users hit missing ones.
const OTHER: &[(&str, &str)] = &[
    ("quot", "\""),
    ("amp", "&"),
    ("apos", "'"),
    ("lt", "<"),
    ("gt", ">"),
    ("OElig", "\u{152}"),
    ("oelig", "\u{153}"),
    ("Scaron", "\u{160}"),
    ("scaron", "\u{161}"),
    ("Yuml", "\u{178}"),
    ("fnof", "\u{192}"),
    ("circ", "\u{2C6}"),
    ("tilde", "\u{2DC}"),
    ("thetasym", "\u{3D1}"),
    ("upsih", "\u{3D2}"),
    ("piv", "\u{3D6}"),
    ("ensp", "\u{2002}"),
    ("emsp", "\u{2003}"),
    ("thinsp", "\u{2009}"),
    ("zwnj", "\u{200C}"),
    ("zwj", "\u{200D}"),
    ("lrm", "\u{200E}"),
    ("rlm", "\u{200F}"),
    ("ndash", "\u{2013}"),
    ("mdash", "\u{2014}"),
    ("lsquo", "\u{2018}"),
    ("rsquo", "\u{2019}"),
    ("sbquo", "\u{201A}"),
    ("ldquo", "\u{201C}"),
    ("rdquo", "\u{201D}"),
    ("bdquo", "\u{201E}"),
    ("dagger", "\u{2020}"),
    ("Dagger", "\u{2021}"),
    ("bull", "\u{2022}"),
    ("hellip", "\u{2026}"),
    ("permil", "\u{2030}"),
    ("prime", "\u{2032}"),
    ("Prime", "\u{2033}"),
    ("lsaquo", "\u{2039}"),
    ("rsaquo", "\u{203A}"),
    ("oline", "\u{203E}"),
    ("frasl", "\u{2044}"),
    ("euro", "\u{20AC}"),
    ("image", "\u{2111}"),
    ("weierp", "\u{2118}"),
    ("real", "\u{211C}"),
    ("trade", "\u{2122}"),
    ("alefsym", "\u{2135}"),
    ("larr", "\u{2190}"),
    ("uarr", "\u{2191}"),
    ("rarr", "\u{2192}"),
    ("darr", "\u{2193}"),
    ("harr", "\u{2194}"),
    ("crarr", "\u{21B5}"),
    ("lArr", "\u{21D0}"),
    ("uArr", "\u{21D1}"),
    ("rArr", "\u{21D2}"),
    ("dArr", "\u{21D3}"),
    ("hArr", "\u{21D4}"),
    ("forall", "\u{2200}"),
    ("part", "\u{2202}"),
    ("exist", "\u{2203}"),
    ("empty", "\u{2205}"),
    ("nabla", "\u{2207}"),
    ("isin", "\u{2208}"),
    ("notin", "\u{2209}"),
    ("ni", "\u{220B}"),
    ("prod", "\u{220F}"),
    ("sum", "\u{2211}"),
    ("minus", "\u{2212}"),
    ("lowast", "\u{2217}"),
    ("radic", "\u{221A}"),
    ("prop", "\u{221D}"),
    ("infin", "\u{221E}"),
    ("ang", "\u{2220}"),
    ("and", "\u{2227}"),
    ("or", "\u{2228}"),
    ("cap", "\u{2229}"),
    ("cup", "\u{222A}"),
    ("int", "\u{222B}"),
    ("there4", "\u{2234}"),
    ("sim", "\u{223C}"),
    ("cong", "\u{2245}"),
    ("asymp", "\u{2248}"),
    ("ne", "\u{2260}"),
    ("equiv", "\u{2261}"),
    ("le", "\u{2264}"),
    ("ge", "\u{2265}"),
    ("sub", "\u{2282}"),
    ("sup", "\u{2283}"),
    ("nsub", "\u{2284}"),
    ("sube", "\u{2286}"),
    ("supe", "\u{2287}"),
    ("oplus", "\u{2295}"),
    ("otimes", "\u{2297}"),
    ("perp", "\u{22A5}"),
    ("sdot", "\u{22C5}"),
    ("lceil", "\u{2308}"),
    ("rceil", "\u{2309}"),
    ("lfloor", "\u{230A}"),
    ("rfloor", "\u{230B}"),
    ("lang", "\u{27E8}"),
    ("rang", "\u{27E9}"),
    ("loz", "\u{25CA}"),
    ("spades", "\u{2660}"),
    ("clubs", "\u{2663}"),
    ("hearts", "\u{2665}"),
    ("diams", "\u{2666}"),
    ("Dcaron", "\u{10E}"),
    ("HilbertSpace", "\u{210B}"),
    ("DifferentialD", "\u{2146}"),
    ("ClockwiseContourIntegral", "\u{2232}"),
    ("ngE", "\u{2267}\u{338}"),
];

/// The character a reference names, by name without `&` and `;`.
fn named(name: &str) -> Option<String> {
    if let Some(i) = LATIN1.iter().position(|&n| n == name) {
        return char::from_u32(0xA0 + i as u32).map(String::from);
    }
    if let Some(i) = GREEK.iter().position(|&n| !n.is_empty() && n == name) {
        return char::from_u32(0x391 + i as u32).map(String::from);
    }
    OTHER
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| text.to_string())
}

/// A reference at the start of `s`: the text it stands for and its length in
/// bytes. `None` when `s` does not start with one, or names no known entity.
/// Code points 0, past U+10FFFF and surrogates give U+FFFD.
pub fn decode(s: &str) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'&') {
        return None;
    }
    if bytes.get(1) == Some(&b'#') {
        let hex = matches!(bytes.get(2), Some(b'x' | b'X'));
        let start = if hex { 3 } else { 2 };
        let (radix, max) = if hex { (16, 6) } else { (10, 7) };
        let digits = bytes[start..]
            .iter()
            .take_while(|b| b.is_ascii_digit() || (hex && b.is_ascii_hexdigit()))
            .count();
        if digits == 0 || digits > max || bytes.get(start + digits) != Some(&b';') {
            return None;
        }
        let code = u32::from_str_radix(&s[start..start + digits], radix).ok()?;
        let ch = match code {
            0 => '\u{FFFD}',
            code => char::from_u32(code).unwrap_or('\u{FFFD}'),
        };
        return Some((ch.to_string(), start + digits + 1));
    }
    let name_len = bytes[1..]
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    if !(2..=32).contains(&name_len)
        || !bytes[1].is_ascii_alphabetic()
        || bytes.get(1 + name_len) != Some(&b';')
    {
        return None;
    }
    named(&s[1..1 + name_len]).map(|text| (text, name_len + 2))
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn decodes_named_decimal_and_hex() {
        assert_eq!(decode("&amp;x"), Some(("&".into(), 5)));
        assert_eq!(decode("&nbsp;"), Some(("\u{A0}".into(), 6)));
        assert_eq!(decode("&yuml;"), Some(("\u{FF}".into(), 6)));
        assert_eq!(decode("&Omega;"), Some(("\u{3A9}".into(), 7)));
        assert_eq!(decode("&sigmaf;"), Some(("\u{3C2}".into(), 8)));
        assert_eq!(decode("&#35;"), Some(("#".into(), 5)));
        assert_eq!(decode("&#X22;"), Some(("\"".into(), 6)));
        assert_eq!(decode("&#0;"), Some(("\u{FFFD}".into(), 4)));
        assert_eq!(decode("&#xD800;"), Some(("\u{FFFD}".into(), 8)));
    }

    #[test]
    fn rejects_non_references() {
        for s in [
            "&",
            "&;",
            "&#;",
            "&#87654321;",
            "&#xabcdef0;",
            "&x;",
            "&MadeUp;",
            "&amp",
        ] {
            assert_eq!(decode(s), None, "{s}");
        }
    }
}
