use std::borrow::Cow;
use std::collections::HashMap;

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Value};

const DIFFERENT_COLUMNS: Error = Error::WouldLoseData("csv: rows have different columns");
const NOT_MAPS: Error = Error::WouldLoseData("csv: rows must be maps");

#[derive(Debug, Default, Clone, Copy)]
pub struct CsvEncoder;

impl Encoder for CsvEncoder {
    /// Writes an `Array` of `Map`s as RFC 4180 CSV, like Python's `csv.writer`
    /// with `lineterminator='\r\n'` and `QUOTE_MINIMAL`: `,` delimiter, CRLF
    /// after every record, the header first. Columns follow the first map's
    /// key order; every map must have the same key set, in any order. An empty
    /// `Array` is empty output.
    ///
    /// Values: `String` and `DateTime` as is, `Int` in decimal, `Float` as
    /// Python's `repr` (`1.0`, `1e+16`, `nan`), `Bool` as `true`/`false`.
    ///
    /// A field is quoted, with `"` doubled, when it contains `,` `"` CR or LF,
    /// or is empty in a single-column row, as Python does; and, unlike Python,
    /// when it starts or ends with whitespace or starts with U+FEFF, and for a
    /// header name containing `;` or tab, so that our decoder's delimiter
    /// detection and BOM skip read it back unchanged.
    ///
    /// Errors: `ClassMismatch` for a non-data object; `WouldLoseData` with
    /// "csv: the top level must be a list of rows", "csv: rows must be maps",
    /// "csv: rows have no columns", "csv: duplicate column name",
    /// "csv: rows have different columns", "csv: null", "csv: binary data" or
    /// "csv: nested values".
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        encode(obj, b',')
    }
}

/// Tab-separated values, the same rows and rules as [`CsvEncoder`] with a tab
/// for the comma: Python's `csv.writer` with the `excel-tab` dialect. Header
/// names containing `,` or `;` are quoted, so delimiter detection reads the
/// file back as tab-separated too.
#[derive(Debug, Default, Clone, Copy)]
pub struct TsvEncoder;

impl Encoder for TsvEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        encode(obj, b'\t')
    }
}

fn encode(obj: &Object, delimiter: u8) -> Result<Vec<u8>> {
    let Value::Array(rows) = obj.data()? else {
        return Err(Error::WouldLoseData(
            "csv: the top level must be a list of rows",
        ));
    };
    let Some(first) = rows.first() else {
        return Ok(Vec::new());
    };
    let Value::Map(first) = first else {
        return Err(NOT_MAPS);
    };
    if first.is_empty() {
        return Err(Error::WouldLoseData("csv: rows have no columns"));
    }
    let mut columns = HashMap::with_capacity(first.len());
    for (at, (key, _)) in first.iter().enumerate() {
        if columns.insert(&**key, at).is_some() {
            return Err(Error::WouldLoseData("csv: duplicate column name"));
        }
    }
    let single = first.len() == 1;
    let mut out = Vec::new();
    write_record(
        &mut out,
        first.iter().map(|(key, _)| &**key),
        delimiter,
        single,
        true,
    );
    let mut cells: Vec<Option<&Value>> = Vec::with_capacity(first.len());
    for row in rows {
        let Value::Map(row) = row else {
            return Err(NOT_MAPS);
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
        // Same length and no key twice: every cell is filled.
        let texts = cells
            .iter()
            .flatten()
            .map(|value| text(value))
            .collect::<Result<Vec<_>>>()?;
        write_record(
            &mut out,
            texts.iter().map(|text| text.as_ref()),
            delimiter,
            single,
            false,
        );
    }
    Ok(out)
}

fn text<'v>(value: &'v Value<'_>) -> Result<Cow<'v, str>> {
    value.to_text().ok_or(Error::WouldLoseData(match value {
        Value::Null => "csv: null",
        Value::Bytes(_) => "csv: binary data",
        _ => "csv: nested values",
    }))
}

fn write_record<'a>(
    out: &mut Vec<u8>,
    fields: impl Iterator<Item = &'a str>,
    delimiter: u8,
    single: bool,
    header: bool,
) {
    for (at, field) in fields.enumerate() {
        if at > 0 {
            out.push(delimiter);
        }
        // In a header, every delimiter detection weighs counts as one.
        let quote = field.bytes().any(|b| {
            b == delimiter
                || matches!(b, b'"' | b'\r' | b'\n')
                || header && matches!(b, b',' | b';' | b'\t')
        }) || field.starts_with(char::is_whitespace)
            || field.ends_with(char::is_whitespace)
            || field.starts_with('\u{feff}')
            || field.is_empty() && single;
        if quote {
            out.push(b'"');
            out.extend_from_slice(field.replace('"', "\"\"").as_bytes());
            out.push(b'"');
        } else {
            out.extend_from_slice(field.as_bytes());
        }
    }
    out.extend_from_slice(b"\r\n");
}
