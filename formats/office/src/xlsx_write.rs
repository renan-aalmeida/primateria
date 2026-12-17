//! Data shaped like CSV to an XLSX workbook Excel, LibreOffice and pandas
//! open.

use std::collections::HashMap;

use primateria_core::{datetime, EncodeOptions, Encoder, Error, Object, Result, Value};

use crate::xml::escape;
use crate::zip;

/// Writes a list of maps as one sheet named `Sheet1`, its first row the keys,
/// or a map from sheet name to such a list as one sheet each, the shapes
/// [`XlsxDecoder`](crate::XlsxDecoder) reads. Every row needs the first
/// row's keys, as for CSV. Cells keep their types: numbers, booleans, text,
/// and dates or times shown as `yyyy-mm-dd`, `yyyy-mm-dd hh:mm:ss` or
/// `hh:mm:ss`. A null is an empty cell. An integer past 2^53, which Excel's
/// doubles round, and a date-time with a time zone or before 1900-03-01,
/// which Excel's serial dates cannot hold, are written as text. Characters
/// XML cannot hold are kept with Excel's `_xHHHH_` escapes.
///
/// Errors: `WouldLoseData` for any other shape, nested values or bytes in a
/// cell, a float that is not finite, text over Excel's 32,767 characters, a
/// sheet name Excel refuses, or more rows or columns than a sheet holds.
#[derive(Debug, Default, Clone, Copy)]
pub struct XlsxEncoder;

const SHAPE: Error = Error::WouldLoseData(
    "xlsx: the top level must be a list of rows or a map of sheet name to rows",
);
const DIFFERENT_COLUMNS: Error = Error::WouldLoseData("xlsx: rows have different columns");
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

/// Cell formats in `styles.xml`.
const DATE: u8 = 1;
const DATE_TIME: u8 = 2;
const TIME: u8 = 3;

impl Encoder for XlsxEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let sheets: Vec<(&str, &[Value<'_>])> = match obj.data()? {
            Value::Array(rows) => vec![("Sheet1", rows.as_slice())],
            Value::Map(sheets) if !sheets.is_empty() => sheets
                .iter()
                .map(|(name, rows)| match rows {
                    Value::Array(rows) => Ok((&**name, rows.as_slice())),
                    _ => Err(SHAPE),
                })
                .collect::<Result<_>>()?,
            _ => return Err(SHAPE),
        };
        check_names(&sheets)?;
        let mut strings = Strings::default();
        let mut parts = Vec::with_capacity(sheets.len() + 6);
        for (i, (_, rows)) in sheets.iter().enumerate() {
            let xml = sheet(rows, &mut strings)?;
            parts.push((
                format!("xl/worksheets/sheet{}.xml", i + 1),
                xml.into_bytes(),
            ));
        }
        let mut workbook = format!("{DECL}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheets>");
        let mut rels = format!(
            "{DECL}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
        );
        let mut types = format!(
            "{DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/xl/workbook.xml\" ContentType=\"{CT}.sheet.main+xml\"/>\
             <Override PartName=\"/xl/styles.xml\" ContentType=\"{CT}.styles+xml\"/>\
             <Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"{CT}.sharedStrings+xml\"/>"
        );
        for (i, (name, _)) in sheets.iter().enumerate() {
            let n = i + 1;
            workbook.push_str("<sheet name=\"");
            if !escape(&mut workbook, name) {
                return Err(Error::WouldLoseData("xlsx: a sheet name Excel refuses"));
            }
            workbook.push_str(&format!("\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"));
            rels.push_str(&format!(
                "<Relationship Id=\"rId{n}\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"
            ));
            types.push_str(&format!(
                "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"{CT}.worksheet+xml\"/>"
            ));
        }
        workbook.push_str("</sheets></workbook>");
        let n = sheets.len();
        rels.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"{REL}/styles\" Target=\"styles.xml\"/>\
             <Relationship Id=\"rId{}\" Type=\"{REL}/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>",
            n + 1,
            n + 2
        ));
        types.push_str("</Types>");
        let mut all = vec![
            ("[Content_Types].xml".to_owned(), types.into_bytes()),
            ("_rels/.rels".to_owned(), ROOT_RELS.as_bytes().to_vec()),
            ("xl/workbook.xml".to_owned(), workbook.into_bytes()),
            ("xl/_rels/workbook.xml.rels".to_owned(), rels.into_bytes()),
            ("xl/styles.xml".to_owned(), STYLES.as_bytes().to_vec()),
            (
                "xl/sharedStrings.xml".to_owned(),
                strings.xml().into_bytes(),
            ),
        ];
        all.append(&mut parts);
        zip::write(&all)
    }
}

const ROOT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
</Relationships>";

/// The least Excel accepts, plus the three date formats.
const STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<numFmts count=\"3\"><numFmt numFmtId=\"164\" formatCode=\"yyyy\\-mm\\-dd\"/>\
<numFmt numFmtId=\"165\" formatCode=\"yyyy\\-mm\\-dd\\ hh:mm:ss\"/><numFmt numFmtId=\"166\" formatCode=\"hh:mm:ss\"/></numFmts>\
<fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font></fonts>\
<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
<cellXfs count=\"4\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
<xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"165\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"166\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs>\
<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>";

/// Excel's rules: 1 to 31 characters, none of `[]:*?/\`, no leading or
/// trailing `'`, names unique ignoring case, `History` reserved.
fn check_names(sheets: &[(&str, &[Value<'_>])]) -> Result<()> {
    let mut seen = Vec::with_capacity(sheets.len());
    for (name, _) in sheets {
        let lower = name.to_lowercase();
        let bad = name.is_empty()
            || name.chars().count() > 31
            || name.contains(['[', ']', ':', '*', '?', '/', '\\'])
            || name.starts_with('\'')
            || name.ends_with('\'')
            || lower == "history"
            || seen.contains(&lower);
        if bad {
            return Err(Error::WouldLoseData("xlsx: a sheet name Excel refuses"));
        }
        seen.push(lower);
    }
    Ok(())
}

#[derive(Default)]
struct Strings {
    index: HashMap<String, usize>,
    xml: String,
    count: usize,
}

impl Strings {
    fn add(&mut self, text: &str) -> Result<usize> {
        self.count += 1;
        if let Some(&at) = self.index.get(text) {
            return Ok(at);
        }
        if text.encode_utf16().count() > 32_767 {
            return Err(Error::WouldLoseData("xlsx: text over 32,767 characters"));
        }
        let at = self.index.len();
        self.index.insert(text.to_owned(), at);
        self.xml.push_str("<si><t xml:space=\"preserve\">");
        escape_x(&mut self.xml, text);
        self.xml.push_str("</t></si>");
        Ok(at)
    }

    fn xml(&self) -> String {
        format!(
            "{DECL}<sst xmlns=\"{MAIN}\" count=\"{}\" uniqueCount=\"{}\">{}</sst>",
            self.count,
            self.index.len(),
            self.xml
        )
    }
}

/// `text` escaped for XML, with what XML cannot hold as `_xHHHH_`, and an
/// underscore that would read as such an escape escaped itself (`_x005F_`).
fn escape_x(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '_' && crate::xlsx::x_escape(rest).is_some() {
            out.push_str("_x005F_");
        } else if !escape(out, c.encode_utf8(&mut [0; 4])) {
            out.push_str(&format!("_x{:04X}_", u32::from(c)));
        }
        rest = &rest[c.len_utf8()..];
    }
}

/// Excel's row and column limits.
const MAX_ROWS: usize = 1_048_576;
const MAX_COLUMNS: usize = 16_384;

fn sheet(rows: &[Value<'_>], strings: &mut Strings) -> Result<String> {
    let mut out = format!("{DECL}<worksheet xmlns=\"{MAIN}\"><sheetData>");
    if let Some(first) = rows.first() {
        let Value::Map(first) = first else {
            return Err(SHAPE);
        };
        if first.len() > MAX_COLUMNS || rows.len() >= MAX_ROWS {
            return Err(Error::WouldLoseData(
                "xlsx: more rows or columns than a sheet holds",
            ));
        }
        let mut columns = HashMap::with_capacity(first.len());
        for (at, (key, _)) in first.iter().enumerate() {
            if columns.insert(&**key, at).is_some() {
                return Err(Error::WouldLoseData("xlsx: duplicate column name"));
            }
        }
        out.push_str("<row r=\"1\">");
        for (at, (key, _)) in first.iter().enumerate() {
            let index = strings.add(key)?;
            out.push_str(&format!(
                "<c r=\"{}1\" t=\"s\"><v>{index}</v></c>",
                letters(at)
            ));
        }
        out.push_str("</row>");
        let mut cells: Vec<Option<&Value<'_>>> = Vec::with_capacity(first.len());
        for (r, row) in rows.iter().enumerate() {
            let Value::Map(row) = row else {
                return Err(SHAPE);
            };
            if row.len() != first.len() {
                return Err(DIFFERENT_COLUMNS);
            }
            cells.clear();
            cells.resize(first.len(), None);
            for (key, value) in row {
                let cell = columns
                    .get(&**key)
                    .and_then(|&at| cells.get_mut(at))
                    .ok_or(DIFFERENT_COLUMNS)?;
                if cell.replace(value).is_some() {
                    return Err(DIFFERENT_COLUMNS);
                }
            }
            let number = r + 2;
            out.push_str(&format!("<row r=\"{number}\">"));
            for (at, value) in cells.iter().enumerate() {
                let value = value.expect("same length and no key twice: every cell is filled");
                cell(
                    &mut out,
                    &format!("{}{number}", letters(at)),
                    value,
                    strings,
                )?;
            }
            out.push_str("</row>");
        }
    }
    out.push_str("</sheetData></worksheet>");
    Ok(out)
}

fn cell(out: &mut String, at: &str, value: &Value<'_>, strings: &mut Strings) -> Result<()> {
    let mut text = |out: &mut String, text: &str| -> Result<()> {
        let index = strings.add(text)?;
        out.push_str(&format!("<c r=\"{at}\" t=\"s\"><v>{index}</v></c>"));
        Ok(())
    };
    match value {
        Value::Null => {}
        Value::Bool(b) => out.push_str(&format!(
            "<c r=\"{at}\" t=\"b\"><v>{}</v></c>",
            u8::from(*b)
        )),
        Value::Int(int) if int.unsigned_abs() <= 1 << 53 => {
            out.push_str(&format!("<c r=\"{at}\"><v>{int}</v></c>"))
        }
        Value::Int(int) => text(out, &int.to_string())?,
        Value::Float(float) if float.is_finite() => {
            out.push_str(&format!("<c r=\"{at}\"><v>{}</v></c>", number(*float)))
        }
        Value::Float(_) => return Err(Error::WouldLoseData("xlsx: a float that is not finite")),
        Value::String(s) => text(out, s)?,
        Value::DateTime(d) => match serial(d) {
            Some((serial, style)) => out.push_str(&format!(
                "<c r=\"{at}\" s=\"{style}\"><v>{}</v></c>",
                number(serial)
            )),
            None => text(out, d)?,
        },
        _ => {
            return Err(Error::WouldLoseData(
                "xlsx: a cell cannot hold a list, map or bytes",
            ))
        }
    }
    Ok(())
}

/// The shortest text that reads back as `float`, in the forms `xsd:double`
/// allows.
pub(crate) fn number(float: f64) -> String {
    let magnitude = float.abs();
    if magnitude != 0.0 && !(1e-5..1e15).contains(&magnitude) {
        format!("{float:e}")
    } else {
        format!("{float}")
    }
}

/// Days from 1970-01-01 to Excel's day 0 (1899-12-30) in the 1900 system,
/// valid from day 61, 1900-03-01, past the leap day Excel counts that never
/// was.
const EPOCH: f64 = 25_569.0;
const DAY_MS: f64 = 86_400_000.0;

/// An Excel serial and cell format for a local date (`2024-05-01`), local
/// date-time (`2024-05-01T12:30:00`, `T` or space) or time (`12:30:00`);
/// `None` for anything else, a zoned time, or a date before 1900-03-01.
fn serial(text: &str) -> Option<(f64, u8)> {
    let bytes = text.as_bytes();
    let is_date = |b: &[u8]| b.len() >= 10 && b[4] == b'-' && b[7] == b'-';
    if text.len() == 10 && is_date(bytes) {
        let millis = datetime::to_millis(&format!("{text}T00:00:00Z"))?;
        let days = millis as f64 / DAY_MS + EPOCH;
        return (days >= 61.0).then_some((days, DATE));
    }
    if is_date(bytes) && matches!(bytes.get(10), Some(b'T' | b't' | b' ')) {
        let time = &text[11..];
        if time.contains(['Z', 'z', '+', '-']) {
            return None;
        }
        let millis = datetime::to_millis(&format!("{}T{time}Z", &text[..10]))?;
        let days = millis as f64 / DAY_MS + EPOCH;
        return (days >= 61.0).then_some((days, DATE_TIME));
    }
    if bytes.get(2) == Some(&b':') && !text.contains(['Z', 'z', '+', '-']) {
        let millis = datetime::to_millis(&format!("1970-01-01T{text}Z"))?;
        return Some((millis as f64 / DAY_MS, TIME));
    }
    None
}

/// `A`, `B`, ..., `Z`, `AA`, ... for a zero-based column.
fn letters(column: usize) -> String {
    let mut n = column + 1;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'A' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    String::from_utf8(out).expect("ASCII letters")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_match_excel() {
        assert_eq!(serial("2024-05-01"), Some((45_413.0, DATE)));
        assert_eq!(serial("1900-03-01"), Some((61.0, DATE)));
        assert_eq!(serial("1900-02-28"), None);
        assert_eq!(serial("2024-05-01T18:00:00"), Some((45_413.75, DATE_TIME)));
        assert_eq!(serial("2024-05-01 18:00:00"), Some((45_413.75, DATE_TIME)));
        assert_eq!(serial("12:00:00"), Some((0.5, TIME)));
        assert_eq!(serial("2024-05-01T18:00:00Z"), None);
        assert_eq!(serial("2024-05-01T18:00:00-03:00"), None);
        assert_eq!(serial("May 1"), None);
    }

    #[test]
    fn column_letters() {
        assert_eq!(letters(0), "A");
        assert_eq!(letters(25), "Z");
        assert_eq!(letters(26), "AA");
        assert_eq!(letters(16_383), "XFD");
    }

    #[test]
    fn numbers_read_back() {
        for float in [
            0.0,
            1234.5,
            -7.25,
            0.001,
            1e-300,
            1.5e300,
            12_345_678_901_234_567_890.0,
        ] {
            assert_eq!(number(float).parse::<f64>().unwrap(), float);
        }
        assert_eq!(number(1234.5), "1234.5");
    }

    #[test]
    fn x_escapes() {
        let mut out = String::new();
        escape_x(&mut out, "a\u{1}b_x0041_c&");
        assert_eq!(out, "a_x0001_b_x005F_x0041_c&amp;");
    }
}
