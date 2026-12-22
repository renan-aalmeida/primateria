//! JSON Lines (<https://jsonlines.org>), also called NDJSON: one JSON value
//! per line, read as a `Value::Array` of the lines' values.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Object, Probe, Result,
};

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

use crate::decoder::{text, Parser};
use crate::encoder::{write_value, Style};
use crate::JsonProbe;

/// Decodes JSON Lines into a `Value::Array`, one item per line.
///
/// Lines end in `\n`; a `\r` before it is whitespace. Lines holding only
/// whitespace are skipped, so a final newline, or none, gives the same array.
/// Each line is one JSON value, read by the JSON decoder's rules, and its
/// errors are the JSON decoder's; a value that does not fit on its line is
/// `Corrupt`. The input is UTF-8, or UTF-16 with a BOM, as for JSON. Limits:
/// the array counts as one node and one level of depth.
#[derive(Debug, Default, Clone, Copy)]
pub struct JsonlDecoder;

impl Decoder for JsonlDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        let text = text(input, limits)?;
        limits.check_data_nodes(1)?;
        limits.check_data_depth(1)?;
        let mut nodes = 1;
        let mut items = Vec::new();
        for line in text.split('\n') {
            let mut parser = Parser {
                text: line,
                pos: 0,
                limits,
                nodes,
                depth: 1,
                json5: false,
            };
            parser.skip_whitespace();
            if parser.pos == line.len() {
                continue;
            }
            items.push(parser.value()?);
            parser.skip_whitespace();
            if parser.pos < line.len() {
                return Err(Error::Corrupt("jsonl: more than one value on a line"));
            }
            nodes = parser.nodes;
        }
        Ok(Object::Data(Value::Array(items)))
    }
}

/// Writes each item of a top-level array as one line of JSON, as Python's
/// `json.dumps(item, ensure_ascii=False)` writes it, each followed by `\n`.
/// An empty array is an empty file.
///
/// `WouldLoseData("jsonl: the top level must be a list")` for anything but an
/// array, which would come back as a list; the JSON encoder's errors for the
/// items.
#[derive(Debug, Default, Clone, Copy)]
pub struct JsonlEncoder;

impl Encoder for JsonlEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let primateria_core::Value::Array(items) = obj.data()? else {
            return Err(Error::WouldLoseData("jsonl: the top level must be a list"));
        };
        let mut out = String::new();
        for item in items {
            write_value(&mut out, item, 0, Style::Line)?;
            out.push('\n');
        }
        Ok(out.into_bytes())
    }
}

/// Answers as `JsonProbe` does. JSON Lines has no marker of its own, and its
/// first line is JSON, so JSON, registered first, wins without a hint: name
/// the source (`.jsonl`, `--from jsonl`) to read JSON Lines.
#[derive(Debug, Default, Clone, Copy)]
pub struct JsonlProbe;

impl Probe for JsonlProbe {
    fn probe(&self, input: &[u8]) -> Confidence {
        JsonProbe.probe(input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::Limits;

    fn decode_with(input: &[u8], limits: &Limits) -> Result<Value> {
        match JsonlDecoder.decode(input, &DecodeContext::new(limits))? {
            Object::Data(value) => Ok(value.into_owned()),
            other => panic!("{other:?}"),
        }
    }

    fn decode(input: &[u8]) -> Result<Value> {
        decode_with(input, &Limits::default())
    }

    fn encode(value: Value) -> Result<String> {
        let bytes = JsonlEncoder.encode(&Object::Data(value), &EncodeOptions::default())?;
        Ok(String::from_utf8(bytes).unwrap())
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Map(
            entries
                .iter()
                .map(|(key, value)| (key.to_string().into(), value.clone()))
                .collect(),
        )
    }

    #[test]
    fn one_value_per_line() {
        let expected = Value::Array(vec![
            map(&[("a", Value::Int(1)), ("b", Value::Array(vec![]))]),
            Value::String("x".into()),
            Value::Null,
            Value::Array(vec![Value::Float(1.5), Value::Bool(true)]),
        ]);
        let input = "{\"a\": 1, \"b\": []}\n\"x\"\r\n\n  \t\nnull\n[1.5,true]";
        assert_eq!(decode(input.as_bytes()).unwrap(), expected);
        assert_eq!(decode(b"").unwrap(), Value::Array(vec![]));
        assert_eq!(decode(b"\n\r\n").unwrap(), Value::Array(vec![]));
    }

    #[test]
    fn a_value_must_fit_its_line() {
        assert!(matches!(
            decode(b"{\"a\":\n1}"),
            Err(Error::Corrupt("json: unexpected end of input"))
        ));
        assert!(matches!(
            decode(b"1 2\n"),
            Err(Error::Corrupt("jsonl: more than one value on a line"))
        ));
        assert!(matches!(
            decode(b"{}\n{\"a\": tru}\n"),
            Err(Error::Corrupt(_))
        ));
    }

    #[test]
    fn encodes_like_python_json_dumps_per_line() {
        let value = Value::Array(vec![
            map(&[
                ("nome", Value::String("João".into())),
                ("n", Value::Array(vec![Value::Int(1), Value::Float(2.0)])),
                ("vazio", map(&[])),
            ]),
            Value::String("a\"b".into()),
            Value::Null,
        ]);
        let out = encode(value.clone()).unwrap();
        assert_eq!(
            out,
            "{\"nome\": \"João\", \"n\": [1, 2.0], \"vazio\": {}}\n\"a\\\"b\"\nnull\n"
        );
        assert_eq!(decode(out.as_bytes()).unwrap(), value);
        assert_eq!(encode(Value::Array(vec![])).unwrap(), "");
    }

    #[test]
    fn only_a_list_can_be_written() {
        for value in [map(&[]), Value::Int(1), Value::Null] {
            assert!(matches!(
                encode(value),
                Err(Error::WouldLoseData("jsonl: the top level must be a list"))
            ));
        }
    }

    #[test]
    fn the_array_counts_against_the_limits() {
        let shallow = Limits {
            max_data_depth: 1,
            ..Limits::default()
        };
        assert!(decode_with(b"1\n2\n", &shallow).is_ok());
        assert!(matches!(
            decode_with(b"[1]\n", &shallow),
            Err(Error::LimitExceeded(_))
        ));
        let few = Limits {
            max_data_nodes: 3,
            ..Limits::default()
        };
        assert!(decode_with(b"1\n2\n", &few).is_ok());
        assert!(matches!(
            decode_with(b"1\n2\n3\n", &few),
            Err(Error::LimitExceeded(_))
        ));
    }
}
