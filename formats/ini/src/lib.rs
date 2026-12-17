#![deny(unsafe_code)]
//! Primateria INI crate: configuration files as Python's `configparser`,
//! Windows' profile functions and most tools read them, `[section]` headers
//! over `key = value` lines, decoded to a map of sections.
//!
//! INI has no types, so every value is text, as in CSV; a key with no `=`
//! (`skip-networking` in a MySQL option file) is null. Keys before the first
//! section stay at the top level. Lines starting with `;` or `#` are
//! comments; a `;` or `#` later in a line is part of the value, as in
//! `configparser`. Values are not unquoted. An indented line continues the
//! value above it, joined with a newline.

use primateria_core::text::{decode_text, decode_text_head, InvalidText};
use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Object, Probe, Result, Value,
};

/// The probe reads at most this much of the input.
const HEAD: usize = 64 * 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct IniProbe;

impl Probe for IniProbe {
    /// `Weak` when the first line that is neither blank nor a comment is a
    /// `[section]` header or `key = value`. TOML looks the same and is
    /// registered first, so an `.ini` file name or `--from ini` decides.
    fn probe(&self, input: &[u8]) -> Confidence {
        let Some(text) = decode_text_head(input, HEAD) else {
            return Confidence::No;
        };
        if text.contains('\0') {
            return Confidence::No;
        }
        let first = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with([';', '#']));
        match first {
            Some(line) if line.starts_with('[') && line.ends_with(']') && line.len() > 2 => {
                Confidence::Weak
            }
            Some(line)
                if line
                    .find('=')
                    .is_some_and(|at| at > 0 && !line.starts_with('[')) =>
            {
                Confidence::Weak
            }
            _ => Confidence::No,
        }
    }
}

/// Decodes to a map: top-level keys first, then one map per section, in file
/// order, each value text, or null for a key without `=` or `:`.
///
/// Errors: `Corrupt` for invalid UTF-8 or UTF-16, a `[` line without its
/// `]` or with text after it, a line with no key, an indented line with nothing above it to
/// continue, or a key twice in one section (a section named twice is
/// merged, as Windows does); core's `check_input_len` and `check_data_nodes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct IniDecoder;

impl Decoder for IniDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let text = decode_text(input).map_err(|bad| {
            Error::Corrupt(match bad {
                InvalidText::Utf8 => "ini: invalid UTF-8",
                InvalidText::Utf16 => "ini: invalid UTF-16",
            })
        })?;
        let mut top: Vec<(String, Value<'static>)> = Vec::new();
        let mut sections: Vec<(String, Vec<(String, Value<'static>)>)> = Vec::new();
        // The section keys go to: `None` before the first header.
        let mut current: Option<usize> = None;
        // The last key's value can take continuation lines.
        let mut can_continue = false;
        let mut nodes = 1u64;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with([';', '#']) {
                // A blank line or comment ends a multi-line value.
                can_continue = false;
                continue;
            }
            let entries = match current {
                Some(at) => &mut sections[at].1,
                None => &mut top,
            };
            if line.starts_with([' ', '\t']) {
                let Some((_, Value::String(value))) = entries.last_mut().filter(|_| can_continue)
                else {
                    return Err(Error::Corrupt("ini: indented line continues nothing"));
                };
                let value = value.to_mut();
                value.push('\n');
                value.push_str(trimmed);
                continue;
            }
            if let Some(header) = trimmed.strip_prefix('[') {
                // `[name] ; comment` is allowed, as in configparser.
                let close = header
                    .rfind(']')
                    .ok_or(Error::Corrupt("ini: section header without `]`"))?;
                let rest = header[close + 1..].trim_start();
                if !rest.is_empty() && !rest.starts_with([';', '#']) {
                    return Err(Error::Corrupt("ini: text after a section header"));
                }
                let name = header[..close].trim();
                current = Some(match sections.iter().position(|(n, _)| n == name) {
                    Some(at) => at,
                    None => {
                        sections.push((name.to_owned(), Vec::new()));
                        sections.len() - 1
                    }
                });
                can_continue = false;
                nodes += 1;
                limits.check_data_nodes(nodes)?;
                continue;
            }
            let (key, value) = match trimmed.find(['=', ':']) {
                Some(at) => (
                    trimmed[..at].trim_end(),
                    Value::String(trimmed[at + 1..].trim_start().to_owned().into()),
                ),
                None => (trimmed, Value::Null),
            };
            if key.is_empty() {
                return Err(Error::Corrupt("ini: a line with no key"));
            }
            if entries.iter().any(|(k, _)| k == key) {
                return Err(Error::Corrupt("ini: a key twice in one section"));
            }
            can_continue = matches!(value, Value::String(_));
            entries.push((key.to_owned(), value));
            nodes += 1;
            limits.check_data_nodes(nodes)?;
        }
        let map = top
            .into_iter()
            .map(|(k, v)| (k.into(), v))
            .chain(sections.into_iter().map(|(name, entries)| {
                let entries = entries.into_iter().map(|(k, v)| (k.into(), v)).collect();
                (name.into(), Value::Map(entries))
            }))
            .collect();
        Ok(Object::Data(Value::Map(map)))
    }
}

/// Writes a map: its scalar entries as top-level keys first, then each map
/// entry as a `[section]` of scalar keys. Numbers, booleans and date-times
/// are written as their text, which reads back as text; null as a key
/// without `=`; a multi-line value as indented continuation lines.
///
/// Errors: `WouldLoseData` for a top level that is not a map, a list or
/// bytes anywhere, a map inside a section, or a key, section name or value
/// that would read back differently (a key with `=`, `:`, a newline, or
/// leading `[`, `;` or `#`; a value or line of one with spaces at either
/// end, or a blank line).
#[derive(Debug, Default, Clone, Copy)]
pub struct IniEncoder;

impl Encoder for IniEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let Value::Map(map) = obj.data()? else {
            return Err(Error::WouldLoseData("ini: the top level must be a map"));
        };
        let mut out = String::new();
        for (key, value) in map {
            if !matches!(value, Value::Map(_)) {
                entry(&mut out, key, value)?;
            }
        }
        for (name, value) in map {
            let Value::Map(entries) = value else { continue };
            if name.contains([']', '\n', '\r']) || name.trim() != &**name || name.is_empty() {
                return Err(Error::WouldLoseData("ini: a section name INI cannot hold"));
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(name);
            out.push_str("]\n");
            for (key, value) in entries {
                if matches!(value, Value::Map(_)) {
                    return Err(Error::WouldLoseData("ini: a map inside a section"));
                }
                entry(&mut out, key, value)?;
            }
        }
        Ok(out.into_bytes())
    }
}

fn entry(out: &mut String, key: &str, value: &Value<'_>) -> Result<()> {
    let bad_key = key.is_empty()
        || key.trim() != key
        || key.contains(['=', ':', '\n', '\r'])
        || key.starts_with(['[', ';', '#']);
    if bad_key {
        return Err(Error::WouldLoseData("ini: a key INI cannot hold"));
    }
    out.push_str(key);
    let text = match value {
        Value::Null => {
            out.push('\n');
            return Ok(());
        }
        Value::String(s) | Value::DateTime(s) => s.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        _ => {
            return Err(Error::WouldLoseData(
                "ini: lists and bytes have no INI form",
            ))
        }
    };
    let lines: Vec<&str> = text.split('\n').collect();
    // Each line is trimmed on reading, and a blank one ends the value.
    let changes = |line: &str| line.trim() != line || line.contains('\r');
    if lines.iter().any(|line| changes(line)) || lines.iter().skip(1).any(|line| line.is_empty()) {
        return Err(Error::WouldLoseData(
            "ini: a value with spaces at an end or a blank line",
        ));
    }
    out.push_str(" =");
    for (i, line) in lines.iter().enumerate() {
        out.push_str(if i == 0 { " " } else { "\n\t" });
        out.push_str(line);
    }
    // `key =` reads back as an empty value either way.
    if text.is_empty() {
        out.pop();
    }
    out.push('\n');
    Ok(())
}
