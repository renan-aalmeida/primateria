//! XML property list encoder, laid out as `plistlib.dumps` writes it: a tab per
//! level of nesting.

use primateria_core::{datetime, EncodeOptions, Encoder, Error, Object, Result, Value};

use crate::base64;

const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n";

#[derive(Debug, Default, Clone, Copy)]
pub struct PlistEncoder;

impl Encoder for PlistEncoder {
    /// Writes an XML property list. A `DateTime` with a time zone and whole
    /// seconds is a `<date>` in UTC, any other a `<string>`; `Bytes` is
    /// `<data>` in base64; a non-finite float is `nan`, `+infinity` or
    /// `-infinity`, as CoreFoundation writes them.
    ///
    /// `ClassMismatch` for a non-data `Object`; `WouldLoseData("plist: null")`;
    /// `WouldLoseData("plist: control character in text")` for a character
    /// XML 1.0 cannot hold; `UnsupportedFeature("plist: unknown value kind")`
    /// for a `Value` variant added to core after this crate.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = String::from(HEADER);
        write(&mut out, obj.data()?, 0)?;
        out.push_str("</plist>\n");
        Ok(out.into_bytes())
    }
}

fn write(out: &mut String, value: &Value<'_>, level: usize) -> Result<()> {
    let indent = "\t".repeat(level);
    out.push_str(&indent);
    match value {
        Value::Null => return Err(Error::WouldLoseData("plist: null")),
        Value::Bool(true) => out.push_str("<true/>"),
        Value::Bool(false) => out.push_str("<false/>"),
        Value::Int(int) => out.push_str(&format!("<integer>{int}</integer>")),
        Value::Float(float) => {
            let text = if float.is_nan() {
                "nan".to_owned()
            } else if float.is_infinite() {
                if *float > 0.0 {
                    "+infinity"
                } else {
                    "-infinity"
                }
                .to_owned()
            } else {
                format!("{float:?}")
            };
            out.push_str(&format!("<real>{text}</real>"));
        }
        Value::DateTime(text) => match datetime::to_millis(text).filter(|ms| ms % 1000 == 0) {
            Some(millis) => {
                let utc = datetime::from_millis(millis).ok_or(Error::WouldLoseData(
                    "plist: date outside years 0000 to 9999",
                ))?;
                out.push_str(&format!("<date>{utc}</date>"));
            }
            None => tagged(out, "string", text)?,
        },
        Value::String(text) => tagged(out, "string", text)?,
        Value::Bytes(bytes) => out.push_str(&format!("<data>{}</data>", base64::encode(bytes))),
        Value::Array(items) if items.is_empty() => out.push_str("<array/>"),
        Value::Array(items) => {
            out.push_str("<array>\n");
            for item in items {
                write(out, item, level + 1)?;
            }
            out.push_str(&indent);
            out.push_str("</array>");
        }
        Value::Map(entries) if entries.is_empty() => out.push_str("<dict/>"),
        Value::Map(entries) => {
            out.push_str("<dict>\n");
            for (key, item) in entries {
                out.push_str(&indent);
                out.push('\t');
                tagged(out, "key", key)?;
                out.push('\n');
                write(out, item, level + 1)?;
            }
            out.push_str(&indent);
            out.push_str("</dict>");
        }
        _ => return Err(Error::UnsupportedFeature("plist: unknown value kind")),
    }
    out.push('\n');
    Ok(())
}

/// `<tag>text</tag>`, with `&`, `<` and `>` escaped.
fn tagged(out: &mut String, tag: &str, text: &str) -> Result<()> {
    out.push('<');
    out.push_str(tag);
    out.push('>');
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' => out.push(c),
            // An XML parser would turn a raw CR into a line feed.
            '\r' => out.push_str("&#13;"),
            c if c < ' ' || c == '\u{FFFE}' || c == '\u{FFFF}' => {
                return Err(Error::WouldLoseData("plist: control character in text"))
            }
            c => out.push(c),
        }
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
    Ok(())
}
