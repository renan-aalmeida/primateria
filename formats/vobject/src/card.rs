//! vCard.

use std::collections::HashMap;

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Object, Probe, Result,
};

use crate::line::{self, add, escape, property, unescape, write_line, Row};

const BAD: &str = "vcard: malformed line";
const WHAT: &str = "vcard: a list of contacts whose columns are vCard properties (FN, TEL, EMAIL)";

/// Properties that hold one text, whose escapes are undone.
const TEXT: [&str; 10] = [
    "FN",
    "NOTE",
    "TITLE",
    "ROLE",
    "LABEL",
    "MAILER",
    "PRODID",
    "SORT-STRING",
    "UID",
    "X-ABLABEL",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct VcfProbe;

impl Probe for VcfProbe {
    /// `Certain` for text that starts with `BEGIN:VCARD`.
    fn probe(&self, input: &[u8]) -> Confidence {
        line::probe(input, "VCARD")
    }
}

/// Decodes to a list of contacts, one map per `VCARD`.
///
/// Version 2.1 is read as 3.0 writes it: quoted-printable text as text and
/// `TEL;CELL` as `TEL;TYPE=CELL`. A photo stays base64 text. A file that is
/// not UTF-8 is read as Windows-1252.
///
/// Errors: `Corrupt` for a line without a name and `:`, or a `VCARD` that
/// does not begin or end; `UnsupportedFeature` for a contact inside another
/// and for a quoted-printable charset other than UTF-8 and Windows-1252;
/// core's `check_input_len` and `check_data_nodes`; `LimitExceeded("vobject:
/// repeated names")` when the names, copied into every contact, total over
/// `max_input_bytes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct VcfDecoder;

impl Decoder for VcfDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut rows: Vec<Row> = Vec::new();
        let mut open: Option<(Row, HashMap<String, usize>)> = None;
        for mut line in line::lines(input, BAD)? {
            let card = line.value.trim().eq_ignore_ascii_case("VCARD");
            match (&*line.name, &mut open) {
                ("BEGIN", None) if card => open = Some(Default::default()),
                ("BEGIN", Some(_)) => {
                    return Err(Error::UnsupportedFeature("vcard: contact inside a contact"));
                }
                ("END", Some(_)) if card => rows.push(open.take().expect("open").0),
                (_, Some((row, counts))) => {
                    if line.name == "VERSION" && line.value.trim() == "2.1" {
                        line.value = "3.0".to_owned();
                    }
                    if line.param("ENCODING").as_deref() == Some("BASE64") {
                        line.drop_param("ENCODING");
                        line.params.insert_str(0, ";ENCODING=b");
                    }
                    let text = TEXT.contains(&&*line.name);
                    let value = if text {
                        unescape(&line.value)
                    } else {
                        line.value.clone()
                    };
                    add(row, counts, line.key(), value);
                }
                (_, None) => return Err(Error::Corrupt("vcard: no BEGIN:VCARD")),
            }
        }
        if open.is_some() || rows.is_empty() {
            return Err(Error::Corrupt("vcard: no END:VCARD"));
        }
        line::table(rows, limits)
    }
}

/// Encodes a list of maps whose keys are vCard properties, as decoded, in any
/// case (`fn`, `Tel;type=cell`), one `VCARD` each. Only `FN`, the name to
/// show, is required. Without a `VERSION` the contact is version 3.0, which
/// also requires `N`: when there is none, `FN` goes there whole.
///
/// Errors: `WouldLoseData` for anything but a list of such maps, a key that is
/// not a property, a contact without `FN`, or a line break in a value that is
/// not one text.
#[derive(Debug, Default, Clone, Copy)]
pub struct VcfEncoder;

impl Encoder for VcfEncoder {
    fn encode(&self, object: &Object<'_>, _options: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = String::new();
        for row in line::rows(object, WHAT)? {
            let mut lines = Vec::with_capacity(row.len());
            for (key, value) in row {
                let mut line = property(&key).ok_or(Error::WouldLoseData(WHAT))?;
                if matches!(&*line.name, "BEGIN" | "END") {
                    return Err(Error::WouldLoseData(WHAT));
                }
                line.value = if TEXT.contains(&&*line.name) {
                    escape(&value)
                } else if value.contains(['\n', '\r']) {
                    return Err(Error::WouldLoseData("vcard: line break outside a text"));
                } else {
                    value
                };
                lines.push(line);
            }
            let has = |name: &str| lines.iter().find(|line| line.name == name);
            let shown = has("FN").ok_or(Error::WouldLoseData("vcard: contact without FN"))?;
            out.push_str("BEGIN:VCARD\r\n");
            // The version comes first; version 4.0 insists on it.
            let version = has("VERSION").map_or("3.0", |line| line.value.trim());
            write_line(&mut out, &format!("VERSION:{version}"));
            if has("N").is_none() && version == "3.0" {
                write_line(&mut out, &format!("N:{};;;;", shown.value));
            }
            for line in lines.iter().filter(|line| line.name != "VERSION") {
                write_line(&mut out, &format!("{}:{}", line.key(), line.value));
            }
            out.push_str("END:VCARD\r\n");
        }
        Ok(out.into_bytes())
    }
}
