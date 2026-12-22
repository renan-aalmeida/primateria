//! JSON decoder: a strict RFC 8259 parser. Nesting lives on an explicit
//! stack, so input depth never becomes call depth.

use std::borrow::Cow;

use primateria_core::text::{decode_text, InvalidText};
use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result};

use crate::is_whitespace;

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

pub(crate) const END: Error = Error::Corrupt("json: unexpected end of input");
pub(crate) const UNEXPECTED: Error = Error::Corrupt("json: unexpected character");
pub(crate) const BAD_NUMBER: Error = Error::Corrupt("json: invalid number");
pub(crate) const BAD_ESCAPE: Error = Error::Corrupt("json: invalid escape");
const LONE_SURROGATE: Error = Error::Corrupt("json: lone surrogate");

/// Decodes one JSON text into `Object::Data`.
///
/// An integer literal (no fraction, no exponent) that fits `i64` gives
/// `Value::Int`; any other number gives `Value::Float`, parsed exactly.
/// `-0` is `Int(0)`, as in Python.
///
/// Errors: core's `check_input_len`, `check_data_depth` (each array or object
/// opened) and `check_data_nodes` (each value, before it is built) ones;
/// `UnsupportedFeature("json: UTF-16/32 input")` for UTF-16 without a BOM or
/// for UTF-32 (a NUL in the first two bytes, or a UTF-32LE BOM); UTF-16 with a
/// BOM is read;
/// `WouldLoseData("json: integer outside 64-bit range")`;
/// `WouldLoseData("json: number out of float range")` for a number that
/// overflows `f64`; `Corrupt("json: ...")` for everything malformed: invalid
/// UTF-8 or UTF-16, an unexpected character or end of input, an invalid number or
/// escape, a lone surrogate, a control character in a string, a duplicate
/// key, or trailing characters after the value.
#[derive(Debug, Default, Clone, Copy)]
pub struct JsonDecoder;

impl Decoder for JsonDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        one_value(input, ctx.limits(), false)
    }
}

/// The input's one value, by the rules of JSON or of JSON5.
pub(crate) fn one_value(input: &[u8], limits: &Limits, json5: bool) -> Result<Object<'static>> {
    let text = text(input, limits)?;
    let text = &*text;
    let mut parser = Parser {
        text,
        pos: 0,
        limits,
        nodes: 0,
        depth: 0,
        json5,
    };
    let value = parser.value()?;
    parser.skip_whitespace();
    if parser.pos < text.len() {
        return Err(Error::Corrupt("json: trailing characters"));
    }
    Ok(Object::Data(value))
}

/// The input as text, for JSON and JSON Lines: UTF-8, or UTF-16 with a BOM.
pub(crate) fn text<'a>(input: &'a [u8], limits: &Limits) -> Result<Cow<'a, str>> {
    limits.check_input_len(input.len())?;
    // JSON text starts with an ASCII character, so without a BOM a NUL in
    // either of the first two bytes is a UTF-16 or UTF-32 code unit (RFC 4627
    // section 3). `FF FE 00 00` is the UTF-32LE BOM.
    let utf16_bom = matches!(input, [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]);
    if input.starts_with(&[0xFF, 0xFE, 0, 0])
        || (!utf16_bom && matches!(input, [0, _, ..] | [_, 0, ..]))
    {
        return Err(Error::UnsupportedFeature("json: UTF-16/32 input"));
    }
    decode_text(input).map_err(|bad| {
        Error::Corrupt(match bad {
            InvalidText::Utf8 => "json: invalid UTF-8",
            InvalidText::Utf16 => "json: invalid UTF-16",
        })
    })
}

/// An array or object still open, with what it holds so far.
enum Frame {
    Array(Vec<Value>),
    /// The entries so far and the key of the value being parsed.
    Map(Vec<(Cow<'static, str>, Value)>, String),
}

pub(crate) struct Parser<'a> {
    pub(crate) text: &'a str,
    pub(crate) pos: usize,
    pub(crate) limits: &'a Limits,
    pub(crate) nodes: u64,
    /// Containers around the value being parsed: 1 for a JSON Lines line.
    pub(crate) depth: usize,
    /// Read what JSON5 adds to JSON too; the methods for it are in `json5.rs`.
    pub(crate) json5: bool,
}

impl Parser<'_> {
    pub(crate) fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    pub(crate) fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    pub(crate) fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.pos += usize::from(found);
        found
    }

    pub(crate) fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(is_whitespace) {
            self.pos += 1;
        }
        if self.json5 {
            self.skip_json5_space();
        }
    }

    /// The source text from `start` to the current position. Both ends sit
    /// next to ASCII bytes, so this is always `Some`.
    pub(crate) fn since(&self, start: usize) -> Result<&str> {
        self.text
            .get(start..self.pos)
            .ok_or(Error::Corrupt("json: invalid UTF-8"))
    }

    /// One complete value, nested ones included.
    pub(crate) fn value(&mut self) -> Result<Value> {
        let mut stack: Vec<Frame> = Vec::new();
        'value: loop {
            self.skip_whitespace();
            self.nodes += 1;
            self.limits.check_data_nodes(self.nodes)?;
            let mut value = match self.bump() {
                Some(open @ (b'[' | b'{')) => {
                    let depth = u32::try_from(self.depth + stack.len() + 1).unwrap_or(u32::MAX);
                    self.limits.check_data_depth(depth)?;
                    self.skip_whitespace();
                    if open == b'[' {
                        if self.eat(b']') {
                            Value::Array(Vec::new())
                        } else {
                            stack.push(Frame::Array(Vec::new()));
                            continue 'value;
                        }
                    } else if self.eat(b'}') {
                        Value::Map(Vec::new())
                    } else {
                        let key = self.key()?;
                        stack.push(Frame::Map(Vec::new(), key));
                        continue 'value;
                    }
                }
                Some(b'"') => Value::String(self.string()?.into()),
                Some(b't') => self.literal("rue", Value::Bool(true))?,
                Some(b'f') => self.literal("alse", Value::Bool(false))?,
                Some(b'n') => self.literal("ull", Value::Null)?,
                Some(b'\'') if self.json5 => Value::String(self.string5(b'\'')?.into()),
                Some(b'-' | b'+' | b'.' | b'0'..=b'9' | b'N' | b'I') if self.json5 => {
                    self.pos -= 1;
                    self.number5()?
                }
                Some(b'-' | b'0'..=b'9') => {
                    self.pos -= 1;
                    self.number()?
                }
                Some(_) => return Err(UNEXPECTED),
                None => return Err(END),
            };
            // Hand the value to its container, closing every one that ends here.
            loop {
                let Some(frame) = stack.pop() else {
                    return Ok(value);
                };
                self.skip_whitespace();
                let next = self.bump();
                value = match frame {
                    Frame::Array(mut items) => {
                        items.push(value);
                        match next {
                            Some(b',') if !self.closes(b']') => {
                                stack.push(Frame::Array(items));
                                continue 'value;
                            }
                            Some(b']' | b',') => Value::Array(items),
                            Some(_) => return Err(Error::Corrupt("json: expected ',' or ']'")),
                            None => return Err(END),
                        }
                    }
                    Frame::Map(mut entries, key) => {
                        entries.push((key.into(), value));
                        match next {
                            Some(b',') if !self.closes(b'}') => {
                                let key = self.key()?;
                                stack.push(Frame::Map(entries, key));
                                continue 'value;
                            }
                            Some(b'}' | b',') if has_duplicate(&entries) => {
                                return Err(Error::Corrupt("json: duplicate key"))
                            }
                            Some(b'}' | b',') => Value::Map(entries),
                            Some(_) => return Err(Error::Corrupt("json: expected ',' or '}'")),
                            None => return Err(END),
                        }
                    }
                };
            }
        }
    }

    /// `"key" :`, with the whitespace around it.
    fn key(&mut self) -> Result<String> {
        self.skip_whitespace();
        let key = match self.bump() {
            Some(b'"') => self.string()?,
            Some(b'\'') if self.json5 => self.string5(b'\'')?,
            Some(_) if self.json5 => {
                self.pos -= 1;
                self.name()?
            }
            Some(_) => return Err(Error::Corrupt("json: expected a string key")),
            None => return Err(END),
        };
        self.skip_whitespace();
        match self.bump() {
            Some(b':') => Ok(key),
            Some(_) => Err(Error::Corrupt("json: expected ':'")),
            None => Err(END),
        }
    }

    /// The rest of a literal whose first byte was just read.
    fn literal(&mut self, rest: &str, value: Value) -> Result<Value> {
        let remaining = self.text.as_bytes().get(self.pos..).unwrap_or_default();
        if !remaining.starts_with(rest.as_bytes()) {
            return Err(UNEXPECTED);
        }
        self.pos += rest.len();
        Ok(value)
    }

    /// Whether the container ends after the comma just read, as JSON5 allows;
    /// its end is read too.
    fn closes(&mut self, end: u8) -> bool {
        self.json5 && {
            self.skip_whitespace();
            self.eat(end)
        }
    }

    /// A string body; the opening quote was just read.
    fn string(&mut self) -> Result<String> {
        if self.json5 {
            return self.string5(b'"');
        }
        let mut out = String::new();
        loop {
            let start = self.pos;
            while self
                .peek()
                .is_some_and(|byte| byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.pos += 1;
            }
            out.push_str(self.since(start)?);
            match self.bump() {
                Some(b'"') => return Ok(out),
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err(Error::Corrupt("json: control character in string")),
                None => return Err(Error::Corrupt("json: unterminated string")),
            }
        }
    }

    /// The character an escape stands for; the backslash was just read. A
    /// surrogate pair is combined; a surrogate on its own is `Corrupt`.
    pub(crate) fn escape(&mut self) -> Result<char> {
        let unit = match self.bump() {
            Some(b'"') => return Ok('"'),
            Some(b'\\') => return Ok('\\'),
            Some(b'/') => return Ok('/'),
            Some(b'b') => return Ok('\u{8}'),
            Some(b'f') => return Ok('\u{c}'),
            Some(b'n') => return Ok('\n'),
            Some(b'r') => return Ok('\r'),
            Some(b't') => return Ok('\t'),
            Some(b'u') => self.hex4()?,
            Some(_) => return Err(BAD_ESCAPE),
            None => return Err(END),
        };
        let code = match unit {
            0xD800..=0xDBFF => {
                if !(self.eat(b'\\') && self.eat(b'u')) {
                    return Err(LONE_SURROGATE);
                }
                let low = self.hex4()?;
                if !(0xDC00..=0xDFFF).contains(&low) {
                    return Err(LONE_SURROGATE);
                }
                0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)
            }
            0xDC00..=0xDFFF => return Err(LONE_SURROGATE),
            _ => unit,
        };
        char::from_u32(code).ok_or(LONE_SURROGATE)
    }

    /// Four hex digits of a `\u` escape.
    fn hex4(&mut self) -> Result<u32> {
        self.hex(4)
    }

    pub(crate) fn hex(&mut self, len: usize) -> Result<u32> {
        let mut unit = 0;
        for _ in 0..len {
            let digit = self.bump().ok_or(END)?;
            unit = unit * 16 + char::from(digit).to_digit(16).ok_or(BAD_ESCAPE)?;
        }
        Ok(unit)
    }

    pub(crate) fn digits(&mut self) -> usize {
        let start = self.pos;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.pos += 1;
        }
        self.pos - start
    }

    /// `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?`
    fn number(&mut self) -> Result<Value> {
        let start = self.pos;
        self.eat(b'-');
        let int_start = self.pos;
        let int_len = self.digits();
        if int_len == 0 || (int_len > 1 && self.text.as_bytes().get(int_start) == Some(&b'0')) {
            return Err(BAD_NUMBER);
        }
        let mut integer = true;
        if self.eat(b'.') {
            integer = false;
            if self.digits() == 0 {
                return Err(BAD_NUMBER);
            }
        }
        if self.eat(b'e') || self.eat(b'E') {
            integer = false;
            let _ = self.eat(b'+') || self.eat(b'-');
            if self.digits() == 0 {
                return Err(BAD_NUMBER);
            }
        }
        let text = self.since(start)?;
        if integer {
            // The syntax is checked, so overflow is the only possible error.
            return text
                .parse()
                .map(Value::Int)
                .map_err(|_| Error::WouldLoseData("json: integer outside 64-bit range"));
        }
        match text.parse::<f64>() {
            Ok(float) if float.is_finite() => Ok(Value::Float(float)),
            Ok(_) => Err(Error::WouldLoseData("json: number out of float range")),
            Err(_) => Err(BAD_NUMBER),
        }
    }
}

/// Sorting is `O(n log n)`, where checking each new key against the earlier
/// ones would be quadratic on a hostile object with many keys.
fn has_duplicate(entries: &[(Cow<'static, str>, Value)]) -> bool {
    if entries.len() < 2 {
        return false;
    }
    let mut keys: Vec<&str> = entries.iter().map(|(key, _)| &**key).collect();
    keys.sort_unstable();
    keys.windows(2).any(|pair| pair[0] == pair[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_with(input: &[u8], limits: &Limits) -> Result<Value> {
        let object = JsonDecoder.decode(input, &DecodeContext::new(limits))?;
        Ok(object.as_data().expect("data object").clone().into_owned())
    }

    fn decode(input: &[u8]) -> Result<Value> {
        decode_with(input, &Limits::default())
    }

    /// The message of the `Corrupt` error `input` gives.
    fn corrupt(input: &[u8]) -> &'static str {
        match decode(input) {
            Err(Error::Corrupt(message)) => message,
            other => panic!("{:?}: {other:?}", input.escape_ascii()),
        }
    }

    fn nested(depth: usize) -> String {
        "[".repeat(depth) + &"]".repeat(depth)
    }

    fn string(text: &str) -> Value {
        Value::String(text.to_owned().into())
    }

    #[test]
    fn decodes_every_kind_of_value() {
        let value = decode(br#" {"a": [1, -2.5, true, false, null, "s"], "b": {}, "c": []} "#);
        assert_eq!(
            value.unwrap(),
            Value::Map(vec![
                (
                    "a".into(),
                    Value::Array(vec![
                        Value::Int(1),
                        Value::Float(-2.5),
                        Value::Bool(true),
                        Value::Bool(false),
                        Value::Null,
                        string("s"),
                    ])
                ),
                ("b".into(), Value::Map(vec![])),
                ("c".into(), Value::Array(vec![])),
            ])
        );
    }

    #[test]
    fn any_value_may_be_the_top_level_one() {
        assert_eq!(decode(b"1").unwrap(), Value::Int(1));
        assert_eq!(decode(b" \"x\"\n").unwrap(), string("x"));
        assert_eq!(decode(b"null").unwrap(), Value::Null);
        assert_eq!(decode(b"\t[]\r\n").unwrap(), Value::Array(vec![]));
    }

    #[test]
    fn numbers_split_into_int_and_float() {
        let cases: [(&str, Value); 12] = [
            ("0", Value::Int(0)),
            ("-0", Value::Int(0)),
            ("9223372036854775807", Value::Int(i64::MAX)),
            ("-9223372036854775808", Value::Int(i64::MIN)),
            ("1.0", Value::Float(1.0)),
            ("1e2", Value::Float(100.0)),
            ("1E+2", Value::Float(100.0)),
            ("25e-1", Value::Float(2.5)),
            ("-0.0", Value::Float(-0.0)),
            ("5e-324", Value::Float(5e-324)),
            ("1e-400", Value::Float(0.0)),
            ("0.1000000000000000055511151231257827", Value::Float(0.1)),
        ];
        for (text, expected) in cases {
            assert_eq!(decode(text.as_bytes()).unwrap(), expected, "{text}");
        }
        let Value::Float(negative_zero) = decode(b"-0.0").unwrap() else {
            panic!("float");
        };
        assert!(negative_zero.is_sign_negative());
    }

    #[test]
    fn escapes_and_surrogate_pairs() {
        assert_eq!(
            decode(br#""\" \\ \/ \b \f \n \r \t \u00e9 \u4E2D \ud83d\ude00 \uD800\uDC00 \uDBFF\uDFFF""#)
                .unwrap(),
            string("\" \\ / \u{8} \u{c} \n \r \t é 中 😀 \u{10000} \u{10FFFF}")
        );
        assert_eq!(
            decode("\"raw ação \u{7f}\"".as_bytes()).unwrap(),
            string("raw ação \u{7f}")
        );
    }

    #[test]
    fn a_bom_is_skipped() {
        assert_eq!(
            decode(b"\xEF\xBB\xBF[1]").unwrap(),
            Value::Array(vec![Value::Int(1)])
        );
        assert_eq!(corrupt(b"\xEF\xBB\xBF"), "json: unexpected end of input");
        assert_eq!(
            corrupt(b"\xEF\xBB\xBF\xEF\xBB\xBF1"),
            "json: unexpected character"
        );
    }

    #[test]
    fn malformed_input_is_corrupt() {
        let cases: [(&[u8], &str); 34] = [
            (b"", "json: unexpected end of input"),
            (b"  ", "json: unexpected end of input"),
            (b"[1,]", "json: unexpected character"),
            (b"{\"a\":1,}", "json: expected a string key"),
            (b"[1 2]", "json: expected ',' or ']'"),
            (b"{\"a\":1 \"b\":2}", "json: expected ',' or '}'"),
            (b"{\"a\" 1}", "json: expected ':'"),
            (b"{a:1}", "json: expected a string key"),
            (b"{'a':1}", "json: expected a string key"),
            (b"['a']", "json: unexpected character"),
            (b"// c\n1", "json: unexpected character"),
            (b"[1] /* c */", "json: trailing characters"),
            (b"[1, // c\n2]", "json: unexpected character"),
            (b"NaN", "json: unexpected character"),
            (b"[Infinity]", "json: unexpected character"),
            (b"-Infinity", "json: invalid number"),
            (b"nul", "json: unexpected character"),
            (b"True", "json: unexpected character"),
            (b"01", "json: invalid number"),
            (b"-01", "json: invalid number"),
            (b"00", "json: invalid number"),
            (b"+1", "json: unexpected character"),
            (b".5", "json: unexpected character"),
            (b"1.", "json: invalid number"),
            (b"1.e5", "json: invalid number"),
            (b"1e", "json: invalid number"),
            (b"1e+", "json: invalid number"),
            (b"-", "json: invalid number"),
            (b"0x10", "json: trailing characters"),
            (b"\"abc", "json: unterminated string"),
            (b"\"a\tb\"", "json: control character in string"),
            (b"\"a\nb\"", "json: control character in string"),
            (b"[1] [2]", "json: trailing characters"),
            (b"1 2", "json: trailing characters"),
        ];
        for (input, message) in cases {
            assert_eq!(corrupt(input), message, "{:?}", input.escape_ascii());
        }
    }

    #[test]
    fn bad_escapes_and_lone_surrogates_are_corrupt() {
        for input in [
            &br#""\x""#[..],
            br#""\u12""#,
            br#""\u12G4""#,
            br#""\u+123""#,
            br#""\'""#,
        ] {
            assert_eq!(corrupt(input), "json: invalid escape");
        }
        for input in [
            &br#""\ud83d""#[..],
            br#""\ud83d x""#,
            br#""\ud83d\n""#,
            br#""\ud83dA""#,
            br#""\ud83d\ud83d""#,
            br#""\ude00""#,
            br#""\ude00\ud83d""#,
        ] {
            assert_eq!(corrupt(input), "json: lone surrogate");
        }
    }

    #[test]
    fn duplicate_keys_are_corrupt() {
        for input in [
            &br#"{"a":1,"a":2}"#[..],
            br#"{"a":1,"b":2,"a":3}"#,
            br#"{"a":1,"a":2}"#,
            br#"[{"x":{"k":1,"k":1}}]"#,
        ] {
            assert!(
                matches!(decode(input), Err(Error::Corrupt("json: duplicate key"))),
                "{:?}",
                input.escape_ascii()
            );
        }
        // The same key in different objects is fine.
        assert!(decode(br#"{"a":{"a":1},"b":[{"a":2},{"a":3}]}"#).is_ok());
    }

    #[test]
    fn encodings_other_than_utf8() {
        for input in [
            &b"{\0}\0"[..],         // UTF-16LE
            b"\0{\0}",              // UTF-16BE
            b"1\0",                 // UTF-16LE, one character
            b"{\0\0\0}\0\0\0",      // UTF-32LE
            b"\0\0\0{\0\0\0}",      // UTF-32BE
            b"\xFF\xFE\0\0{\0\0\0", // UTF-32LE with BOM
            b"\0\0\xFE\xFF\0\0\0{", // UTF-32BE with BOM
        ] {
            assert!(
                matches!(
                    decode(input),
                    Err(Error::UnsupportedFeature("json: UTF-16/32 input"))
                ),
                "{:?}",
                input.escape_ascii()
            );
        }
        for input in [
            &b"\"\xFF\""[..],
            b"\"\xC3\"",
            b"\"\xED\xA0\x80\"",
            b"[\xC0\x80]",
        ] {
            assert_eq!(corrupt(input), "json: invalid UTF-8");
        }
        assert_eq!(corrupt(b"\0"), "json: unexpected character");
        assert_eq!(corrupt(b"\xFF\xFE{\0}"), "json: invalid UTF-16");
    }

    #[test]
    fn utf16_with_a_bom_reads_like_utf8() {
        let json = r#"{"nome": "João", "itens": ["😀", 1.5]}"#;
        let expected = decode(json.as_bytes()).unwrap();
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(json.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain(json.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(decode(&le).unwrap(), expected);
        assert_eq!(decode(&be).unwrap(), expected);
    }

    #[test]
    fn numbers_outside_the_value_ranges_would_lose_data() {
        for input in [
            &b"9223372036854775808"[..],
            b"-9223372036854775809",
            b"123456789012345678901234567890",
            b"[1, 99999999999999999999]",
        ] {
            assert!(matches!(
                decode(input),
                Err(Error::WouldLoseData("json: integer outside 64-bit range"))
            ));
        }
        for input in [&b"1e309"[..], b"-1e309", b"1.8e308", b"{\"x\": 1e99999}"] {
            assert!(matches!(
                decode(input),
                Err(Error::WouldLoseData("json: number out of float range"))
            ));
        }
    }

    #[test]
    fn depth_limit_is_checked_on_each_nesting_step() {
        assert!(decode(nested(128).as_bytes()).is_ok());
        assert!(matches!(
            decode(nested(129).as_bytes()),
            Err(Error::LimitExceeded("data depth"))
        ));
        let objects = "{\"a\":".repeat(129) + "1" + &"}".repeat(129);
        assert!(matches!(
            decode(objects.as_bytes()),
            Err(Error::LimitExceeded("data depth"))
        ));
        // Depth counts open containers, not values seen.
        let wide = format!("[{}]", vec![nested(127); 50].join(","));
        assert!(decode(wide.as_bytes()).is_ok());
        let limits = Limits {
            max_data_depth: 3,
            ..Limits::default()
        };
        assert!(decode_with(b"[{\"a\":[1]}]", &limits).is_ok());
        assert!(matches!(
            decode_with(b"[{\"a\":[[]]}]", &limits),
            Err(Error::LimitExceeded("data depth"))
        ));
    }

    #[test]
    fn deep_input_never_recurses() {
        // Without a depth limit, 200 000 open brackets still end in an error,
        // not a stack overflow.
        let limits = Limits {
            max_data_depth: u32::MAX,
            ..Limits::default()
        };
        for open in ["[".repeat(200_000), "{\"k\":".repeat(100_000)] {
            assert!(matches!(
                decode_with(open.as_bytes(), &limits),
                Err(Error::Corrupt("json: unexpected end of input"))
            ));
        }
    }

    #[test]
    fn node_limit_counts_every_value_before_building_it() {
        // An array of three is four values.
        let limits = |max_data_nodes| Limits {
            max_data_nodes,
            ..Limits::default()
        };
        assert!(decode_with(b"[1,2,3]", &limits(4)).is_ok());
        assert!(matches!(
            decode_with(b"[1,2,3]", &limits(3)),
            Err(Error::LimitExceeded("data nodes"))
        ));
        assert!(decode_with(br#"{"a":{"b":null}}"#, &limits(3)).is_ok());
        assert!(matches!(
            decode_with(br#"{"a":{"b":null}}"#, &limits(2)),
            Err(Error::LimitExceeded("data nodes"))
        ));
        assert!(matches!(
            decode_with(b"\"x\"", &limits(0)),
            Err(Error::LimitExceeded("data nodes"))
        ));
    }

    #[test]
    fn oversized_input_is_rejected() {
        let limits = Limits {
            max_input_bytes: 2,
            ..Limits::default()
        };
        assert!(decode_with(b"[]", &limits).is_ok());
        assert!(matches!(
            decode_with(b"[1]", &limits),
            Err(Error::LimitExceeded("input bytes"))
        ));
    }
}
