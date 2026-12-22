//! JSON5 (<https://spec.json5.org>): JSON with comments, trailing commas,
//! single quotes, names without quotes and the numbers of JavaScript.

use primateria_core::text::decode_text_head;
use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Object, Probe, Result,
};

use crate::decoder::{one_value, Parser, BAD_ESCAPE, BAD_NUMBER, END, UNEXPECTED};
use crate::encoder::{encode, Style};
use crate::JsonProbe;

type Value = primateria_core::Value<'static>;

/// Decodes one JSON5 text into `Object::Data`, with the JSON decoder's limits
/// and its errors, `Corrupt` for a name given twice among them.
///
/// An integer, decimal or hexadecimal, is `Value::Int`, and `WouldLoseData`
/// outside 64 bits; any other number is `Value::Float`, `NaN` and `Infinity`
/// too. Comments are left out.
#[derive(Debug, Default, Clone, Copy)]
pub struct Json5Decoder;

impl Decoder for Json5Decoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        one_value(input, ctx.limits(), true)
    }
}

/// Encodes as the JSON encoder does, but for `NaN`, `Infinity` and
/// `-Infinity`, which JSON5 has.
#[derive(Debug, Default, Clone, Copy)]
pub struct Json5Encoder;

impl Encoder for Json5Encoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        encode(obj, Style::Json5)
    }
}

/// `Weak` for what `JsonProbe` takes, and for text that starts with a
/// JavaScript comment before a `{` or `[`. JSON, registered first, wins
/// without a hint: name the source (`.json5`, `.jsonc`, `--from json5`).
#[derive(Debug, Default, Clone, Copy)]
pub struct Json5Probe;

impl Probe for Json5Probe {
    fn probe(&self, input: &[u8]) -> Confidence {
        if JsonProbe.probe(input) != Confidence::No {
            return Confidence::Weak;
        }
        let Some(text) = decode_text_head(input, 4096) else {
            return Confidence::No;
        };
        let start = text.trim_start();
        let commented = start.starts_with("//") || start.starts_with("/*");
        let after = &start[space(start)..];
        if commented && after.starts_with(['{', '[']) {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

/// The length of the white space and comments `text` starts with. A comment
/// that does not end is neither.
fn space(text: &str) -> usize {
    let mut rest = text;
    loop {
        // Byte order marks are white space in JavaScript.
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if let Some(comment) = rest.strip_prefix("//") {
            let end = comment.find(['\n', '\r', '\u{2028}', '\u{2029}']);
            rest = &comment[end.unwrap_or(comment.len())..];
        } else if let Some((_, after)) = rest.strip_prefix("/*").and_then(|c| c.split_once("*/")) {
            rest = after;
        } else {
            return text.len() - rest.len();
        }
    }
}

impl Parser<'_> {
    pub(crate) fn skip_json5_space(&mut self) {
        // Most values have none; `space` would look for it from the start.
        if self
            .peek()
            .is_some_and(|b| b == b'/' || !(0x21..0x80).contains(&b))
        {
            self.pos += space(&self.text[self.pos..]);
        }
    }

    fn next_char(&mut self) -> Result<char> {
        let c = self.text[self.pos..].chars().next().ok_or(END)?;
        self.pos += c.len_utf8();
        Ok(c)
    }

    /// A name without quotes: letters, digits, `$`, `_` and `\u` escapes.
    pub(crate) fn name(&mut self) -> Result<String> {
        let mut name = String::new();
        loop {
            let start = self.pos;
            let c = match self.next_char() {
                Ok('\\') if self.eat(b'u') => {
                    self.pos -= 1;
                    self.escape()?
                }
                Ok(c) => c,
                Err(_) => break,
            };
            let digit =
                !name.is_empty() && (c.is_numeric() || matches!(c, '\u{200c}' | '\u{200d}'));
            // Combining marks may follow a letter too; `is_alphanumeric` has
            // the ones that are letters.
            let mark = !name.is_empty() && !c.is_ascii() && !c.is_whitespace();
            if !(c.is_alphabetic() || matches!(c, '$' | '_') || digit || mark) {
                self.pos = start;
                break;
            }
            name.push(c);
        }
        if name.is_empty() {
            return Err(Error::Corrupt("json: expected a key"));
        }
        Ok(name)
    }

    /// A string body up to `quote`; the opening one was just read.
    pub(crate) fn string5(&mut self, quote: u8) -> Result<String> {
        let mut out = String::new();
        loop {
            let start = self.pos;
            let plain = |byte| byte != quote && !matches!(byte, b'\\' | b'\n' | b'\r');
            while self.peek().is_some_and(plain) {
                self.pos += 1;
            }
            out.push_str(self.since(start)?);
            match self.bump() {
                Some(b'\\') => {}
                Some(b'\n' | b'\r') => return Err(Error::Corrupt("json: line break in string")),
                Some(_) => return Ok(out),
                None => return Err(Error::Corrupt("json: unterminated string")),
            }
            match self.next_char()? {
                // A line break after a backslash is not part of the string.
                '\r' => {
                    self.eat(b'\n');
                }
                '\n' | '\u{2028}' | '\u{2029}' => {}
                'v' => out.push('\u{b}'),
                '0' if !self.peek().is_some_and(|b| b.is_ascii_digit()) => out.push('\0'),
                '0'..='9' => return Err(BAD_ESCAPE),
                'x' => {
                    let code = self.hex(2)?;
                    out.push(char::from_u32(code).ok_or(BAD_ESCAPE)?);
                }
                'b' | 'f' | 'n' | 'r' | 't' | 'u' => {
                    self.pos -= 1;
                    out.push(self.escape()?);
                }
                // Any other character stands for itself.
                c => out.push(c),
            }
        }
    }

    /// A number of JavaScript, or `NaN` or `Infinity`, with or without a sign.
    pub(crate) fn number5(&mut self) -> Result<Value> {
        let minus = self.eat(b'-');
        if !minus {
            self.eat(b'+');
        }
        let sign = if minus { -1.0 } else { 1.0 };
        let rest = &self.text[self.pos..];
        for (word, value) in [("NaN", f64::NAN), ("Infinity", f64::INFINITY)] {
            if rest.starts_with(word) {
                self.pos += word.len();
                return self.end_of_number(Value::Float(sign * value));
            }
        }
        let wide = Error::WouldLoseData("json: integer outside 64-bit range");
        if rest.starts_with("0x") || rest.starts_with("0X") {
            self.pos += 2;
            let start = self.pos;
            while self.peek().is_some_and(|b| b.is_ascii_hexdigit()) {
                self.pos += 1;
            }
            let digits = self.since(start)?;
            if digits.is_empty() {
                return Err(BAD_NUMBER);
            }
            // As `i128`, so that the lowest `i64` keeps its sign.
            let number = i128::from_str_radix(digits, 16).map_err(|_| wide)?;
            let number = i64::try_from(if minus { -number } else { number });
            let wide = Error::WouldLoseData("json: integer outside 64-bit range");
            return self.end_of_number(Value::Int(number.map_err(|_| wide)?));
        }
        let start = self.pos;
        let whole = self.digits();
        if whole > 1 && self.text.as_bytes()[start] == b'0' {
            return Err(BAD_NUMBER);
        }
        let mut integer = true;
        let mut fraction = 0;
        if self.eat(b'.') {
            integer = false;
            fraction = self.digits();
        }
        if whole + fraction == 0 {
            return Err(BAD_NUMBER);
        }
        if self.eat(b'e') || self.eat(b'E') {
            integer = false;
            let _ = self.eat(b'+') || self.eat(b'-');
            if self.digits() == 0 {
                return Err(BAD_NUMBER);
            }
        }
        let digits = self.since(start)?;
        let value = if integer {
            let signed = format!("{}{digits}", if minus { "-" } else { "" });
            Value::Int(signed.parse().map_err(|_| wide)?)
        } else {
            // Rust reads `.5` and `5.` as well.
            let float: f64 = digits.parse().map_err(|_| BAD_NUMBER)?;
            if !float.is_finite() {
                return Err(Error::WouldLoseData("json: number out of float range"));
            }
            Value::Float(sign * float)
        };
        self.end_of_number(value)
    }

    /// `value`, unless a letter or digit follows it.
    fn end_of_number(&self, value: Value) -> Result<Value> {
        match self.text[self.pos..].chars().next() {
            Some(c) if c.is_alphanumeric() || matches!(c, '$' | '_' | '.') => Err(UNEXPECTED),
            _ => Ok(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use primateria_core::Limits;

    use super::*;

    fn decode(text: &str) -> Result<Value> {
        let limits = Limits::default();
        let object = Json5Decoder.decode(text.as_bytes(), &DecodeContext::new(&limits))?;
        Ok(object.as_data().expect("data").clone().into_owned())
    }

    fn string(text: &str) -> Value {
        Value::String(text.to_owned().into())
    }

    #[test]
    fn the_example_of_the_specification() {
        let text = "{\n  // comments\n  unquoted: 'and you can quote me on that',\n  \
            singleQuotes: 'I can use \"double quotes\" here',\n  \
            lineBreaks: \"Look, Mom! \\\nNo \\\\n's!\",\n  hexadecimal: 0xdecaf,\n  \
            leadingDecimalPoint: .8675309, andTrailing: 8675309.,\n  positiveSign: +1,\n  \
            trailingComma: 'in objects', andIn: ['arrays',],\n  \"backwardsCompatible\": \"with JSON\",\n}\n";
        let Value::Map(entries) = decode(text).unwrap() else {
            panic!()
        };
        let values: Vec<_> = entries.into_iter().map(|(_, value)| value).collect();
        assert_eq!(
            values,
            [
                string("and you can quote me on that"),
                string("I can use \"double quotes\" here"),
                string("Look, Mom! No \\n's!"),
                Value::Int(0xdecaf),
                Value::Float(0.8675309),
                Value::Float(8675309.0),
                Value::Int(1),
                string("in objects"),
                Value::Array(vec![string("arrays")]),
                string("with JSON"),
            ]
        );
    }

    #[test]
    fn numbers() {
        for (text, value) in [
            ("-0x8000000000000000", Value::Int(i64::MIN)),
            ("9223372036854775807", Value::Int(i64::MAX)),
            ("-0", Value::Int(0)),
            ("-.5e1", Value::Float(-5.0)),
            ("5.e-1", Value::Float(0.5)),
            ("-Infinity", Value::Float(f64::NEG_INFINITY)),
            ("+Infinity", Value::Float(f64::INFINITY)),
        ] {
            assert_eq!(decode(text).unwrap(), value, "{text}");
        }
        assert!(matches!(decode("NaN"), Ok(Value::Float(nan)) if nan.is_nan()));
        for bad in [
            "01", ".", "+", "0x", "1e", "1a", "- 1", "NaNs", "0xg", "1..2", "--1", "e5",
        ] {
            assert!(matches!(decode(bad), Err(Error::Corrupt(_))), "{bad}");
        }
        for wide in ["0x8000000000000000", "9223372036854775808", "1e999"] {
            assert!(
                matches!(decode(wide), Err(Error::WouldLoseData(_))),
                "{wide}"
            );
        }
    }

    #[test]
    fn strings_and_names() {
        assert_eq!(
            decode(r"'\x41\v\0\'\q\u00e9\/'").unwrap(),
            string("A\u{b}\0'q\u{e9}/")
        );
        assert_eq!(
            decode("\"a\\\r\nb\u{2028}c\"").unwrap(),
            string("ab\u{2028}c")
        );
        let Value::Map(entries) = decode(r"{$a_1: 1, ção: 2, \u0061b: 3, 'x y': 4}").unwrap()
        else {
            panic!()
        };
        let names: Vec<_> = entries.iter().map(|(name, _)| &**name).collect();
        assert_eq!(names, ["$a_1", "ção", "ab", "x y"]);
        for bad in [
            "'a",
            "'a\nb'",
            r"'\1'",
            r"'\01'",
            r"'\xg0'",
            "{1a: 1}",
            "{a b: 1}",
            "{: 1}",
            "{a: 1, a: 2}",
        ] {
            assert!(matches!(decode(bad), Err(Error::Corrupt(_))), "{bad}");
        }
    }

    #[test]
    fn comments_and_commas() {
        let one = Value::Array(vec![Value::Int(1)]);
        for text in [
            "/* a */[1,// b\n]",
            "[1 /* , 2 */ , ]",
            "\u{feff}[\u{a0}1]\u{2029}//",
            "[1]/**/",
        ] {
            assert_eq!(decode(text).unwrap(), one, "{text}");
        }
        for bad in ["[,]", "[1,,]", "{,}", "[1] /* x", "/* x", "[1] /", ""] {
            assert!(matches!(decode(bad), Err(Error::Corrupt(_))), "{bad}");
        }
    }

    #[test]
    fn json_itself_stays_strict() {
        for text in ["[1,]", "'a'", "{a:1}", "//\n1", "+1", "NaN", ".5"] {
            let limits = Limits::default();
            let strict = crate::JsonDecoder.decode(text.as_bytes(), &DecodeContext::new(&limits));
            assert!(strict.is_err(), "{text}");
        }
    }

    #[test]
    fn writes_the_numbers_json_has_not() {
        let floats = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.5].map(Value::Float);
        let object = Object::Data(Value::Array(floats.to_vec()));
        let text = Json5Encoder
            .encode(&object, &EncodeOptions::default())
            .unwrap();
        assert_eq!(text, b"[\n  Infinity,\n  -Infinity,\n  NaN,\n  0.5\n]\n");
    }

    #[test]
    fn probe() {
        for text in ["{", "// a\n{", "/* a */ [", " // a\n // b\r\n[1]"] {
            assert_eq!(
                Json5Probe.probe(text.as_bytes()),
                Confidence::Weak,
                "{text}"
            );
        }
        for text in ["", "// a", "/usr/bin", "# a\n{", "// a\nlet x = 1"] {
            assert_eq!(Json5Probe.probe(text.as_bytes()), Confidence::No, "{text}");
        }
    }
}
