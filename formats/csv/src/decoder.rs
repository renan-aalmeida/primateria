use std::collections::HashSet;

use midas_core::text::{decode_text, InvalidText};
use midas_core::{DecodeContext, Decoder, Error, Object, Result, Value};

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
/// Errors, besides the limits: `Corrupt("csv: invalid UTF-8")` or
/// `Corrupt("csv: invalid UTF-16")`;
/// `Corrupt("csv: duplicate column name")`;
/// `Corrupt("csv: row has the wrong number of fields")`; and the reader's
/// `Corrupt("csv: quote inside an unquoted field")`,
/// `Corrupt("csv: unterminated quoted field")` and
/// `Corrupt("csv: text after a closing quote")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CsvDecoder;

impl Decoder for CsvDecoder {
    fn decode(&self, input: &[u8], ctx: &DecodeContext<'_>) -> Result<Object> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let text = decode_text(input).map_err(|bad| {
            Error::Corrupt(match bad {
                InvalidText::Utf8 => "csv: invalid UTF-8",
                InvalidText::Utf16 => "csv: invalid UTF-16",
            })
        })?;
        let text = &*text;
        let mut reader = Reader::new(text, detect(text).0);

        let mut nodes = 0u64;
        let mut add_node = || {
            nodes += 1;
            limits.check_data_nodes(nodes)
        };
        add_node()?;
        let mut header = Vec::new();
        if !reader.next_record(&mut header, &mut add_node)? {
            return Ok(Object::Data(Value::Array(Vec::new())));
        }
        let mut seen = HashSet::with_capacity(header.len());
        if !header.iter().all(|name| seen.insert(name.as_ref())) {
            return Err(Error::Corrupt("csv: duplicate column name"));
        }
        let keys: Vec<String> = header.into_iter().map(|name| name.into_owned()).collect();
        let key_bytes: usize = keys.iter().map(String::len).sum();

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
                .zip(
                    fields
                        .drain(..)
                        .map(|field| Value::String(field.into_owned())),
                )
                .collect();
            rows.push(Value::Map(row));
        }
        Ok(Object::Data(Value::Array(rows)))
    }
}
