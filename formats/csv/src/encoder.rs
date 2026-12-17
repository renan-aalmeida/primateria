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
    /// "csv: rows have different columns", "csv: null" or
    /// "csv: nested values"; `UnsupportedFeature("csv: unknown value kind")`.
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
    Ok(match value {
        Value::String(text) | Value::DateTime(text) => Cow::Borrowed(text),
        Value::Int(int) => Cow::Owned(int.to_string()),
        Value::Float(float) => Cow::Owned(python_repr(*float)),
        Value::Bool(true) => Cow::Borrowed("true"),
        Value::Bool(false) => Cow::Borrowed("false"),
        Value::Null => return Err(Error::WouldLoseData("csv: null")),
        Value::Array(_) | Value::Map(_) => return Err(Error::WouldLoseData("csv: nested values")),
        Value::Bytes(_) => return Err(Error::WouldLoseData("csv: binary data")),
        _ => return Err(Error::UnsupportedFeature("csv: unknown value kind")),
    })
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

/// Python's `repr(float)`: the shortest round-trip digits, positional for
/// exponents -4..=15 with at least one digit after the point, else
/// `d[.ddd]e±XX`.
fn python_repr(float: f64) -> String {
    if float.is_nan() {
        return "nan".into();
    }
    if float.is_infinite() {
        return if float > 0.0 { "inf" } else { "-inf" }.into();
    }
    // `{:e}` gives the shortest round-trip digits: `-1.25e-7`, `1e16`, `0e0`.
    let scientific = format!("{float:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(mantissa) => ("-", mantissa),
        None => ("", mantissa),
    };
    let digits = mantissa.replace('.', "");
    match usize::try_from(exponent) {
        Ok(point) if point < 16 => {
            let point = point + 1;
            if digits.len() <= point {
                format!("{sign}{digits}{}.0", "0".repeat(point - digits.len()))
            } else {
                format!("{sign}{}.{}", &digits[..point], &digits[point..])
            }
        }
        Err(_) if exponent >= -4 => {
            let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
            format!("{sign}0.{zeros}{digits}")
        }
        _ => {
            let (lead, rest) = digits.split_at(1.min(digits.len()));
            let point = if rest.is_empty() { "" } else { "." };
            let exp_sign = if exponent < 0 { '-' } else { '+' };
            format!(
                "{sign}{lead}{point}{rest}e{exp_sign}{:02}",
                exponent.unsigned_abs()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_match_python_repr() {
        // Python 3.13's repr() of the same values.
        let cases = [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (-1.5, "-1.5"),
            (0.1, "0.1"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (-2.5e15, "-2500000000000000.0"),
            (123456789012345680.0, "1.2345678901234568e+17"),
            (1e-4, "0.0001"),
            (1e-5, "1e-05"),
            (0.00012345, "0.00012345"),
            (1.5e-7, "1.5e-07"),
            (2.5e-5, "2.5e-05"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (9007199254740992.0, "9007199254740992.0"),
            (100.0, "100.0"),
            (1e22, "1e+22"),
            (1e100, "1e+100"),
            (std::f64::consts::PI, "3.141592653589793"),
            (1234.5678, "1234.5678"),
            (0.3, "0.3"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ];
        for (float, repr) in cases {
            assert_eq!(python_repr(float), repr, "{float:e}");
        }
    }
}
