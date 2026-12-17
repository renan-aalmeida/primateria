//! Data shaped like CSV to an OpenDocument spreadsheet.

use std::collections::HashMap;

use primateria_core::{datetime, EncodeOptions, Encoder, Error, Object, Result, Value};

use crate::xlsx_write::number;
use crate::xml::escape;
use crate::zip;

/// Writes what [`XlsxEncoder`](crate::XlsxEncoder) writes, as an ODS: a
/// list of maps as one sheet named `Sheet1`, or a map from sheet name to
/// such a list as one sheet each, the first row the keys. Cells keep their
/// types: numbers, booleans, text, local dates and date-times
/// (`office:date-value`) and times of day (`office:time-value`), shown as
/// `yyyy-mm-dd`, `yyyy-mm-dd hh:mm:ss` and `hh:mm:ss`. A null is an empty
/// cell; an empty string reads back as one. An integer past 2^53, which
/// LibreOffice's doubles round, and a date-time with a time zone, which
/// spreadsheets cannot hold, are written as text, as XLSX writes them.
///
/// Errors: `WouldLoseData` for any other shape, rows with different keys,
/// nested values or bytes in a cell, a float that is not finite, characters
/// XML cannot hold, or a sheet name LibreOffice refuses (empty, repeated,
/// with one of `[]*?:/\`, or starting or ending with `'`).
#[derive(Debug, Default, Clone, Copy)]
pub struct OdsEncoder;

const SHAPE: Error = Error::WouldLoseData(
    "ods: the top level must be a list of rows or a map of sheet name to rows",
);
const DIFFERENT_COLUMNS: Error = Error::WouldLoseData("ods: rows have different columns");
const CONTROL: Error = Error::WouldLoseData("ods: a control character XML cannot hold");
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

/// `yyyy-mm-dd`, `yyyy-mm-dd hh:mm:ss` and `hh:mm:ss` for cells `ce1`,
/// `ce2` and `ce3`, the formats the XLSX encoder gives dates.
const STYLES: &str = "<office:automatic-styles>\
<number:date-style style:name=\"N1\"><number:year number:style=\"long\"/><number:text>-</number:text>\
<number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/></number:date-style>\
<number:date-style style:name=\"N2\"><number:year number:style=\"long\"/><number:text>-</number:text>\
<number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/>\
<number:text> </number:text><number:hours number:style=\"long\"/><number:text>:</number:text>\
<number:minutes number:style=\"long\"/><number:text>:</number:text><number:seconds number:style=\"long\"/></number:date-style>\
<number:time-style style:name=\"N3\"><number:hours number:style=\"long\"/><number:text>:</number:text>\
<number:minutes number:style=\"long\"/><number:text>:</number:text><number:seconds number:style=\"long\"/></number:time-style>\
<style:style style:name=\"ce1\" style:family=\"table-cell\" style:data-style-name=\"N1\"/>\
<style:style style:name=\"ce2\" style:family=\"table-cell\" style:data-style-name=\"N2\"/>\
<style:style style:name=\"ce3\" style:family=\"table-cell\" style:data-style-name=\"N3\"/>\
</office:automatic-styles>";

const MANIFEST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\n\
<manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.3\" manifest:media-type=\"application/vnd.oasis.opendocument.spreadsheet\"/>\n\
<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\n\
</manifest:manifest>\n";

impl Encoder for OdsEncoder {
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
        let mut content = format!(
            "{DECL}<office:document-content \
xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\" office:version=\"1.3\">\
{STYLES}<office:body><office:spreadsheet>"
        );
        let mut seen: Vec<String> = Vec::with_capacity(sheets.len());
        for (name, rows) in &sheets {
            let lower = name.to_lowercase();
            if name.is_empty()
                || name.contains(['[', ']', '*', '?', ':', '/', '\\'])
                || name.starts_with('\'')
                || name.ends_with('\'')
                || seen.contains(&lower)
            {
                return Err(Error::WouldLoseData(
                    "ods: a sheet name LibreOffice refuses",
                ));
            }
            seen.push(lower);
            content.push_str("<table:table table:name=\"");
            if !escape(&mut content, name) {
                return Err(CONTROL);
            }
            content.push_str("\">");
            sheet(&mut content, rows)?;
            content.push_str("</table:table>");
        }
        content.push_str("</office:spreadsheet></office:body></office:document-content>\n");
        zip::write(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet".to_vec(),
            ),
            ("META-INF/manifest.xml", MANIFEST.as_bytes().to_vec()),
            ("content.xml", content.into_bytes()),
        ])
    }
}

fn sheet(out: &mut String, rows: &[Value<'_>]) -> Result<()> {
    let Some(first) = rows.first() else {
        return Ok(());
    };
    let Value::Map(first) = first else {
        return Err(SHAPE);
    };
    let mut columns = HashMap::with_capacity(first.len());
    for (at, (key, _)) in first.iter().enumerate() {
        if columns.insert(&**key, at).is_some() {
            return Err(Error::WouldLoseData("ods: duplicate column name"));
        }
    }
    out.push_str(&format!(
        "<table:table-column table:number-columns-repeated=\"{}\"/><table:table-row>",
        first.len().max(1)
    ));
    for (key, _) in first {
        text_cell(out, key)?;
    }
    out.push_str("</table:table-row>");
    let mut cells: Vec<Option<&Value<'_>>> = Vec::with_capacity(first.len());
    for row in rows {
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
        out.push_str("<table:table-row>");
        for value in &cells {
            cell(
                out,
                value.expect("same length and no key twice: every cell is filled"),
            )?;
        }
        out.push_str("</table:table-row>");
    }
    Ok(())
}

fn cell(out: &mut String, value: &Value<'_>) -> Result<()> {
    let typed = |out: &mut String, attrs: &str, shown: &str| {
        out.push_str(&format!(
            "<table:table-cell {attrs}><text:p>{shown}</text:p></table:table-cell>"
        ));
    };
    match value {
        Value::Null => out.push_str("<table:table-cell/>"),
        Value::Bool(b) => typed(
            out,
            &format!("office:value-type=\"boolean\" office:boolean-value=\"{b}\""),
            if *b { "TRUE" } else { "FALSE" },
        ),
        Value::Int(int) if int.unsigned_abs() > 1 << 53 => text_cell(out, &int.to_string())?,
        Value::Int(int) => typed(
            out,
            &format!("office:value-type=\"float\" office:value=\"{int}\""),
            &int.to_string(),
        ),
        Value::Float(float) if float.is_finite() => {
            let text = number(*float);
            typed(
                out,
                &format!("office:value-type=\"float\" office:value=\"{text}\""),
                &text,
            )
        }
        Value::Float(_) => return Err(Error::WouldLoseData("ods: a float that is not finite")),
        Value::String(s) => text_cell(out, s)?,
        Value::DateTime(d) => match date_attrs(d) {
            Some(attrs) => typed(out, &attrs, d),
            None => text_cell(out, d)?,
        },
        _ => {
            return Err(Error::WouldLoseData(
                "ods: a cell cannot hold a list, map or bytes",
            ))
        }
    }
    Ok(())
}

/// A text cell: a paragraph per line, runs of spaces past the first and
/// spaces at a line's start as `<text:s>`, tabs as `<text:tab>`, since ODF
/// readers collapse white space as HTML does.
fn text_cell(out: &mut String, text: &str) -> Result<()> {
    out.push_str("<table:table-cell office:value-type=\"string\">");
    for line in text.split('\n') {
        out.push_str("<text:p>");
        let mut spaces = 0usize;
        let mut at_start = true;
        for c in line.chars() {
            if c == ' ' {
                spaces += 1;
                continue;
            }
            flush(out, &mut spaces, at_start);
            at_start = false;
            match c {
                '\t' => out.push_str("<text:tab/>"),
                c if !escape(out, c.encode_utf8(&mut [0; 4])) => return Err(CONTROL),
                _ => {}
            }
        }
        flush(out, &mut spaces, at_start);
        out.push_str("</text:p>");
    }
    out.push_str("</table:table-cell>");
    Ok(())
}

/// `n` spaces: the first as a character unless at the start of a line, the
/// rest as one `<text:s>`.
fn flush(out: &mut String, spaces: &mut usize, at_start: bool) {
    let mut n = std::mem::take(spaces);
    if n > 0 && !at_start {
        out.push(' ');
        n -= 1;
    }
    match n {
        0 => {}
        1 => out.push_str("<text:s/>"),
        n => out.push_str(&format!("<text:s text:c=\"{n}\"/>")),
    }
}

/// Attributes for a local date (`2024-05-01`), local date-time (`T` or a
/// space between) or time of day (`12:30:00`, with a fraction or not);
/// `None` for anything else, including a time zone.
fn date_attrs(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let zoned = |time: &str| time.contains(['Z', 'z', '+', '-']);
    let is_date = bytes.len() >= 10 && bytes[4] == b'-' && bytes[7] == b'-';
    if is_date && text.len() == 10 {
        datetime::to_millis(&format!("{text}T00:00:00Z"))?;
        return Some(format!(
            "table:style-name=\"ce1\" office:value-type=\"date\" office:date-value=\"{text}\""
        ));
    }
    if is_date && matches!(bytes.get(10), Some(b'T' | b't' | b' ')) {
        let (date, time) = (&text[..10], &text[11..]);
        if zoned(time) {
            return None;
        }
        datetime::to_millis(&format!("{date}T{time}Z"))?;
        return Some(format!(
            "table:style-name=\"ce2\" office:value-type=\"date\" office:date-value=\"{date}T{time}\""
        ));
    }
    if bytes.get(2) == Some(&b':') && bytes.get(5) == Some(&b':') && !zoned(text) {
        datetime::to_millis(&format!("1970-01-01T{text}Z"))?;
        return Some(format!(
            "table:style-name=\"ce3\" office:value-type=\"time\" office:time-value=\"PT{}H{}M{}S\"",
            &text[..2],
            &text[3..5],
            &text[6..]
        ));
    }
    None
}
