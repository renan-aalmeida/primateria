//! OpenDocument spreadsheets (ODF 1.3, `content.xml`) into data.

use std::borrow::Cow;

use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use crate::xlsx::{count_text, records, workbook_value, Owned};
use crate::xml::{attr, Token, Tokens};
use crate::zip::Archive;

/// Decodes like [`XlsxDecoder`](crate::XlsxDecoder): each non-empty sheet a
/// list of maps keyed by its first row, several sheets a map by name. Cells
/// keep the type the file states: numbers (`Int` without a fraction or
/// exponent), booleans, dates and date-times as written (`2024-05-01`,
/// `2024-05-01T18:30:00`), times as `12:30:00`, text with its spaces, tabs
/// and line breaks. Formulas give their saved results; comments are left
/// out.
///
/// Errors: `Corrupt("office: ...")`/`Corrupt("zip: ...")` for a damaged
/// package; `UnsupportedFeature("ods: duplicate column name")`, as CSV;
/// core's limits, counting repeated rows and cells as they expand;
/// `LimitExceeded("office: repeated column names")` and
/// `LimitExceeded("office: cell text")`, as XLSX.
#[derive(Debug, Default, Clone, Copy)]
pub struct OdsDecoder;

impl Decoder for OdsDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let archive = Archive::open(input)?;
        let content = archive
            .read("content.xml", limits)?
            .ok_or(Error::Corrupt("ods: no content.xml"))?;
        Ok(Object::Data(spreadsheet(&content, limits)?))
    }
}

/// One cell being read: its value from attributes, or its text.
struct Cell {
    value: Option<Owned>,
    text: Option<String>,
    repeat: u32,
}

fn spreadsheet(bytes: &[u8], limits: &Limits) -> Result<Owned> {
    let mut tokens = Tokens::new(bytes)?;
    let mut sheets = Vec::new();
    let (mut nodes, mut copied) = (1u64, 0);
    let mut name = String::new();
    let mut rows: Vec<Vec<(u32, Owned)>> = Vec::new();
    let (mut row, mut row_repeat, mut col) = (Vec::new(), 1u32, 0u32);
    let mut cell: Option<Cell> = None;
    // Paragraphs read in this cell, whether inside one, and nesting of
    // skipped elements.
    let (mut paragraphs, mut in_paragraph, mut skip) = (0u32, false, 0u32);
    while let Some(token) = tokens.next_token()? {
        if skip > 0 {
            match token {
                Token::Start {
                    name: "office:annotation",
                    self_closing: false,
                    ..
                } => skip += 1,
                Token::End("office:annotation") => skip -= 1,
                _ => {}
            }
            continue;
        }
        match token {
            Token::Start {
                name: "office:annotation",
                self_closing: false,
                ..
            } => skip = 1,
            Token::Start {
                name: "table:table",
                attrs,
                self_closing,
            } => {
                name = attr(attrs, "table:name").unwrap_or_default().into_owned();
                rows.clear();
                if self_closing {
                    name.clear();
                }
            }
            Token::End("table:table") => {
                let duplicate = Error::UnsupportedFeature("ods: duplicate column name");
                let rows = std::mem::take(&mut rows);
                if let Some(value) = records(rows, duplicate, limits, &mut nodes, &mut copied)? {
                    sheets.push((Cow::Owned(std::mem::take(&mut name)), value));
                }
            }
            Token::Start {
                name: "table:table-row",
                attrs,
                self_closing,
            } => {
                row = Vec::new();
                col = 0;
                row_repeat = repeat(attrs, "table:number-rows-repeated");
                if self_closing {
                    rows.push(Vec::new());
                }
            }
            Token::End("table:table-row") => {
                let row = std::mem::take(&mut row);
                // Trailing blank rows come as one row repeated a million
                // times; only rows with values are copied.
                let copies = if row.is_empty() { 1 } else { row_repeat };
                nodes += u64::from(copies - 1) * row.len() as u64;
                limits.check_data_nodes(nodes)?;
                for (_, value) in &row {
                    count_text(value, copies - 1, &mut copied, limits)?;
                }
                for _ in 1..copies {
                    rows.push(row.clone());
                }
                rows.push(row);
            }
            Token::Start {
                name: tag @ ("table:table-cell" | "table:covered-table-cell"),
                attrs,
                self_closing,
            } => {
                let repeat = repeat(attrs, "table:number-columns-repeated");
                let value = if tag == "table:table-cell" {
                    typed(attrs)
                } else {
                    None
                };
                let cell_now = Cell {
                    value,
                    text: None,
                    repeat,
                };
                paragraphs = 0;
                if self_closing {
                    finish(
                        cell_now,
                        &mut row,
                        &mut col,
                        &mut nodes,
                        &mut copied,
                        limits,
                    )?;
                } else {
                    cell = Some(cell_now);
                }
            }
            Token::End("table:table-cell" | "table:covered-table-cell") => {
                if let Some(done) = cell.take() {
                    finish(done, &mut row, &mut col, &mut nodes, &mut copied, limits)?;
                }
            }
            Token::End("text:p") => in_paragraph = false,
            Token::Start {
                name: "text:p",
                self_closing,
                ..
            } => {
                in_paragraph = !self_closing;
                if let Some(cell) = &mut cell {
                    let text = cell.text.get_or_insert_with(String::new);
                    if paragraphs > 0 {
                        text.push('\n');
                    }
                    paragraphs += 1;
                }
            }
            Token::Start {
                name: "text:s",
                attrs,
                ..
            } => {
                if let Some(text) = cell.as_mut().and_then(|c| c.text.as_mut()) {
                    let count = attr(attrs, "text:c")
                        .and_then(|c| c.parse().ok())
                        .unwrap_or(1usize);
                    text.extend(std::iter::repeat_n(' ', count.min(1 << 16)));
                }
            }
            Token::Start {
                name: "text:tab", ..
            } => {
                if let Some(text) = cell.as_mut().and_then(|c| c.text.as_mut()) {
                    text.push('\t');
                }
            }
            Token::Start {
                name: "text:line-break",
                ..
            } => {
                if let Some(text) = cell.as_mut().and_then(|c| c.text.as_mut()) {
                    text.push('\n');
                }
            }
            Token::Text(t) if in_paragraph => {
                if let Some(text) = cell.as_mut().and_then(|c| c.text.as_mut()) {
                    text.push_str(&t);
                }
            }
            _ => {}
        }
    }
    workbook_value(sheets, limits)
}

fn repeat(attrs: &str, name: &str) -> u32 {
    attr(attrs, name)
        .and_then(|n| n.parse().ok())
        .unwrap_or(1)
        .max(1)
}

/// Places a cell `repeat` times; a blank one only moves the column.
fn finish(
    cell: Cell,
    row: &mut Vec<(u32, Owned)>,
    col: &mut u32,
    nodes: &mut u64,
    copied: &mut usize,
    limits: &Limits,
) -> Result<()> {
    let value = match (cell.value, cell.text) {
        (Some(value), _) => Some(value),
        (None, Some(text)) if !text.is_empty() => Some(Value::String(Cow::Owned(text))),
        _ => None,
    };
    if let Some(value) = value {
        *nodes += u64::from(cell.repeat);
        limits.check_data_nodes(*nodes)?;
        count_text(&value, cell.repeat, copied, limits)?;
        for i in 0..cell.repeat {
            row.push((col.saturating_add(i), value.clone()));
        }
    }
    *col = col.saturating_add(cell.repeat);
    Ok(())
}

/// The value a cell's `office:value-type` states; `None` for text, which
/// comes from its paragraphs.
fn typed(attrs: &str) -> Option<Owned> {
    let value = |name: &str| attr(attrs, name).map(|v| v.trim().to_owned());
    match attr(attrs, "office:value-type")?.as_ref() {
        "float" | "percentage" | "currency" => {
            let text = value("office:value")?;
            let number: f64 = text.parse().ok()?;
            Some(match text.parse::<i64>() {
                Ok(int) => Value::Int(int),
                Err(_) => Value::Float(number),
            })
        }
        "boolean" => Some(Value::Bool(value("office:boolean-value")? == "true")),
        "date" => Some(Value::DateTime(Cow::Owned(value("office:date-value")?))),
        "time" => {
            let duration = value("office:time-value")?;
            Some(match clock(&duration) {
                Some(time) => Value::DateTime(Cow::Owned(time)),
                None => Value::String(Cow::Owned(duration)),
            })
        }
        _ => None,
    }
}

/// `PT18H30M00S` (an ISO 8601 duration under a day, as spreadsheets store
/// times) as `18:30:00`, with a fraction when it has one.
fn clock(duration: &str) -> Option<String> {
    let rest = duration.strip_prefix("PT")?;
    let (hours, rest) = rest.split_once('H')?;
    let (minutes, rest) = rest.split_once('M')?;
    let seconds = rest.strip_suffix('S')?;
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    let whole: u32 = whole.parse().ok()?;
    if hours >= 24 || minutes >= 60 || whole >= 60 || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    Some(match fraction {
        "" => format!("{hours:02}:{minutes:02}:{whole:02}"),
        _ => format!("{hours:02}:{minutes:02}:{whole:02}.{fraction}"),
    })
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn durations_as_clock_times() {
        assert_eq!(clock("PT18H30M00S").as_deref(), Some("18:30:00"));
        assert_eq!(clock("PT00H00M01.500S").as_deref(), Some("00:00:01.5"));
        assert_eq!(clock("PT36H00M00S"), None);
        assert_eq!(clock("P1DT1H"), None);
    }
}

#[cfg(test)]
mod sheet_tests {
    use primateria_core::{Error, Limits, Value};

    use super::spreadsheet;

    fn sheet(rows: &str) -> String {
        format!(
            "<office:document-content><office:body><office:spreadsheet>\
             <table:table table:name=\"S\">{rows}</table:table>\
             </office:spreadsheet></office:body></office:document-content>"
        )
    }

    fn s(text: &str) -> Value<'static> {
        Value::String(text.to_owned().into())
    }

    #[test]
    fn repeats_spaces_and_covered_cells() {
        let xml = sheet(
            "<table:table-row><table:table-cell office:value-type=\"string\"><text:p>a</text:p></table:table-cell>\
             <table:table-cell table:number-columns-spanned=\"2\" office:value-type=\"string\"><text:p>b</text:p></table:table-cell>\
             <table:covered-table-cell/>\
             <table:table-cell table:number-columns-repeated=\"1000\"/></table:table-row>\
             <table:table-row table:number-rows-repeated=\"2\">\
             <table:table-cell office:value-type=\"percentage\" office:value=\"0.25\"><text:p>25%</text:p></table:table-cell>\
             <table:table-cell office:value-type=\"string\"><text:p>x<text:s text:c=\"2\"/>y<text:tab/>z</text:p><text:p>two</text:p>\
             <office:annotation><text:p>a note</text:p></office:annotation></table:table-cell>\
             <table:table-cell office:value-type=\"time\" office:time-value=\"PT36H00M00S\"/></table:table-row>\
             <table:table-row table:number-rows-repeated=\"1048570\"><table:table-cell table:number-columns-repeated=\"1024\"/></table:table-row>",
        );
        let row = Value::Map(vec![
            ("a".into(), Value::Float(0.25)),
            ("b".into(), s("x  y\tz\ntwo")),
            ("C".into(), s("PT36H00M00S")),
        ]);
        let value = spreadsheet(xml.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(value, Value::Array(vec![row.clone(), row]));
    }

    #[test]
    fn repeated_text_is_bounded() {
        let limits = Limits {
            max_input_bytes: 1 << 20,
            ..Limits::default()
        };
        let text = "v".repeat(1000);
        let table = |rows: u32, columns: u32| {
            sheet(&format!(
                "<table:table-row><table:table-cell><text:p>k</text:p></table:table-cell></table:table-row>\
                 <table:table-row table:number-rows-repeated=\"{rows}\">\
                 <table:table-cell table:number-columns-repeated=\"{columns}\"><text:p>{text}</text:p></table:table-cell></table:table-row>"
            ))
        };
        assert!(spreadsheet(table(1000, 1).as_bytes(), &limits).is_ok());
        for (rows, columns) in [(1200, 1), (1, 1200), (40, 30)] {
            let xml = table(rows, columns);
            assert!(matches!(
                spreadsheet(xml.as_bytes(), &limits),
                Err(Error::LimitExceeded("office: cell text"))
            ));
            assert!(spreadsheet(xml.as_bytes(), &Limits::default()).is_ok());
        }
    }

    #[test]
    fn refusals() {
        let duplicate = sheet(
            "<table:table-row><table:table-cell table:number-columns-repeated=\"2\" office:value-type=\"string\"><text:p>k</text:p></table:table-cell></table:table-row>",
        );
        assert!(matches!(
            spreadsheet(duplicate.as_bytes(), &Limits::default()),
            Err(Error::UnsupportedFeature(_))
        ));
        // A repeated value cell counts every copy against the node limit.
        let huge = sheet(
            "<table:table-row table:number-rows-repeated=\"100000\"><table:table-cell table:number-columns-repeated=\"100000\" office:value-type=\"float\" office:value=\"1\"/></table:table-row>",
        );
        assert!(spreadsheet(huge.as_bytes(), &Limits::default()).is_err());
        let empty = spreadsheet(sheet("").as_bytes(), &Limits::default()).unwrap();
        assert_eq!(empty, Value::Array(Vec::new()));
    }
}
