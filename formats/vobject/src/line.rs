//! Content lines, which both formats are made of, and the table they become.

use std::borrow::Cow;
use std::collections::HashMap;

use primateria_core::text::{decode_text, decode_text_head, decode_windows_1252};
use primateria_core::{Confidence, Error, Limits, Object, Result, Value};

/// `[group.]NAME;PARAM=value:value`.
#[derive(Debug, PartialEq)]
pub(crate) struct Line {
    /// The name in capitals, without its group.
    pub(crate) name: String,
    /// `item1` of `item1.TEL`, or `""`.
    pub(crate) group: String,
    /// `;PARAM=value` for each parameter, as written but for the names, in
    /// capitals.
    pub(crate) params: String,
    pub(crate) value: String,
}

impl Line {
    pub(crate) fn key(&self) -> String {
        let dot = if self.group.is_empty() { "" } else { "." };
        format!("{}{dot}{}{}", self.group, self.name, self.params)
    }

    /// `None` when there is no `:` after a name.
    pub(crate) fn parse(text: &str) -> Option<Line> {
        let mut quoted = false;
        let colon = text.find(|c| {
            quoted ^= c == '"';
            c == ':' && !quoted
        })?;
        let (head, value) = (&text[..colon], &text[colon + 1..]);
        let (name, params) = split_params(head);
        let (group, name) = name.rsplit_once('.').unwrap_or(("", name));
        let word = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if name.is_empty() || !name.chars().all(word) || !group.chars().all(word) {
            return None;
        }
        let mut all = String::new();
        for param in params {
            match param.split_once('=') {
                Some((name, value)) => {
                    all.push_str(&format!(";{}={value}", name.trim().to_ascii_uppercase()));
                }
                // vCard 2.1 leaves out the name of these.
                None => {
                    let upper = param.trim().to_ascii_uppercase();
                    let name = match &*upper {
                        "QUOTED-PRINTABLE" | "BASE64" | "7BIT" | "8BIT" => "ENCODING",
                        _ => "TYPE",
                    };
                    all.push_str(&format!(";{name}={upper}"));
                }
            }
        }
        Some(Line {
            name: name.to_ascii_uppercase(),
            group: group.to_owned(),
            params: all,
            value: value.to_owned(),
        })
    }

    /// The value of a parameter, in capitals.
    pub(crate) fn param(&self, name: &str) -> Option<String> {
        let (_, params) = split_params(&self.params);
        let mut params = params.filter_map(|param| param.split_once('='));
        let (_, value) = params.find(|(n, _)| *n == name)?;
        Some(value.trim_matches('"').to_ascii_uppercase())
    }

    /// Takes a parameter out.
    pub(crate) fn drop_param(&mut self, name: &str) {
        let (_, params) = split_params(&self.params);
        let kept = params.filter(|param| param.split_once('=').is_none_or(|(n, _)| n != name));
        self.params = kept.map(|param| format!(";{param}")).collect();
    }
}

/// What comes before the first `;`, and the parts after it. A `;` between
/// quotes is not a separator.
fn split_params(head: &str) -> (&str, impl Iterator<Item = &str>) {
    let mut quoted = false;
    let mut parts = head.split(move |c| {
        quoted ^= c == '"';
        c == ';' && !quoted
    });
    (parts.next().unwrap_or(""), parts)
}

/// Whether the first line is `BEGIN:<what>`.
pub(crate) fn probe(input: &[u8], what: &str) -> Confidence {
    let text = decode_text_head(input, 256);
    let first = text.as_deref().map(|text| text.trim_start().lines().next());
    match first.flatten().and_then(|line| line.split_once(':')) {
        Some((begin, kind))
            if begin.trim().eq_ignore_ascii_case("BEGIN")
                && kind.trim().eq_ignore_ascii_case(what) =>
        {
            Confidence::Certain
        }
        _ => Confidence::No,
    }
}

/// The file's content lines, folded ones joined.
pub(crate) fn lines(input: &[u8], bad: &'static str) -> Result<Vec<Line>> {
    let text = match decode_text(input) {
        Ok(text) => text,
        // vCard 2.1 and old exports are in the encoding of the system.
        Err(_) => Cow::Owned(decode_windows_1252(input)),
    };
    let mut out: Vec<Line> = Vec::new();
    let mut rows = text.lines().peekable();
    while let Some(row) = rows.next() {
        let mut whole = row.to_owned();
        let head = row.split(':').next().unwrap_or("");
        let quoted = head.to_ascii_uppercase().contains("QUOTED-PRINTABLE");
        loop {
            // Quoted-printable text that ends in `=` goes on with the next line.
            if quoted && whole.ends_with('=') {
                whole.pop();
                whole.push_str(rows.next().unwrap_or(""));
            // So does any line before one that starts with a space or tab.
            } else if let Some(more) = rows.next_if(|next| next.starts_with([' ', '\t'])) {
                whole.push_str(&more[1..]);
            } else {
                break;
            }
        }
        if !whole.trim().is_empty() {
            let mut line = Line::parse(&whole).ok_or(Error::Corrupt(bad))?;
            if line.param("ENCODING").as_deref() == Some("QUOTED-PRINTABLE") {
                let charset = line.param("CHARSET").unwrap_or_default();
                line.value = quoted_printable(&line.value, &charset)?;
                line.drop_param("ENCODING");
                line.drop_param("CHARSET");
            }
            out.push(line);
        }
    }
    Ok(out)
}

/// Quoted-printable text of vCard 2.1, whose line breaks become `\n`.
fn quoted_printable(text: &str, charset: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        let hex = |d: u8| char::from(d).to_digit(16);
        if let (b'=', [h, l, ..]) = (b, tail) {
            if let (Some(h), Some(l)) = (hex(*h), hex(*l)) {
                bytes.push((h * 16 + l) as u8);
                rest = &tail[2..];
                continue;
            }
        }
        bytes.push(b);
    }
    let text = match charset {
        "" | "UTF-8" | "US-ASCII" => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(bad) => decode_windows_1252(bad.as_bytes()),
        },
        "WINDOWS-1252" | "ISO-8859-1" => decode_windows_1252(&bytes),
        _ => return Err(Error::UnsupportedFeature("vcard: charset")),
    };
    Ok(text.replace("\r\n", "\n").replace('\n', "\\n"))
}

/// `\n`, `\,`, `\;` and `\\` as the characters they stand for.
pub(crate) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.as_str().chars().next()) {
            ('\\', Some(next @ ('n' | 'N' | ',' | ';' | '\\' | ':'))) => {
                chars.next();
                out.push(if matches!(next, 'n' | 'N') {
                    '\n'
                } else {
                    next
                });
            }
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = None;
    for c in text.chars() {
        match c {
            '\\' | ',' | ';' => out.extend(['\\', c]),
            '\n' if before == Some('\r') => {}
            '\n' | '\r' => out.push_str("\\n"),
            c => out.push(c),
        }
        before = Some(c);
    }
    out
}

/// Adds `NAME:value` to a file, folded so that no line is over 75 bytes.
pub(crate) fn write_line(out: &mut String, line: &str) {
    let mut len = 0;
    for c in line.chars() {
        if len + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            len = 1;
        }
        out.push(c);
        len += c.len_utf8();
    }
    out.push_str("\r\n");
}

/// One contact or event while it is read: keys and values in file order.
pub(crate) type Row = Vec<(String, String)>;

/// Adds an entry under `key`, or `key#2` and so on when the row has one.
pub(crate) fn add(row: &mut Row, counts: &mut HashMap<String, usize>, key: String, value: String) {
    let count = counts.entry(key.clone()).or_default();
    *count += 1;
    let key = if *count == 1 {
        key
    } else {
        format!("{key}#{count}")
    };
    row.push((key, value));
}

/// The rows as a table: every key any row has a value for, in the order they
/// first come. The keys, copied into every row, may total `max_input_bytes`.
pub(crate) fn table(rows: Vec<Row>, limits: &Limits) -> Result<Object<'static>> {
    let mut columns: Vec<String> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    for (key, value) in rows.iter().flatten() {
        if !value.is_empty() && !at.contains_key(&**key) {
            at.insert(key, columns.len());
            columns.push(key.clone());
        }
    }
    let nodes = (rows.len() as u64).saturating_mul(1 + columns.len() as u64);
    limits.check_data_nodes(nodes.saturating_add(1))?;
    let key_bytes: usize = columns.iter().map(String::len).sum();
    if rows.len().saturating_mul(key_bytes) > limits.max_input_bytes {
        return Err(Error::LimitExceeded("vobject: repeated names"));
    }
    let mut list = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut values = vec![""; columns.len()];
        for (key, value) in row {
            if let Some(&at) = at.get(&**key) {
                values[at] = value;
            }
        }
        let text = |text: &str| Cow::Owned(text.to_owned());
        let entries = columns.iter().zip(values);
        list.push(Value::Map(
            entries
                .map(|(key, value)| (text(key), Value::String(text(value))))
                .collect(),
        ));
    }
    Ok(Object::Data(Value::Array(list)))
}

/// The rows of a list of maps of text, for the encoders, without the empty
/// values. Numbers and booleans, as spreadsheets have them, count as text.
pub(crate) fn rows(object: &Object<'_>, what: &'static str) -> Result<Vec<Row>> {
    let Value::Array(list) = object.data()? else {
        return Err(Error::WouldLoseData(what));
    };
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let Value::Map(entries) = item else {
            return Err(Error::WouldLoseData(what));
        };
        let mut row = Row::new();
        for (key, value) in entries {
            let value = match value {
                Value::String(text) | Value::DateTime(text) => text.to_string(),
                Value::Int(number) => number.to_string(),
                Value::Bool(value) => value.to_string(),
                Value::Null => String::new(),
                _ => return Err(Error::WouldLoseData(what)),
            };
            if !value.is_empty() {
                row.push((key.to_string(), value));
            }
        }
        out.push(row);
    }
    Ok(out)
}

/// A key as `NAME;PARAM=value`, without its `#2`; `None` if it is not a
/// property.
pub(crate) fn property(key: &str) -> Option<Line> {
    let key = match key.rsplit_once('#') {
        Some((key, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => key,
        _ => key,
    };
    if key.contains(['\n', '\r']) {
        return None;
    }
    Line::parse(&format!("{}:", key.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_lines() {
        let line = Line::parse("item1.tel;type=\"a;b:c\";PREF:+55: 11").unwrap();
        assert_eq!(line.key(), "item1.TEL;TYPE=\"a;b:c\";TYPE=PREF");
        assert_eq!(line.value, "+55: 11");
        assert_eq!(line.param("TYPE").as_deref(), Some("A;B:C"));
        for bad in ["TEL", ":x", "a b:c", "ü:c"] {
            assert_eq!(Line::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn folding() {
        let mut out = String::new();
        let long = format!("NOTE:{}", "é".repeat(80));
        write_line(&mut out, &long);
        assert!(out.lines().all(|line| line.len() <= 75), "{out}");
        assert_eq!(lines(out.as_bytes(), "").unwrap()[0].value, "é".repeat(80));
    }

    #[test]
    fn escapes() {
        let text = "a, b; c\\d\ne:";
        assert_eq!(escape(text), "a\\, b\\; c\\\\d\\ne:");
        assert_eq!(unescape(&escape(text)), text);
        assert_eq!(escape("a\r\nb\rc\n\nd"), "a\\nb\\nc\\n\\nd");
        assert_eq!(unescape("a\\Nb\\x\\"), "a\nb\\x\\");
    }

    #[test]
    fn quoted_printable_of_version_2_1() {
        let file =
            b"NOTE;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:ol=C3=A1=0D=0A=\r\nmundo, =\r\nfim\r\n\
            FN;QUOTED-PRINTABLE;CHARSET=ISO-8859-1:Jos=E9\r\n";
        let found = lines(file, "").unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].key(), &*found[0].value),
            ("NOTE".into(), "olá\\nmundo, fim")
        );
        assert_eq!((found[1].key(), &*found[1].value), ("FN".into(), "José"));
    }
}
