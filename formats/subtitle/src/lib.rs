#![deny(unsafe_code)]
//! Primateria subtitle crate: SubRip (`.srt`), WebVTT (`.vtt`) and SubStation
//! Alpha (`.ass`, `.ssa`) captions as data, a list of cues, so each converts
//! to the others or to CSV, JSON or a spreadsheet and back.
//!
//! A cue is a map: `start` and `end` as `HH:MM:SS.mmm` text, then `text`,
//! its lines joined by `\n`, tags (`<i>`, `<v Ana>`, `{\an8}`) kept as
//! written. WebVTT's character references (`&amp;`) are read as the
//! characters they stand for, as SRT writes them, and written back. WebVTT cues add `id` and `settings` (`align:start
//! position:10%`), on every cue once any cue has one, `""` where absent, so
//! the list stays a table. SubStation Alpha adds `name`, the speaker, the
//! same way. SRT's cue numbers are not kept: the encoder numbers cues from 1.

mod ass;

pub use ass::{AssDecoder, AssEncoder, AssProbe};

use std::borrow::Cow;

use primateria_core::entities;
use primateria_core::text::{decode_text, decode_text_head, decode_windows_1252, InvalidText};
use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe,
    Result, Value,
};

/// The probes read at most this much of the input.
const HEAD: usize = 4096;

type Owned = Value<'static>;

/// A timestamp in milliseconds from `HH:MM:SS.mmm`, `MM:SS.mmm` (WebVTT),
/// or the same with a comma (SRT); hours may have more than two digits.
fn parse_time(text: &str) -> Option<u64> {
    let (clock, millis) = text.split_once(['.', ','])?;
    if millis.len() != 3 || !millis.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (hours, minutes, seconds) = match clock.split(':').collect::<Vec<_>>()[..] {
        [h, m, s] if h.len() >= 2 => (h, m, s),
        [m, s] => ("0", m, s),
        _ => return None,
    };
    if minutes.len() != 2 || seconds.len() != 2 {
        return None;
    }
    let number = |digits: &str, max: u64| -> Option<u64> {
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok().filter(|n| *n < max)
    };
    let hours = number(hours, 1 << 32)?;
    let (minutes, seconds) = (number(minutes, 60)?, number(seconds, 60)?);
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + number(millis, 1000)?)
}

/// `HH:MM:SS` then `sep` and milliseconds.
fn format_time(millis: u64, sep: char) -> String {
    let (seconds, millis) = (millis / 1000, millis % 1000);
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    format!("{hours:02}:{minutes:02}:{seconds:02}{sep}{millis:03}")
}

/// `start --> end` and what follows the end time, or `None`.
fn timing(line: &str) -> Option<(u64, u64, &str)> {
    let (start, rest) = line.split_once("-->")?;
    let rest = rest.trim_start_matches([' ', '\t']);
    let end_len = rest.find([' ', '\t']).unwrap_or(rest.len());
    let start = parse_time(start.trim_end_matches([' ', '\t']).trim_start())?;
    let end = parse_time(&rest[..end_len])?;
    Some((start, end, rest[end_len..].trim()))
}

/// Blank-line separated blocks of a text with `\r\n`, `\r` or `\n` lines.
fn blocks(text: &str) -> Vec<Vec<&str>> {
    let mut blocks = Vec::new();
    let mut block = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            if !block.is_empty() {
                blocks.push(std::mem::take(&mut block));
            }
        } else {
            block.push(line);
        }
    }
    if !block.is_empty() {
        blocks.push(block);
    }
    blocks
}

#[derive(Default)]
struct Cue {
    id: String,
    start: u64,
    end: u64,
    settings: String,
    name: String,
    text: String,
}

/// The cues as a list of maps, with `id`, `settings` and `name` columns when
/// any cue has one.
fn cues_value(cues: Vec<Cue>, limits: &Limits) -> Result<Owned> {
    let ids = cues.iter().any(|c| !c.id.is_empty());
    let settings = cues.iter().any(|c| !c.settings.is_empty());
    let names = cues.iter().any(|c| !c.name.is_empty());
    let per_cue = 4 + u64::from(ids) + u64::from(settings) + u64::from(names);
    limits.check_data_nodes(1 + cues.len() as u64 * per_cue)?;
    let s = |text: String| Value::String(Cow::Owned(text));
    let list = cues
        .into_iter()
        .map(|cue| {
            let mut map = Vec::with_capacity(6);
            if ids {
                map.push((Cow::Borrowed("id"), s(cue.id)));
            }
            map.push((Cow::Borrowed("start"), s(format_time(cue.start, '.'))));
            map.push((Cow::Borrowed("end"), s(format_time(cue.end, '.'))));
            if settings {
                map.push((Cow::Borrowed("settings"), s(cue.settings)));
            }
            if names {
                map.push((Cow::Borrowed("name"), s(cue.name)));
            }
            map.push((Cow::Borrowed("text"), s(cue.text)));
            Value::Map(map)
        })
        .collect();
    Ok(Value::Array(list))
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SrtProbe;

impl Probe for SrtProbe {
    /// `Certain` when the first non-blank line is a cue number and the next
    /// a `00:00:01,000 --> 00:00:02,000` timing line.
    fn probe(&self, input: &[u8]) -> Confidence {
        let head = &input[..input.len().min(HEAD)];
        let text = match decode_text_head(input, HEAD) {
            Some(text) => text,
            None => Cow::Owned(decode_windows_1252(head)),
        };
        let mut lines = text.lines().map(str::trim).skip_while(|l| l.is_empty());
        let (Some(number), Some(time)) = (lines.next(), lines.next()) else {
            return Confidence::No;
        };
        let numbered = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        if numbered && time.contains(',') && timing(time).is_some() {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

/// Decodes to a list of cues (`start`, `end`, `text`). Text that is not
/// UTF-8 or UTF-16 with a BOM is read as Windows-1252, as most players do
/// with the many subtitles saved in Windows' "ANSI".
///
/// Errors: `Corrupt` for a block without a timing line, or a bad timestamp;
/// core's `check_input_len` and `check_data_nodes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SrtDecoder;

impl Decoder for SrtDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let text = match decode_text(input) {
            Ok(text) => text,
            Err(InvalidText::Utf8) => Cow::Owned(decode_windows_1252(input)),
            Err(InvalidText::Utf16) => return Err(Error::Corrupt("srt: invalid UTF-16")),
        };
        let mut cues = Vec::new();
        for block in blocks(&text) {
            // The cue number is optional in practice; the timing line is not.
            let at = match timing(block[0]) {
                Some(_) => 0,
                None if block.len() > 1 && timing(block[1]).is_some() => 1,
                None => return Err(Error::Corrupt("srt: block without a timing line")),
            };
            // Positions after the end time (`X1:40 X2:600 ...`) are dropped.
            let (start, end, _) = timing(block[at]).expect("checked");
            cues.push(Cue {
                start,
                end,
                text: block[at + 1..].join("\n"),
                ..Cue::default()
            });
        }
        Ok(Object::Data(cues_value(cues, limits)?))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VttProbe;

impl Probe for VttProbe {
    /// `Certain` for text starting with `WEBVTT` and a space, tab or line
    /// break.
    fn probe(&self, input: &[u8]) -> Confidence {
        let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        match input.strip_prefix(b"WEBVTT") {
            Some([] | [b' ' | b'\t' | b'\n' | b'\r', ..]) => Confidence::Certain,
            _ => Confidence::No,
        }
    }
}

/// Decodes to a list of cues (`id` and `settings` when any cue has them,
/// `start`, `end`, `text`). The header's text, `NOTE` comments and `STYLE`
/// and `REGION` blocks are left out.
///
/// Errors: `Corrupt` for text that is not UTF-8 (WebVTT allows nothing
/// else), a missing `WEBVTT` line, a block without a timing line, or a bad
/// timestamp; core's `check_input_len` and `check_data_nodes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct VttDecoder;

impl Decoder for VttDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if VttProbe.probe(input) == Confidence::No {
            return Err(Error::Corrupt("vtt: no WEBVTT line"));
        }
        let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        let text = std::str::from_utf8(input).map_err(|_| Error::Corrupt("vtt: invalid UTF-8"))?;
        let mut cues = Vec::new();
        // The first block is the header.
        for block in blocks(text).into_iter().skip(1) {
            let first = block[0];
            let keyword = |word: &str| {
                first
                    .strip_prefix(word)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
            };
            if keyword("NOTE") || keyword("STYLE") || keyword("REGION") {
                continue;
            }
            let (id, at) = if first.contains("-->") {
                (String::new(), 0)
            } else {
                (first.to_owned(), 1)
            };
            let Some((start, end, settings)) = block.get(at).and_then(|line| timing(line)) else {
                return Err(Error::Corrupt("vtt: block without a timing line"));
            };
            cues.push(Cue {
                id,
                start,
                end,
                settings: settings.to_owned(),
                text: unescape(&block[at + 1..].join("\n")),
                ..Cue::default()
            });
        }
        Ok(Object::Data(cues_value(cues, limits)?))
    }
}

/// A cue from a map, for the encoders: `start`, `end` and `text` are
/// required, `id`, `settings` and `name` optional; any other key is refused.
fn cue_from(value: &Value<'_>, what: &'static str) -> Result<Cue> {
    let Value::Map(entries) = value else {
        return Err(Error::WouldLoseData(what));
    };
    let mut cue = Cue::default();
    let (mut start, mut end, mut text) = (false, false, false);
    for (key, value) in entries {
        let Value::String(value) = value else {
            return Err(Error::WouldLoseData(what));
        };
        let time = || parse_time(value.trim()).ok_or(Error::WouldLoseData(what));
        match key.as_ref() {
            "start" => (cue.start, start) = (time()?, true),
            "end" => (cue.end, end) = (time()?, true),
            "text" => (cue.text, text) = (value.replace("\r\n", "\n"), true),
            "id" => cue.id = value.to_string(),
            "settings" => cue.settings = value.to_string(),
            "name" => cue.name = value.to_string(),
            _ => return Err(Error::WouldLoseData(what)),
        }
    }
    // A blank line would end the cue early.
    let blank_line =
        cue.text.split('\n').any(|line| line.trim().is_empty()) && !cue.text.is_empty();
    if !(start && end && text) || blank_line {
        return Err(Error::WouldLoseData(what));
    }
    Ok(cue)
}

fn cue_list<'v>(object: &'v Object<'_>, what: &'static str) -> Result<&'v [Value<'v>]> {
    match object {
        Object::Data(Value::Array(cues)) => Ok(cues),
        _ => Err(Error::WouldLoseData(what)),
    }
}

/// Encodes a list of cue maps (`start`, `end`, `text`, as decoded; `id`,
/// `settings` and `name` are dropped, as SRT has none of them) as UTF-8 SRT with cues
/// numbered from 1 and `\n` line breaks.
///
/// Errors: `WouldLoseData` for anything but a list of such maps, other
/// keys, a timestamp not `HH:MM:SS.mmm` or `MM:SS.mmm`, or text with a
/// blank line, which would end the cue.
#[derive(Debug, Default, Clone, Copy)]
pub struct SrtEncoder;

impl Encoder for SrtEncoder {
    fn encode(&self, object: &Object<'_>, _options: &EncodeOptions) -> Result<Vec<u8>> {
        const WHAT: &str = "srt: a list of cues with start, end and text";
        let mut out = String::new();
        for (number, cue) in cue_list(object, WHAT)?.iter().enumerate() {
            let cue = cue_from(cue, WHAT)?;
            out.push_str(&format!(
                "{}\n{} --> {}\n",
                number + 1,
                format_time(cue.start, ','),
                format_time(cue.end, ',')
            ));
            if !cue.text.is_empty() {
                out.push_str(&cue.text);
                out.push('\n');
            }
            out.push('\n');
        }
        Ok(out.into_bytes())
    }
}

/// Encodes a list of cue maps (`id`, `settings` and `name` optional, `start`,
/// `end`, `text`, as decoded) as WebVTT, a `name` as the voice of the whole
/// cue (`<v Ana>`).
///
/// Errors: `WouldLoseData` for anything but a list of such maps, other
/// keys, a bad timestamp, text with a blank line or `-->`, or an `id`,
/// `settings` or `name` with a line break or `-->`.
#[derive(Debug, Default, Clone, Copy)]
pub struct VttEncoder;

impl Encoder for VttEncoder {
    fn encode(&self, object: &Object<'_>, _options: &EncodeOptions) -> Result<Vec<u8>> {
        const WHAT: &str = "vtt: a list of cues with start, end and text";
        let mut out = String::from("WEBVTT\n\n");
        for cue in cue_list(object, WHAT)? {
            let cue = cue_from(cue, WHAT)?;
            let bad = |text: &str| text.contains("-->") || text.contains(['\n', '\r']);
            if cue.text.contains("-->")
                || [&cue.id, &cue.settings, &cue.name]
                    .into_iter()
                    .any(|s| bad(s))
            {
                return Err(Error::WouldLoseData(
                    "vtt: `-->` or a line break where WebVTT has none",
                ));
            }
            if !cue.id.is_empty() {
                out.push_str(&cue.id);
                out.push('\n');
            }
            out.push_str(&format_time(cue.start, '.'));
            out.push_str(" --> ");
            out.push_str(&format_time(cue.end, '.'));
            if !cue.settings.is_empty() {
                out.push(' ');
                out.push_str(&cue.settings);
            }
            out.push('\n');
            if !cue.name.is_empty() {
                let name = cue.name.replace('&', "&amp;").replace('>', "&gt;");
                out.push_str(&format!("<v {name}>"));
            }
            if !cue.text.is_empty() || !cue.name.is_empty() {
                escape(&cue.text, &mut out);
                out.push('\n');
            }
            out.push('\n');
        }
        Ok(out.into_bytes())
    }
}

/// WebVTT cue text with its character references replaced.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        match entities::decode(&rest[at..]) {
            Some((decoded, len)) => {
                out.push_str(&decoded);
                rest = &rest[at + len..];
            }
            None => {
                out.push('&');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Cue text for WebVTT: `&` as `&amp;`, and `<` as `&lt;` unless it starts
/// a tag (`<i>`, `</i>`, `<v Ana>`, `<00:01.000>`), which stays markup.
fn escape(text: &str, out: &mut String) {
    for (at, c) in text.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => {
                let rest = &text[at + 1..];
                let name = rest.strip_prefix('/').unwrap_or(rest);
                let tag = name.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && rest
                        .find('>')
                        .is_some_and(|end| !rest[..end].contains(['<', '\n']));
                out.push_str(if tag { "<" } else { "&lt;" });
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{escape, format_time, parse_time, unescape};

    #[test]
    fn references_and_tags() {
        assert_eq!(
            unescape("a &amp; b &lt;i&gt; &nbsp;&#x41; & c &bogus;"),
            "a & b <i> \u{a0}A & c &bogus;"
        );
        let mut out = String::new();
        escape("<i>Tom & Jerry</i> < 3 <v Ana>oi <00:01.000>", &mut out);
        assert_eq!(out, "<i>Tom &amp; Jerry</i> &lt; 3 <v Ana>oi <00:01.000>");
    }

    #[test]
    fn timestamps() {
        assert_eq!(parse_time("01:02:03,004"), Some(3_723_004));
        assert_eq!(parse_time("01:02:03.004"), Some(3_723_004));
        assert_eq!(parse_time("02:03.004"), Some(123_004));
        assert_eq!(parse_time("100:00:00.000"), Some(360_000_000));
        for bad in [
            "1:02:03,004",
            "01:60:00,000",
            "01:02:3,004",
            "01:02:03,04",
            "01:02:03",
            "x",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(format_time(3_723_004, ','), "01:02:03,004");
        assert_eq!(format_time(360_000_000, '.'), "100:00:00.000");
    }
}
