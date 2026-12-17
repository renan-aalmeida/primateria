use std::borrow::Cow;
use std::collections::HashSet;

use primateria_core::text::{decode_text_or_windows_1252, InvalidText};
use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use crate::reader::{detect, Reader};

/// Decodes RFC 4180 CSV, with the delimiter detected from the header line,
/// into a `Value::Array` of `Value::Map`s: keys in header order, every value
/// a `Value::String`, with no type guessing.
///
/// Input is UTF-8, or UTF-16 with a byte order mark (Excel's "Unicode
/// text"); a UTF-8 BOM is skipped, fully empty lines are skipped, and the final
/// line break is optional. An empty input, or a header with no data rows, is an
/// empty `Array`.
///
/// Limits: `check_input_len`; `check_data_nodes` counts the array, each header
/// name, each row map and each field, before the field is kept;
/// `check_data_depth(2)` once there is a row. The column names, copied into
/// every row, may total at most `max_input_bytes`, else
/// `LimitExceeded("csv: repeated column names")`: a long header over many
/// short rows would otherwise need far more memory than the node count shows.
///
/// Text that is neither UTF-8 nor UTF-16 with a BOM is read as Windows-1252,
/// as Excel writes "CSV" in a Western locale.
///
/// Errors, besides the limits: `Corrupt("csv: invalid UTF-8")` for UTF-8
/// that breaks after an accented character, or `Corrupt("csv: invalid UTF-16")`;
/// `Corrupt("csv: duplicate column name")`;
/// `Corrupt("csv: row has the wrong number of fields")`; and the reader's
/// `Corrupt("csv: quote inside an unquoted field")`,
/// `Corrupt("csv: unterminated quoted field")` and
/// `Corrupt("csv: text after a closing quote")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CsvDecoder;

impl Decoder for CsvDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        decode(input, ctx, None)
    }
}

/// Decodes tab-separated values exactly as [`CsvDecoder`] decodes CSV, with
/// the delimiter fixed to tab: a field may be quoted, as Excel's "Text (Tab
/// delimited)" export quotes it. Same limits and errors, with `csv:` messages.
#[derive(Debug, Default, Clone, Copy)]
pub struct TsvDecoder;

impl Decoder for TsvDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        decode(input, ctx, Some(b'\t'))
    }
}

/// `delimiter` is detected from the header when `None`.
fn decode<'a>(
    input: &'a [u8],
    ctx: &DecodeContext<'_>,
    delimiter: Option<u8>,
) -> Result<Object<'a>> {
    let limits = ctx.limits();
    limits.check_input_len(input.len())?;
    let text = decode_text_or_windows_1252(input).map_err(|bad| {
        Error::Corrupt(match bad {
            InvalidText::Utf8 => "csv: invalid UTF-8",
            InvalidText::Utf16 => "csv: invalid UTF-16",
        })
    })?;
    // Fields borrow from the input; UTF-16 text was converted, so copy it out.
    let value = match text {
        Cow::Borrowed(text) => rows(text, limits, delimiter)?,
        Cow::Owned(text) => rows(&text, limits, delimiter)?.into_owned(),
    };
    Ok(Object::Data(value))
}

/// The records of `text` as a `Value::Array` of maps whose keys and fields
/// borrow from `text`.
fn rows<'t>(text: &'t str, limits: &Limits, delimiter: Option<u8>) -> Result<Value<'t>> {
    let mut reader = Reader::new(text, delimiter.unwrap_or_else(|| detect(text).0));
    let mut nodes = 0u64;
    let mut add_node = || {
        nodes += 1;
        limits.check_data_nodes(nodes)
    };
    add_node()?;
    let mut header = Vec::new();
    if !reader.next_record(&mut header, &mut add_node)? {
        return Ok(Value::Array(Vec::new()));
    }
    let mut seen = HashSet::with_capacity(header.len());
    if !header.iter().all(|name| seen.insert(name.as_ref())) {
        return Err(Error::Corrupt("csv: duplicate column name"));
    }
    let keys = header;
    let key_bytes: usize = keys.iter().map(|key| key.len()).sum();

    let mut rows = Vec::new();
    let mut copied = 0usize;
    let mut fields = Vec::with_capacity(keys.len());
    while reader.next_record(&mut fields, &mut add_node)? {
        if fields.len() != keys.len() {
            return Err(Error::Corrupt("csv: row has the wrong number of fields"));
        }
        if rows.is_empty() {
            limits.check_data_depth(2)?;
        }
        add_node()?;
        copied = copied.saturating_add(key_bytes);
        if copied > limits.max_input_bytes {
            return Err(Error::LimitExceeded("csv: repeated column names"));
        }
        let row = keys
            .iter()
            .cloned()
            .zip(fields.drain(..).map(Value::String))
            .collect();
        rows.push(Value::Map(row));
    }
    Ok(Value::Array(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(input: &[u8]) -> Value<'_> {
        match CsvDecoder.decode(input, &DecodeContext::new(&Limits::default())) {
            Ok(Object::Data(value)) => value,
            other => panic!("{other:?}"),
        }
    }

    /// (key, field, borrowed key, borrowed field) of the first row's entries.
    fn first_row(value: &Value<'_>) -> Vec<(String, String, bool, bool)> {
        let Value::Array(rows) = value else {
            panic!("{value:?}")
        };
        let Value::Map(row) = &rows[0] else {
            panic!("{value:?}")
        };
        row.iter()
            .map(|(key, field)| {
                let Value::String(field) = field else {
                    panic!("{field:?}")
                };
                let borrowed = |text: &Cow<'_, str>| matches!(text, Cow::Borrowed(_));
                (
                    key.to_string(),
                    field.to_string(),
                    borrowed(key),
                    borrowed(field),
                )
            })
            .collect()
    }

    #[test]
    fn fields_borrow_from_the_input_unless_unescaped() {
        let value = decode(b"a,\"b\"\"c\"\n1,\"x\"\"y\"\n");
        assert_eq!(
            first_row(&value),
            [
                ("a".into(), "1".into(), true, true),
                ("b\"c".into(), "x\"y".into(), false, false),
            ]
        );
    }

    #[test]
    fn utf16_input_gives_the_same_values_owned() {
        let mut input = vec![0xFF, 0xFE];
        input.extend("a,b\n1,2\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(
            first_row(&decode(&input)),
            [
                ("a".into(), "1".into(), false, false),
                ("b".into(), "2".into(), false, false),
            ]
        );
    }
}
