//! The RFC 4180 record reader and the header's delimiter detection, shared by
//! the probe and the decoder.

use std::borrow::Cow;

use primateria_core::{Error, Result};

pub(crate) const UNTERMINATED: &str = "csv: unterminated quoted field";

/// The delimiter of `text` (BOM already skipped) and how often it occurs in
/// the header: the most frequent of `,` `;` `\t` outside quotes in the first
/// non-empty record. A tie goes to the earlier of `,` `;` `\t`, so any tie with
/// `,` is `,`; no delimiter at all is `(b',', 0)`, a single column.
pub(crate) fn detect(text: &str) -> (u8, usize) {
    let mut counts = [(b',', 0), (b';', 0), (b'\t', 0)];
    let mut quoted = false;
    let header = text.trim_start_matches(['\r', '\n']).bytes();
    for byte in header {
        match byte {
            b'"' => quoted = !quoted,
            b'\r' | b'\n' if !quoted => break,
            _ if !quoted => {
                for (delimiter, count) in &mut counts {
                    *count += usize::from(byte == *delimiter);
                }
            }
            _ => {}
        }
    }
    counts.into_iter().fold(
        (b',', 0),
        |best, next| if next.1 > best.1 { next } else { best },
    )
}

/// Reads records from validated UTF-8. Every byte it stops at is ASCII, so
/// each slice is on a character boundary.
pub(crate) struct Reader<'a> {
    text: &'a str,
    pos: usize,
    delimiter: u8,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(text: &'a str, delimiter: u8) -> Self {
        Reader {
            text,
            pos: 0,
            delimiter,
        }
    }

    pub(crate) fn at_end(&self) -> bool {
        self.pos == self.text.len()
    }

    /// The next record into `fields` (cleared first), skipping fully empty
    /// lines; `Ok(false)` once the input is exhausted. `count` runs before each
    /// field is kept, so a node limit stops a huge record before it is held.
    ///
    /// A record ends in CRLF, LF, CR or the end of input. Errors:
    /// `Corrupt("csv: quote inside an unquoted field")`,
    /// `Corrupt("csv: unterminated quoted field")`,
    /// `Corrupt("csv: text after a closing quote")`.
    pub(crate) fn next_record(
        &mut self,
        fields: &mut Vec<Cow<'a, str>>,
        count: &mut impl FnMut() -> Result<()>,
    ) -> Result<bool> {
        fields.clear();
        let bytes = self.text.as_bytes();
        while matches!(bytes.get(self.pos), Some(b'\r' | b'\n')) {
            self.pos += 1;
        }
        if self.at_end() {
            return Ok(false);
        }
        loop {
            let field = self.field()?;
            count()?;
            fields.push(field);
            match bytes.get(self.pos) {
                Some(&byte) if byte == self.delimiter => self.pos += 1,
                Some(b'\r') => {
                    self.pos += 1;
                    if bytes.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    return Ok(true);
                }
                Some(b'\n') => {
                    self.pos += 1;
                    return Ok(true);
                }
                None => return Ok(true),
                // An unquoted field stops only at the bytes above.
                Some(_) => return Err(Error::Corrupt("csv: text after a closing quote")),
            }
        }
    }

    /// One field from `pos`, leaving `pos` just past it.
    fn field(&mut self) -> Result<Cow<'a, str>> {
        let bytes = self.text.as_bytes();
        let start = self.pos;
        if bytes.get(start) != Some(&b'"') {
            let rest = &bytes[start..];
            let len = rest
                .iter()
                .position(|&b| b == self.delimiter || matches!(b, b'\r' | b'\n' | b'"'))
                .unwrap_or(rest.len());
            self.pos = start + len;
            if bytes.get(self.pos) == Some(&b'"') {
                return Err(Error::Corrupt("csv: quote inside an unquoted field"));
            }
            return Ok(Cow::Borrowed(&self.text[start..self.pos]));
        }
        // Only a field with `""` escapes needs a copy.
        let mut unescaped: Option<String> = None;
        let mut from = start + 1;
        loop {
            let quote = bytes[from..]
                .iter()
                .position(|&b| b == b'"')
                .map(|at| from + at)
                .ok_or(Error::Corrupt(UNTERMINATED))?;
            if bytes.get(quote + 1) == Some(&b'"') {
                unescaped
                    .get_or_insert_with(String::new)
                    .push_str(&self.text[from..=quote]);
                from = quote + 2;
                continue;
            }
            self.pos = quote + 1;
            let tail = &self.text[from..quote];
            return Ok(match unescaped {
                Some(mut text) => {
                    text.push_str(tail);
                    Cow::Owned(text)
                }
                None => Cow::Borrowed(tail),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(text: &str, delimiter: u8) -> Result<Vec<Vec<String>>> {
        let mut reader = Reader::new(text, delimiter);
        let mut fields = Vec::new();
        let mut out = Vec::new();
        while reader.next_record(&mut fields, &mut || Ok(()))? {
            out.push(fields.iter().map(|f| f.to_string()).collect());
        }
        Ok(out)
    }

    #[test]
    fn detects_the_most_frequent_delimiter_outside_quotes() {
        assert_eq!(detect("a,b,c"), (b',', 2));
        assert_eq!(detect("a;b;c,d"), (b';', 2));
        assert_eq!(detect("a\tb\tc;d"), (b'\t', 2));
        assert_eq!(detect("\"a;b;c\",d"), (b',', 1));
        assert_eq!(detect("\"a,\"\"b\"\",c\";d"), (b';', 1));
    }

    #[test]
    fn ties_go_to_comma_then_semicolon() {
        assert_eq!(detect("a,b;c"), (b',', 1));
        assert_eq!(detect("a,b;c\td"), (b',', 1));
        assert_eq!(detect("a;b\tc"), (b';', 1));
    }

    #[test]
    fn only_the_header_line_counts() {
        assert_eq!(detect("a;b\n1,2,3,4"), (b';', 1));
        assert_eq!(detect("a;b\r1,2,3,4"), (b';', 1));
        assert_eq!(detect("\n\r\na;b\n1,2,3,4"), (b';', 1));
        // A quoted line break is part of the header.
        assert_eq!(detect("\"x\ny,z\";a\n1,2,3"), (b';', 1));
    }

    #[test]
    fn no_delimiter_is_a_single_comma_column() {
        assert_eq!(detect(""), (b',', 0));
        assert_eq!(detect("name\nJoe;Ann,Bob"), (b',', 0));
    }

    #[test]
    fn reads_quoted_fields_and_every_line_ending() {
        let text = "a,\"b,\"\"c\"\"\r\nd\"\r\n1,2\r3,4\n\n\r\n5,\"\"";
        assert_eq!(
            records(text, b',').unwrap(),
            [
                vec!["a", "b,\"c\"\r\nd"],
                vec!["1", "2"],
                vec!["3", "4"],
                vec!["5", ""]
            ]
        );
    }

    #[test]
    fn malformed_quotes_are_corrupt() {
        for (text, message) in [
            ("a,b\"c", "csv: quote inside an unquoted field"),
            ("a,\"bc", UNTERMINATED),
            ("a,\"b\"\"", UNTERMINATED),
            ("a,\"b\"c", "csv: text after a closing quote"),
        ] {
            assert!(
                matches!(records(text, b','), Err(Error::Corrupt(m)) if m == message),
                "{text:?}"
            );
        }
    }
}
