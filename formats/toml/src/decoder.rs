//! TOML 1.0 decoder: the document, its keys, headers and values.

use std::borrow::Cow;

use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result};

use crate::strings::{self, is_control};
use crate::table::{Tree, ROOT};
use crate::{datetime, numbers};

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

/// Decodes TOML 1.0 into `Value::Map`, keys in source order: a table first
/// named by a later header, such as `a` in `[a.b]`, takes its place when
/// first named.
///
/// The input is UTF-8; a BOM is skipped and CRLF is read as LF, also inside
/// multi-line strings. Datetimes become `Value::DateTime`: the date-time
/// separator becomes `T`, `z` becomes `Z`, and the rest, fractional seconds
/// included, is kept as written. Ranges are checked (leap years included;
/// seconds 00–59, as Python's `tomllib`). Every `nan` is the same quiet NaN.
///
/// Depth counts nested arrays and tables, the root table being 1; nodes count
/// every value, tables included. Both are checked as the tree grows, so
/// recursion never goes deeper than `max_data_depth`.
///
/// Errors: core's `check_input_len`, `check_data_depth` and
/// `check_data_nodes` ones; `UnsupportedFeature("toml: UTF-16")` on a UTF-16
/// BOM; `Corrupt("toml: ...")` for anything TOML 1.0 rejects, such as
/// invalid UTF-8, a duplicate key, a table defined twice, an extended inline
/// table, a bad escape, an integer outside i64 or an invalid date.
#[derive(Debug, Default, Clone, Copy)]
pub struct TomlDecoder;

impl Decoder for TomlDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if input.starts_with(&[0xFF, 0xFE]) || input.starts_with(&[0xFE, 0xFF]) {
            return Err(Error::UnsupportedFeature("toml: UTF-16"));
        }
        let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        let text = std::str::from_utf8(input).map_err(|_| Error::Corrupt("toml: invalid UTF-8"))?;
        let text = if text.contains('\r') {
            Cow::Owned(text.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(text)
        };
        Parser::new(&text, limits)?.document().map(Object::Data)
    }
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    at: usize,
    tree: Tree<'a>,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, limits: &'a Limits) -> Result<Self> {
        Ok(Parser {
            src,
            bytes: src.as_bytes(),
            at: 0,
            tree: Tree::new(limits)?,
        })
    }

    fn document(mut self) -> Result<Value> {
        let mut table = ROOT;
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some(b'\n') => self.at += 1,
                Some(b'#') => self.comment()?,
                Some(b'[') => {
                    table = self.header()?;
                    self.end_of_line()?;
                }
                Some(_) => {
                    self.key_value(table)?;
                    self.end_of_line()?;
                }
            }
        }
        Ok(self.tree.into_value())
    }

    /// `[key]` or `[[key]]`; returns the table the next keys go in.
    fn header(&mut self) -> Result<usize> {
        let array = self.rest().starts_with(b"[[");
        self.at += if array { 2 } else { 1 };
        self.skip_ws();
        let keys = self.key()?;
        let close: &[u8] = if array { b"]]" } else { b"]" };
        if !self.rest().starts_with(close) {
            return Err(Error::Corrupt(if array {
                "toml: expected ']]'"
            } else {
                "toml: expected ']'"
            }));
        }
        self.at += close.len();
        if array {
            self.tree.open_array(&keys)
        } else {
            self.tree.open_table(&keys)
        }
    }

    /// `key = value` into `table`, in a section or an inline table.
    fn key_value(&mut self, table: usize) -> Result<()> {
        let keys = self.key()?;
        if self.peek() != Some(b'=') {
            return Err(Error::Corrupt("toml: expected '=' after a key"));
        }
        self.at += 1;
        self.skip_ws();
        let Some((last, parents)) = keys.split_last() else {
            return Err(Error::Corrupt("toml: expected a key"));
        };
        let parent = self.tree.dotted_parent(table, parents)?;
        let value = self.value(self.tree.depth(parent).saturating_add(1))?;
        self.tree.insert(parent, last, value)
    }

    /// A bare, quoted or dotted key, and the whitespace after it.
    fn key(&mut self) -> Result<Vec<String>> {
        let mut keys = Vec::new();
        loop {
            let start = self.at;
            let (key, end) = match self.peek() {
                Some(b'"') => strings::basic(self.src, start + 1)?,
                Some(b'\'') => strings::literal(self.src, start + 1)?,
                Some(b) if is_bare(b) => {
                    let end = start + self.rest().iter().take_while(|&&b| is_bare(b)).count();
                    (self.src[start..end].to_owned(), end)
                }
                _ => return Err(Error::Corrupt("toml: expected a key")),
            };
            self.at = end;
            keys.push(key);
            // Each part is a table deeper; stop before a huge key is collected.
            self.tree
                .check_depth(u32::try_from(keys.len()).unwrap_or(u32::MAX))?;
            self.skip_ws();
            if self.peek() != Some(b'.') {
                return Ok(keys);
            }
            self.at += 1;
            self.skip_ws();
        }
    }

    /// The value at the cursor, `depth` deep.
    fn value(&mut self, depth: u32) -> Result<Value> {
        let rest = &self.bytes[self.at..];
        match rest.first() {
            Some(b'[') => return self.array(depth),
            Some(b'{') => return self.inline_table(depth),
            _ => {}
        }
        self.tree.count()?;
        match rest.first() {
            Some(b'"' | b'\'') => {
                let (text, end) = strings::string(self.src, self.at)?;
                self.at = end;
                Ok(Value::String(text.into()))
            }
            Some(b't') if rest.starts_with(b"true") => {
                self.at += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if rest.starts_with(b"false") => {
                self.at += 5;
                Ok(Value::Bool(false))
            }
            Some(_) if looks_like_datetime(rest) => {
                let (text, len) =
                    datetime::parse(rest).ok_or(Error::Corrupt("toml: invalid datetime"))?;
                self.at += len;
                Ok(Value::DateTime(text.into()))
            }
            Some(b) if b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'i' | b'n') => {
                let len = rest
                    .iter()
                    .take_while(|&&b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-')
                    })
                    .count();
                self.at += len;
                numbers::number(&rest[..len])
            }
            _ => Err(Error::Corrupt("toml: expected a value")),
        }
    }

    /// `[v, v, ...]`: newlines and comments may sit between the values, and a
    /// trailing comma is allowed.
    fn array(&mut self, depth: u32) -> Result<Value> {
        self.tree.check_depth(depth)?;
        self.tree.count()?;
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.skip_blank()?;
            if self.peek() == Some(b']') {
                self.at += 1;
                return Ok(Value::Array(items));
            }
            items.push(self.value(depth.saturating_add(1))?);
            self.skip_blank()?;
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(Error::Corrupt("toml: expected ',' or ']' in an array")),
            }
        }
    }

    /// `{ k = v, ... }` on one line, without a trailing comma.
    fn inline_table(&mut self, depth: u32) -> Result<Value> {
        let table = self.tree.new_inline(depth)?;
        self.at += 1;
        self.skip_ws();
        if self.peek() != Some(b'}') {
            loop {
                self.key_value(table)?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.at += 1;
                        self.skip_ws();
                    }
                    Some(b'}') => break,
                    _ => {
                        return Err(Error::Corrupt(
                            "toml: expected ',' or '}' in an inline table",
                        ))
                    }
                }
            }
        }
        self.at += 1;
        Ok(self.tree.finish_inline(table))
    }

    /// After a key/value or a header: whitespace, a comment, then a newline
    /// or the end.
    fn end_of_line(&mut self) -> Result<()> {
        self.skip_ws();
        if self.peek() == Some(b'#') {
            self.comment()?;
        }
        match self.peek() {
            None => Ok(()),
            Some(b'\n') => {
                self.at += 1;
                Ok(())
            }
            Some(_) => Err(Error::Corrupt("toml: expected a newline")),
        }
    }

    /// Skips a comment up to, not including, its newline.
    fn comment(&mut self) -> Result<()> {
        self.at += 1;
        while let Some(b) = self.peek() {
            if b == b'\n' {
                break;
            }
            if is_control(b) {
                return Err(Error::Corrupt("toml: control character in a comment"));
            }
            self.at += 1;
        }
        Ok(())
    }

    /// Whitespace, newlines and comments, as allowed inside arrays.
    fn skip_blank(&mut self) -> Result<()> {
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'\n') => self.at += 1,
                Some(b'#') => self.comment()?,
                _ => return Ok(()),
            }
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }
}

fn is_bare(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// `YYYY-` starts a date and `HH:` a time; numbers never look like either.
fn looks_like_datetime(s: &[u8]) -> bool {
    let digits = |n: usize| s.len() > n && s[..n].iter().all(u8::is_ascii_digit);
    (digits(4) && s[4] == b'-') || (digits(2) && s[2] == b':')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_with(src: &str, limits: &Limits) -> Result<Value> {
        let object = TomlDecoder.decode(src.as_bytes(), &DecodeContext::new(limits))?;
        Ok(object.as_data().expect("data object").clone().into_owned())
    }

    fn decode(src: &str) -> Result<Value> {
        decode_with(src, &Limits::default())
    }

    fn map(entries: Vec<(&str, Value)>) -> Value {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned().into(), v))
                .collect(),
        )
    }

    fn string(s: &str) -> Value {
        Value::String(s.to_owned().into())
    }

    fn corrupt(src: &str) -> &'static str {
        match decode(src) {
            Err(Error::Corrupt(message)) => message,
            other => panic!("{src:?}: expected Corrupt, got {other:?}"),
        }
    }

    #[test]
    fn invalid_documents_are_corrupt() {
        for (src, message) in [
            // duplicate keys
            ("a = 1\na = 2", "toml: duplicate key"),
            ("a.b = 1\na.b = 2", "toml: duplicate key"),
            ("a = 1\n\"a\" = 2", "toml: duplicate key"),
            ("x = { a = 1, a = 2 }", "toml: duplicate key"),
            ("[a.b.c]\n[a]\nb = 1", "toml: duplicate key"),
            // redefined tables
            ("[a]\n[a]", "toml: table defined twice"),
            ("[a]\nb = 1\n[a]\nc = 2", "toml: table defined twice"),
            ("a.b = 1\n[a]", "toml: table defined twice"),
            ("[x]\na.b = 1\n[x.a]", "toml: table defined twice"),
            ("[[a]]\n[a]", "toml: table defined twice"),
            ("[a]\n[[a]]", "toml: table defined twice"),
            ("[a.b]\n[[a]]", "toml: table defined twice"),
            ("[a.b.c]\n[a]\nb.d = 1\n[a.b]", "toml: table defined twice"),
            (
                "[a.b]\nc = 1\n[a]\nb.d = 2",
                "toml: dotted key redefines a table",
            ),
            (
                "[[a.b]]\n[a]\nb.c = 1",
                "toml: dotted key redefines a table",
            ),
            ("a = 1\n[a]", "toml: key already holds a value"),
            ("a = 1\n[a.b]", "toml: key already holds a value"),
            ("a = 1\na.b = 2", "toml: key already holds a value"),
            ("a = [1]\n[[a]]", "toml: static arrays are immutable"),
            (
                "a = [{ b = 1 }]\n[[a]]",
                "toml: static arrays are immutable",
            ),
            (
                "a = [{ b = 1 }]\n[a.c]",
                "toml: static arrays are immutable",
            ),
            // extended inline tables
            ("a = { b = 1 }\n[a]", "toml: inline tables are immutable"),
            ("a = { b = 1 }\n[a.c]", "toml: inline tables are immutable"),
            (
                "a = { b = 1 }\na.c = 2",
                "toml: inline tables are immutable",
            ),
            (
                "x = { a = { b = 1 }, a.c = 2 }",
                "toml: inline tables are immutable",
            ),
            ("[t]\na = {}\n[t.a.b]", "toml: inline tables are immutable"),
            // escapes and strings
            (r#"a = "\q""#, "toml: invalid escape"),
            (r#"a = "\x41""#, "toml: invalid escape"),
            (r#"a = "\e""#, "toml: invalid escape"),
            ("a = \"\"\"x \\  y\"\"\"", "toml: invalid escape"),
            (r#"a = "\uD800""#, "toml: invalid unicode escape"),
            (r#"a = "\U00110000""#, "toml: invalid unicode escape"),
            (r#"a = "\u12""#, "toml: invalid unicode escape"),
            (r#"a = "\u+123""#, "toml: invalid unicode escape"),
            ("a = \"open", "toml: unterminated string"),
            ("a = \"line\nbreak\"", "toml: unterminated string"),
            ("a = 'open", "toml: unterminated string"),
            ("a = \"\"\"open", "toml: unterminated string"),
            ("a = '''open", "toml: unterminated string"),
            ("a = \"bell\u{7}\"", "toml: control character in a string"),
            ("a = 'del\u{7f}'", "toml: control character in a string"),
            (
                "a = \"\"\"cr\ralone\"\"\"",
                "toml: control character in a string",
            ),
            // integers and floats
            ("a = 9223372036854775808", "toml: integer out of range"),
            ("a = -9223372036854775809", "toml: integer out of range"),
            ("a = 0x8000000000000000", "toml: integer out of range"),
            ("a = 01", "toml: leading zero"),
            ("a = -01.5", "toml: leading zero"),
            ("a = 1__0", "toml: invalid number"),
            ("a = +0x10", "toml: invalid number"),
            ("a = .5", "toml: expected a value"),
            // the bare `nan`/`inf` confusion: only the exact words are floats
            ("a = nan_", "toml: invalid number"),
            ("a = nanx", "toml: invalid number"),
            ("a = NaN", "toml: expected a value"),
            ("a = infinity", "toml: invalid number"),
            ("a = -nan.b", "toml: invalid number"),
            ("a = [nan, nanx]", "toml: invalid number"),
            // datetimes
            ("a = 2021-02-30", "toml: invalid datetime"),
            ("a = 2023-02-29", "toml: invalid datetime"),
            ("a = 2021-13-01", "toml: invalid datetime"),
            ("a = 2021-01-01T24:00:00", "toml: invalid datetime"),
            ("a = 1979-05-27T07:32:60Z", "toml: invalid datetime"),
            ("a = 1979-05-27T07:32", "toml: invalid datetime"),
            ("a = 1979-05-27 07:32", "toml: invalid datetime"),
            ("a = 07:32:00Z", "toml: expected a newline"),
            ("a = 1979-05-27T07:32:00Zx", "toml: expected a newline"),
            // missing values, keys and delimiters
            ("a =", "toml: expected a value"),
            ("a = \nb = 1", "toml: expected a value"),
            ("a = # comment", "toml: expected a value"),
            ("= 1", "toml: expected a key"),
            ("a", "toml: expected '=' after a key"),
            ("a b = 1", "toml: expected '=' after a key"),
            ("a. = 1", "toml: expected a key"),
            ("\"\"\"a\"\"\" = 1", "toml: expected '=' after a key"),
            ("a = 1 b = 2", "toml: expected a newline"),
            ("a = truex", "toml: expected a newline"),
            ("a = tru", "toml: expected a value"),
            ("a = [1 2]", "toml: expected ',' or ']' in an array"),
            ("a = [1,,2]", "toml: expected a value"),
            ("a = [1", "toml: expected ',' or ']' in an array"),
            ("a = { b = 1, }", "toml: expected a key"),
            (
                "a = { b = 1\n}",
                "toml: expected ',' or '}' in an inline table",
            ),
            ("a = {\nb = 1 }", "toml: expected a key"),
            ("[a", "toml: expected ']'"),
            ("[[a]", "toml: expected ']]'"),
            ("[ [a] ]", "toml: expected a key"),
            ("[]", "toml: expected a key"),
            ("[a] b = 1", "toml: expected a newline"),
            ("a = 1\r\nb = 2\r", "toml: expected a newline"),
            ("# bell \u{7}", "toml: control character in a comment"),
        ] {
            assert_eq!(corrupt(src), message, "{src:?}");
        }
    }

    #[test]
    fn invalid_utf8_is_corrupt_and_utf16_unsupported() {
        let ctx = DecodeContext::new(&Limits::default());
        assert!(matches!(
            TomlDecoder.decode(b"a = \"\xFF\"", &ctx),
            Err(Error::Corrupt("toml: invalid UTF-8"))
        ));
        assert!(matches!(
            TomlDecoder.decode(b"\xFF\xFEa\0", &ctx),
            Err(Error::UnsupportedFeature("toml: UTF-16"))
        ));
    }

    #[test]
    fn valid_edge_cases() {
        for (src, expected) in [
            ("", map(vec![])),
            ("\u{feff}a = 1", map(vec![("a", Value::Int(1))])),
            (
                "a = 1\r\nb = 2\r\n",
                map(vec![("a", Value::Int(1)), ("b", Value::Int(2))]),
            ),
            ("a = \"\"\"x\r\ny\"\"\"", map(vec![("a", string("x\ny"))])),
            (
                "nan = nan\ninf = -inf\ntrue = false",
                map(vec![
                    ("nan", Value::Float(f64::NAN)),
                    ("inf", Value::Float(f64::NEG_INFINITY)),
                    ("true", Value::Bool(false)),
                ]),
            ),
            (
                "[a.b]\n[a]\nc = 1",
                map(vec![(
                    "a",
                    map(vec![("b", map(vec![])), ("c", Value::Int(1))]),
                )]),
            ),
            (
                "[a]\nb.c = 1\n[a.b.d]",
                map(vec![(
                    "a",
                    map(vec![(
                        "b",
                        map(vec![("c", Value::Int(1)), ("d", map(vec![]))]),
                    )]),
                )]),
            ),
            (
                "[a.b.c]\n[a]\nb.d = 1",
                map(vec![(
                    "a",
                    map(vec![(
                        "b",
                        map(vec![("c", map(vec![])), ("d", Value::Int(1))]),
                    )]),
                )]),
            ),
            (
                "a = [\n  1, # one\n  2,\n]",
                map(vec![(
                    "a",
                    Value::Array(vec![Value::Int(1), Value::Int(2)]),
                )]),
            ),
            (
                "a = 1979-05-27 07:32:00.500z # c",
                map(vec![(
                    "a",
                    Value::DateTime("1979-05-27T07:32:00.500Z".into()),
                )]),
            ),
            (
                "a = [1979-05-27 ,07:32:00]",
                map(vec![(
                    "a",
                    Value::Array(vec![
                        Value::DateTime("1979-05-27".into()),
                        Value::DateTime("07:32:00".into()),
                    ]),
                )]),
            ),
            ("a = \"\"\"\"\"\"\"", map(vec![("a", string("\""))])),
            ("a = ''''''''", map(vec![("a", string("''"))])),
            (
                "a = \"\"\"x\\\n\n   \\\n y\"\"\"",
                map(vec![("a", string("xy"))]),
            ),
            (
                "a = \"\\u00e9\\U0001F980\"",
                map(vec![("a", string("é🦀"))]),
            ),
            (
                "a = \"\u{80}\u{9f}\"",
                map(vec![("a", string("\u{80}\u{9f}"))]),
            ),
            (
                "\"\" = 1\n'a' . \"\" = 2",
                map(vec![
                    ("", Value::Int(1)),
                    ("a", map(vec![("", Value::Int(2))])),
                ]),
            ),
        ] {
            let got = decode(src).unwrap_or_else(|err| panic!("{src:?}: {err}"));
            assert!(same(&got, &expected), "{src:?}: {got:?}");
        }
    }

    /// `==` with NaN equal to NaN.
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
            }
            (Value::Map(x), Value::Map(y)) => {
                x.len() == y.len()
                    && x.iter()
                        .zip(y)
                        .all(|((kx, x), (ky, y))| kx == ky && same(x, y))
            }
            _ => a == b,
        }
    }

    #[test]
    fn depth_counts_every_kind_of_nesting() {
        let limits = Limits {
            max_data_depth: 4,
            ..Limits::default()
        };
        // Root 1, then one level per array, table or array-of-tables element.
        for ok in [
            "a = [[[1]]]",
            "a = {b = {c = [1]}}",
            "[a.b.c]",
            "a.b.c = [1]",
            "[[a]]\nb = [1]",
            "[x]\na.b = 1",
        ] {
            assert!(decode_with(ok, &limits).is_ok(), "{ok}");
        }
        for deep in [
            "a = [[[[1]]]]",
            "a = {b = {c = {d = {}}}}",
            "[a.b.c.d]",
            "a.b.c.d.e = 1",
            "[[a]]\nb = [[1]]",
            "[[a.b.c]]",
            "[x.y]\na.b.c = 1",
        ] {
            assert!(
                matches!(
                    decode_with(deep, &limits),
                    Err(Error::LimitExceeded("data depth"))
                ),
                "{deep}"
            );
        }
    }

    #[test]
    fn nodes_count_every_value_and_table() {
        let limits = Limits {
            max_data_nodes: 5,
            ..Limits::default()
        };
        // root, a, the array, 1, 2, 3
        assert!(decode_with("[a]\nb = [1, 2, 3]", &limits).is_err());
        assert!(decode_with("[a]\nb = [1]", &limits).is_ok());
        assert!(decode_with("a = [1, 2, 3]", &limits).is_ok());
        assert!(matches!(
            decode_with("a = [1, 2, 3, 4]", &limits),
            Err(Error::LimitExceeded("data nodes"))
        ));
        assert!(matches!(
            decode_with("[[a]]\n[[a]]\n[[a]]\n[[a]]", &limits),
            Err(Error::LimitExceeded("data nodes"))
        ));
    }

    #[test]
    fn input_length_is_checked() {
        let limits = Limits {
            max_input_bytes: 4,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with("a = 1", &limits),
            Err(Error::LimitExceeded("input bytes"))
        ));
    }
}
