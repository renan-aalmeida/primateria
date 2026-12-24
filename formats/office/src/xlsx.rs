//! XLSX workbooks (ECMA-376 SpreadsheetML) into data: each sheet a list of
//! rows keyed by its first row, as the CSV decoder does.

use std::borrow::Cow;
use std::collections::HashMap;

use primateria_core::{datetime, DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use crate::xml::{attr, Token, Tokens};
use crate::zip::Archive;

pub(crate) type Owned = Value<'static>;

/// Decodes the cached values of every non-empty sheet. One such sheet is an
/// `Array` of `Map`s keyed by its first row (an empty header cell is keyed by
/// its column letters), cells missing from a row are `""`; several sheets are
/// a `Map` from sheet name to that list. Numbers are `Int` when written
/// without a fraction or exponent and fit, else `Float`; numbers whose cell
/// format is a date or time become a `DateTime` (`2024-05-01`,
/// `2024-05-01T12:30:00` or `12:30:00`, in the workbook's 1900 or 1904 date
/// system); shared, inline and formula strings are `String`s; booleans
/// `Bool`; errors their text (`#DIV/0!`).
///
/// Errors: `Corrupt("office: ...")`/`Corrupt("zip: ...")` for a damaged
/// package; `UnsupportedFeature("xlsx: duplicate column name")`, as CSV;
/// `LimitExceeded("office: repeated column names")` when the names, copied into
/// every row, total over `max_input_bytes` in all the sheets, also as CSV;
/// `LimitExceeded("office: cell text")` when the text of the cells does, added
/// to those names, as many cells may share one long string.
#[derive(Debug, Default, Clone, Copy)]
pub struct XlsxDecoder;

impl Decoder for XlsxDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let archive = Archive::open(input)?;
        let part = |name: &str| -> Result<Vec<u8>> {
            archive
                .read(name, limits)?
                .ok_or(Error::Corrupt("xlsx: missing workbook part"))
        };
        let rels = relationships(&part("xl/_rels/workbook.xml.rels")?)?;
        let by_type = |kind: &str, default: &str| {
            rels.values()
                .find(|(t, _)| t.ends_with(kind))
                .map_or_else(|| default.to_owned(), |(_, target)| target.clone())
        };
        let strings =
            match archive.read(&by_type("/sharedStrings", "xl/sharedStrings.xml"), limits)? {
                Some(bytes) => shared_strings(&bytes)?,
                None => Vec::new(),
            };
        let dates = match archive.read(&by_type("/styles", "xl/styles.xml"), limits)? {
            Some(bytes) => date_styles(&bytes)?,
            None => Vec::new(),
        };
        let (sheets, date1904) = workbook(&part("xl/workbook.xml")?)?;

        let (mut nodes, mut copied) = (1, 0);
        let mut out = Vec::new();
        for (name, id) in sheets {
            let Some((_, target)) = rels.get(&id) else {
                continue;
            };
            let Some(bytes) = archive.read(target, limits)? else {
                continue;
            };
            let cells = Cells {
                strings: &strings,
                dates: &dates,
                date1904,
            };
            let rows = sheet(&bytes, &cells, limits, &mut nodes, &mut copied)?;
            if let Some(rows) = rows {
                out.push((Cow::Owned(name), rows));
            }
        }
        Ok(Object::Data(workbook_value(out, limits)?))
    }
}

/// No sheets: an empty list; one: its rows; several: a map by sheet name.
pub(crate) fn workbook_value(
    mut sheets: Vec<(Cow<'static, str>, Owned)>,
    limits: &Limits,
) -> Result<Owned> {
    limits.check_data_depth(if sheets.len() > 1 { 3 } else { 2 })?;
    Ok(match sheets.len() {
        0 => Value::Array(Vec::new()),
        1 => sheets.pop().expect("one sheet").1,
        _ => Value::Map(sheets),
    })
}

/// `Id → (Type, target path in the package)` from a `.rels` part of `xl/`.
fn relationships(bytes: &[u8]) -> Result<HashMap<String, (String, String)>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut rels = HashMap::new();
    while let Some(token) = tokens.next_token()? {
        if let Token::Start {
            name: "Relationship",
            attrs,
            ..
        } = token
        {
            let (Some(id), Some(kind), Some(target)) = (
                attr(attrs, "Id"),
                attr(attrs, "Type"),
                attr(attrs, "Target"),
            ) else {
                continue;
            };
            let target = match target.strip_prefix('/') {
                Some(absolute) => absolute.to_owned(),
                None => format!("xl/{target}"),
            };
            rels.insert(id.into_owned(), (kind.into_owned(), target));
        }
    }
    Ok(rels)
}

/// The character an `_xHHHH_` escape at the start of `text` stands for,
/// which Excel writes for characters XML cannot hold (ECMA-376 `ST_Xstring`).
pub(crate) fn x_escape(text: &str) -> Option<char> {
    let hex = text.strip_prefix("_x")?.get(..5)?.strip_suffix('_')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

/// `text` with its `_xHHHH_` escapes undone.
fn unescape_x(text: &str) -> Cow<'_, str> {
    if !text.contains("_x") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        match x_escape(rest) {
            Some(escaped) => {
                out.push(escaped);
                rest = &rest[7..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    Cow::Owned(out)
}

/// Each `<si>`'s text: its `<t>`s joined, phonetic runs (`<rPh>`) left out.
fn shared_strings(bytes: &[u8]) -> Result<Vec<String>> {
    let mut tokens = Tokens::new(bytes)?;
    let (mut strings, mut current, mut in_t, mut in_phonetic) =
        (Vec::new(), String::new(), false, false);
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start { name: "si", .. } => current.clear(),
            Token::End("si") => {
                strings.push(unescape_x(&current).into_owned());
                current.clear();
            }
            Token::Start {
                name: "rPh",
                self_closing: false,
                ..
            } => in_phonetic = true,
            Token::End("rPh") => in_phonetic = false,
            Token::Start {
                name: "t",
                self_closing,
                ..
            } => in_t = !self_closing,
            Token::End("t") => in_t = false,
            Token::Text(text) if in_t && !in_phonetic => current.push_str(&text),
            _ => {}
        }
    }
    Ok(strings)
}

/// For each cell format (`<cellXfs>` index), whether it shows a date or time.
fn date_styles(bytes: &[u8]) -> Result<Vec<bool>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut custom = HashMap::new();
    let (mut in_cell_xfs, mut styles) = (false, Vec::new());
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start {
                name: "numFmt",
                attrs,
                ..
            } => {
                if let (Some(id), Some(code)) = (attr(attrs, "numFmtId"), attr(attrs, "formatCode"))
                {
                    custom.insert(id.into_owned(), is_date_code(&code));
                }
            }
            Token::Start {
                name: "cellXfs",
                self_closing: false,
                ..
            } => in_cell_xfs = true,
            Token::End("cellXfs") => in_cell_xfs = false,
            Token::Start {
                name: "xf", attrs, ..
            } if in_cell_xfs => {
                let id = attr(attrs, "numFmtId").unwrap_or(Cow::Borrowed("0"));
                let builtin = id.parse().is_ok_and(is_builtin_date);
                styles.push(builtin || custom.get(id.as_ref()).copied().unwrap_or(false));
            }
            _ => {}
        }
    }
    Ok(styles)
}

/// Whether a number format every workbook has shows a date or time.
pub(crate) fn is_builtin_date(id: u32) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

/// Whether a number format code shows a date or time: a `y m d h s` outside
/// quotes, brackets (`[Red]`, `[$-409]`) and escaped characters.
pub(crate) fn is_date_code(code: &str) -> bool {
    let (mut quoted, mut bracket, mut escaped) = (false, false, false);
    for c in code.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => escaped = true,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' if !quoted && !bracket => {
                return true
            }
            _ => {}
        }
    }
    false
}

/// The sheets in workbook order, `(name, relationship id)`, and whether the
/// workbook counts dates from 1904.
fn workbook(bytes: &[u8]) -> Result<(Vec<(String, String)>, bool)> {
    let mut tokens = Tokens::new(bytes)?;
    let (mut sheets, mut date1904) = (Vec::new(), false);
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start {
                name: "sheet",
                attrs,
                ..
            } => {
                if let (Some(name), Some(id)) = (attr(attrs, "name"), attr(attrs, "r:id")) {
                    sheets.push((name.into_owned(), id.into_owned()));
                }
            }
            Token::Start {
                name: "workbookPr",
                attrs,
                ..
            } => {
                date1904 = attr(attrs, "date1904").is_some_and(|v| v == "1" || v == "true");
            }
            _ => {}
        }
    }
    Ok((sheets, date1904))
}

struct Cells<'c> {
    strings: &'c [String],
    dates: &'c [bool],
    date1904: bool,
}

/// One sheet's rows keyed by its first row; `None` when it has no values.
fn sheet(
    bytes: &[u8],
    cells: &Cells<'_>,
    limits: &Limits,
    nodes: &mut u64,
    copied: &mut usize,
) -> Result<Option<Owned>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut rows: Vec<Vec<(u32, Owned)>> = Vec::new();
    let (mut row, mut next_col) = (Vec::new(), 0u32);
    let mut cell: Option<(u32, Option<String>, usize)> = None;
    let (mut text, mut in_value) = (String::new(), false);
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start {
                name: "row",
                self_closing,
                ..
            } => {
                row = Vec::new();
                next_col = 0;
                if self_closing {
                    rows.push(Vec::new());
                }
            }
            Token::End("row") => rows.push(std::mem::take(&mut row)),
            Token::Start {
                name: "c",
                attrs,
                self_closing,
            } => {
                let col = attr(attrs, "r")
                    .and_then(|r| column(&r))
                    .unwrap_or(next_col);
                next_col = col + 1;
                let style = attr(attrs, "s").and_then(|s| s.parse().ok()).unwrap_or(0);
                let kind = attr(attrs, "t").map(Cow::into_owned);
                text.clear();
                if !self_closing {
                    cell = Some((col, kind, style));
                }
            }
            Token::Start {
                name: "v" | "t",
                self_closing: false,
                ..
            } if cell.is_some() => in_value = true,
            Token::End("v" | "t") => in_value = false,
            Token::Text(t) if in_value => text.push_str(&t),
            Token::End("c") => {
                if let Some((col, kind, style)) = cell.take() {
                    if let Some(value) = cell_value(kind.as_deref(), &text, style, cells) {
                        *nodes += 1;
                        limits.check_data_nodes(*nodes)?;
                        count_text(&value, 1, copied, limits)?;
                        row.push((col, value.into_owned()));
                    }
                }
            }
            _ => {}
        }
    }
    records(
        rows,
        Error::UnsupportedFeature("xlsx: duplicate column name"),
        limits,
        nodes,
        copied,
    )
}

/// Adds the text of `times` copies of a cell to `copied`, before they are made.
pub(crate) fn count_text(
    value: &Value<'_>,
    times: u32,
    copied: &mut usize,
    limits: &Limits,
) -> Result<()> {
    if let Value::String(text) | Value::DateTime(text) = value {
        *copied = copied.saturating_add(text.len().saturating_mul(times as usize));
        if *copied > limits.max_input_bytes {
            return Err(Error::LimitExceeded("office: cell text"));
        }
    }
    Ok(())
}

/// Rows of `(column, value)` cells as maps keyed by the first non-empty row;
/// `None` when no row has a value. An empty header cell is keyed by its
/// column letters, as is a column the header lacks; a missing cell is `""`.
/// `copied` is the bytes of the cells' text and of the names copied into the
/// rows, of all the sheets.
pub(crate) fn records(
    rows: Vec<Vec<(u32, Owned)>>,
    duplicate: Error,
    limits: &Limits,
    nodes: &mut u64,
    copied: &mut usize,
) -> Result<Option<Owned>> {
    let mut rows = rows.into_iter().filter(|row| !row.is_empty());
    let Some(header) = rows.next() else {
        return Ok(None);
    };
    let mut keys: Vec<(u32, String)> = header
        .into_iter()
        .map(|(col, value)| {
            let key = match value {
                Value::String(s) if !s.is_empty() => s.into_owned(),
                Value::String(_) => letters(col),
                Value::Int(n) => n.to_string(),
                Value::Float(f) => f.to_string(),
                Value::Bool(b) => b.to_string(),
                Value::DateTime(d) => d.into_owned(),
                _ => letters(col),
            };
            (col, key)
        })
        .collect();
    let rows: Vec<Vec<(u32, Owned)>> = rows.collect();
    for row in &rows {
        for (col, _) in row {
            if !keys.iter().any(|(c, _)| c == col) {
                keys.push((*col, letters(*col)));
            }
        }
    }
    keys.sort_by_key(|(col, _)| *col);
    let mut names: Vec<&str> = keys.iter().map(|(_, k)| k.as_str()).collect();
    names.sort_unstable();
    if names.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(duplicate);
    }
    *nodes += (rows.len() * keys.len()) as u64;
    limits.check_data_nodes(*nodes)?;
    let key_bytes: usize = keys.iter().map(|(_, key)| key.len()).sum();
    *copied = copied.saturating_add(rows.len().saturating_mul(key_bytes));
    if *copied > limits.max_input_bytes {
        return Err(Error::LimitExceeded("office: repeated column names"));
    }
    let records = rows
        .into_iter()
        .map(|mut row| {
            Value::Map(
                keys.iter()
                    .map(|(col, key)| {
                        let value = row
                            .iter()
                            .position(|(c, _)| c == col)
                            .map_or(Value::String(Cow::Borrowed("")), |i| row.swap_remove(i).1);
                        (Cow::Owned(key.clone()), value)
                    })
                    .collect(),
            )
        })
        .collect();
    Ok(Some(Value::Array(records)))
}

/// The value of a cell with type `kind` and text `text`; `None` for an empty one.
fn cell_value<'c>(
    kind: Option<&str>,
    text: &'c str,
    style: usize,
    cells: &Cells<'c>,
) -> Option<Value<'c>> {
    match kind {
        Some("s") => text
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|i| cells.strings.get(i))
            .map(|s| Value::String(Cow::Borrowed(s))),
        Some("str" | "inlineStr" | "e") => Some(Value::String(unescape_x(text))),
        Some("b") => Some(Value::Bool(text.trim() == "1")),
        Some("d") => Some(Value::DateTime(Cow::Borrowed(text.trim()))),
        _ if text.trim().is_empty() => None,
        _ => {
            let text = text.trim();
            let number: f64 = text.parse().ok()?;
            if cells.dates.get(style).copied().unwrap_or(false) {
                if let Some(date) = serial_date(number, cells.date1904) {
                    return Some(Value::DateTime(Cow::Owned(date)));
                }
            }
            match text.parse::<i64>() {
                Ok(int) => Some(Value::Int(int)),
                Err(_) => Some(Value::Float(number)),
            }
        }
    }
}

/// An Excel serial date as local date-time text, to the millisecond.
pub(crate) fn serial_date(serial: f64, date1904: bool) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    // Days from 1970-01-01 to Excel's day 0. The 1900 system counts a
    // 1900-02-29 that never was, so its day 0 shifts after day 60.
    let epoch = if date1904 {
        -24_107.0
    } else if serial < 60.0 {
        -25_568.0
    } else if serial < 61.0 {
        return None;
    } else {
        -25_569.0
    };
    let millis = ((serial + epoch) * 86_400_000.0).round() as i64;
    let text = datetime::from_millis(millis)?;
    let text = text.strip_suffix('Z').unwrap_or(&text);
    Some(if serial < 1.0 && !date1904 {
        text.split_once('T')
            .map_or(text, |(_, time)| time)
            .to_owned()
    } else {
        text.strip_suffix("T00:00:00").unwrap_or(text).to_owned()
    })
}

/// The zero-based column of a cell reference such as `AB12`.
fn column(reference: &str) -> Option<u32> {
    let letters = reference.bytes().take_while(u8::is_ascii_alphabetic);
    let mut col = 0u32;
    let mut any = false;
    for b in letters {
        col = col
            .checked_mul(26)?
            .checked_add(u32::from(b.to_ascii_uppercase() - b'A') + 1)?;
        any = true;
    }
    any.then(|| col - 1)
}

/// Column letters for a zero-based column.
fn letters(mut col: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).expect("ASCII")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_that_share_a_part_count_its_text_each_time() {
        let text = "v".repeat(600_000);
        let workbook = |sheets: &str| {
            let part = |name: &str, xml: String| (name.to_owned(), xml.into_bytes());
            crate::zip::write(&[
                part(
                    "xl/_rels/workbook.xml.rels",
                    "<Relationships><Relationship Id=\"a\" Type=\"worksheet\" Target=\"s.xml\"/></Relationships>".to_owned(),
                ),
                part("xl/workbook.xml", format!("<workbook><sheets>{sheets}</sheets></workbook>")),
                part(
                    "xl/s.xml",
                    format!("<worksheet><row><c><v>1</v></c></row><row><c t=\"inlineStr\"><is><t>{text}</t></is></c></row></worksheet>"),
                ),
            ])
            .unwrap()
        };
        let limits = Limits {
            max_input_bytes: 1 << 20,
            ..Limits::default()
        };
        let (a, b) = (
            "<sheet name=\"A\" r:id=\"a\"/>",
            "<sheet name=\"B\" r:id=\"a\"/>",
        );
        let decode = |sheets: &str| {
            XlsxDecoder
                .decode(&workbook(sheets), &DecodeContext::new(&limits))
                .map(|_| ())
        };
        assert!(decode(a).is_ok());
        assert!(matches!(
            decode(&format!("{a}{b}")),
            Err(Error::LimitExceeded("office: cell text"))
        ));
    }

    #[test]
    fn columns_and_letters() {
        for (text, col) in [
            ("A1", 0),
            ("Z9", 25),
            ("AA1", 26),
            ("AZ3", 51),
            ("XFD1048576", 16_383),
        ] {
            assert_eq!(column(text), Some(col));
            assert_eq!(
                letters(col),
                text.trim_end_matches(|c: char| c.is_ascii_digit())
            );
        }
        assert_eq!(column("12"), None);
    }

    #[test]
    fn serial_dates() {
        assert_eq!(serial_date(1.0, false).as_deref(), Some("1900-01-01"));
        assert_eq!(serial_date(59.0, false).as_deref(), Some("1900-02-28"));
        assert_eq!(serial_date(60.0, false), None);
        assert_eq!(serial_date(61.0, false).as_deref(), Some("1900-03-01"));
        assert_eq!(
            serial_date(45413.5, false).as_deref(),
            Some("2024-05-01T12:00:00")
        );
        assert_eq!(serial_date(0.75, false).as_deref(), Some("18:00:00"));
        assert_eq!(serial_date(0.0, true).as_deref(), Some("1904-01-01"));
    }

    #[test]
    fn date_codes() {
        for code in [
            "dd/mm/yyyy",
            "h:mm AM/PM",
            "[$-416]mmmm\\ yyyy",
            "yyyy-mm-dd\"T\"hh:mm",
        ] {
            assert!(is_date_code(code), "{code}");
        }
        for code in ["General", "0.00", "#,##0 \"dias\"", "[Red]0%", "\\d0"] {
            assert!(!is_date_code(code), "{code}");
        }
    }
}
