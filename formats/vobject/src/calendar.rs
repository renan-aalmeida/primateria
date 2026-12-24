//! iCalendar.

use std::collections::HashMap;

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Object, Probe, Result,
};

use crate::line::{self, add, escape, property, unescape, write_line, Line, Row};

const BAD: &str = "ics: malformed line";
const WHAT: &str =
    "ics: a list of events whose columns are iCalendar properties (DTSTART, DTEND, SUMMARY)";

/// Properties that hold one text, whose escapes are undone.
const TEXT: [&str; 7] = [
    "SUMMARY",
    "DESCRIPTION",
    "LOCATION",
    "COMMENT",
    "CONTACT",
    "UID",
    "RELATED-TO",
];
/// Properties that hold one date, or a date and time.
const DATES: [&str; 8] = [
    "DTSTART",
    "DTEND",
    "DUE",
    "DTSTAMP",
    "CREATED",
    "COMPLETED",
    "LAST-MODIFIED",
    "RECURRENCE-ID",
];
/// The entries of a calendar; the key that says which one a row is.
const KINDS: [&str; 4] = ["VEVENT", "VTODO", "VJOURNAL", "VFREEBUSY"];
const KIND: &str = "type";

#[derive(Debug, Default, Clone, Copy)]
pub struct IcsProbe;

impl Probe for IcsProbe {
    /// `Certain` for text that starts with `BEGIN:VCALENDAR`.
    fn probe(&self, input: &[u8]) -> Confidence {
        line::probe(input, "VCALENDAR")
    }
}

/// Decodes to a list of events, one map per `VEVENT`. Tasks (`VTODO`),
/// journal entries and busy times are entries too, and then every map has a
/// `type` that says which it is.
///
/// A date is `2026-12-22` and a date with a time `2026-12-22T10:00:00`, `Z`
/// after it when it is UTC. A reminder (`VALARM`) is one value, its lines as
/// the file has them. The calendar's own properties, its name among them, and
/// its `VTIMEZONE` rules are left out: a time keeps the name of its zone in
/// its key.
///
/// Errors: `Corrupt` for a line without a name and `:`, or a part that does
/// not begin or end; core's `check_input_len` and `check_data_nodes`;
/// `LimitExceeded("vobject: repeated names")` when the names, copied into every
/// entry, total over `max_input_bytes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct IcsDecoder;

impl Decoder for IcsDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut rows: Vec<(&str, Row)> = Vec::new();
        let mut counts = HashMap::new();
        let mut open: Vec<String> = Vec::new();
        // The lines of the reminder being read.
        let mut inner: Vec<String> = Vec::new();
        let mut found = false;
        for mut line in line::lines(input, BAD)? {
            let part = line.value.trim().to_ascii_uppercase();
            // Inside a calendar and one of its entries?
            let kind = open
                .get(1)
                .and_then(|kind| KINDS.iter().find(|k| *k == kind));
            match &*line.name {
                "BEGIN" => {
                    if open.is_empty() && part != "VCALENDAR" {
                        return Err(Error::Corrupt("ics: no BEGIN:VCALENDAR"));
                    }
                    found = true;
                    if open.len() == 1 {
                        if let Some(kind) = KINDS.iter().find(|kind| **kind == part) {
                            rows.push((kind, Row::new()));
                            counts.clear();
                        }
                    } else if open.len() > 2 && kind.is_some() {
                        inner.push(format!("BEGIN:{part}"));
                    }
                    open.push(part);
                    // Only a time zone has parts of parts.
                    limits.check_data_depth(open.len() as u32)?;
                }
                "END" => {
                    if open.pop().as_deref() != Some(&*part) {
                        return Err(Error::Corrupt("ics: END without BEGIN"));
                    }
                    if kind.is_some() && open.len() > 2 {
                        inner.push(format!("END:{part}"));
                    } else if kind.is_some() && open.len() == 2 {
                        let (_, row) = rows.last_mut().expect("in an entry");
                        let lines = std::mem::take(&mut inner).join("\n");
                        add(row, &mut counts, part, lines);
                    }
                }
                _ if open.is_empty() => return Err(Error::Corrupt("ics: no BEGIN:VCALENDAR")),
                _ if kind.is_none() => {}
                _ if open.len() > 2 => inner.push(format!("{}:{}", line.key(), line.value)),
                name => {
                    let value = if TEXT.contains(&name) {
                        unescape(&line.value)
                    } else if DATES.contains(&name) {
                        let date = to_iso(line.value.trim());
                        if date.as_ref().is_some_and(|date| date.len() == 10) {
                            line.drop_param("VALUE");
                        }
                        date.unwrap_or_else(|| line.value.clone())
                    } else {
                        line.value.clone()
                    };
                    let (_, row) = rows.last_mut().expect("in an entry");
                    add(row, &mut counts, line.key(), value);
                }
            }
        }
        if !open.is_empty() || !found {
            return Err(Error::Corrupt("ics: no END:VCALENDAR"));
        }
        let mixed = rows.iter().any(|(kind, _)| *kind != KINDS[0]);
        let rows = rows.into_iter().map(|(kind, mut row)| {
            if mixed {
                row.insert(0, (KIND.to_owned(), kind.to_owned()));
            }
            row
        });
        line::table(rows.collect(), limits)
    }
}

/// `20261222T100000Z` as `2026-12-22T10:00:00Z`, and `20261222` as
/// `2026-12-22`.
fn to_iso(text: &str) -> Option<String> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let (date, time) = text.split_once('T').unwrap_or((text, ""));
    if date.len() != 8 || !digits(date) {
        return None;
    }
    let mut out = format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]);
    if date.len() < text.len() {
        let (clock, utc) = match time.strip_suffix('Z') {
            Some(clock) => (clock, "Z"),
            None => (time, ""),
        };
        if clock.len() != 6 || !digits(clock) {
            return None;
        }
        let (h, m, s) = (&clock[..2], &clock[2..4], &clock[4..]);
        out.push_str(&format!("T{h}:{m}:{s}{utc}"));
    }
    Some(out)
}

/// The reverse, from what spreadsheets write too: a space for the `T`, no
/// seconds, or a fraction of zero.
fn from_iso(text: &str) -> Option<String> {
    let (date, time) = match text.split_once(['T', ' ']) {
        Some((date, time)) => (date, Some(time.trim())),
        None => (text, None),
    };
    let shape = |text: &str, shape: &str| {
        text.len() == shape.len()
            && text.bytes().zip(shape.bytes()).all(|(b, s)| {
                if s == b'0' {
                    b.is_ascii_digit()
                } else {
                    b == s
                }
            })
    };
    if !shape(date, "0000-00-00") {
        return None;
    }
    let mut out = date.replace('-', "");
    if let Some(time) = time {
        let (clock, utc) = match time.strip_suffix('Z').or(time.strip_suffix("+00:00")) {
            Some(clock) => (clock, "Z"),
            None => (time, ""),
        };
        let clock = match clock.split_once('.') {
            Some((clock, zeros)) if zeros.bytes().all(|b| b == b'0') => clock,
            _ => clock,
        };
        let seconds = if shape(clock, "00:00") { "00" } else { "" };
        if seconds.is_empty() && !shape(clock, "00:00:00") {
            return None;
        }
        out.push_str(&format!("T{}{seconds}{utc}", clock.replace(':', "")));
    }
    Some(out)
}

/// Encodes a list of maps whose keys are iCalendar properties, as decoded, in
/// any case, one entry each: a `VEVENT`, or what `type` says. An event needs
/// its `DTSTART`. `UID`, which every entry must have, is made from the
/// entry's content when missing, and `DTSTAMP` is then 1970-01-01.
///
/// Errors: `WouldLoseData` for anything but a list of such maps, a key that is
/// not a property, an event without `DTSTART`, a date in no form of the
/// decoder's, or a line break in a value that is not one text.
#[derive(Debug, Default, Clone, Copy)]
pub struct IcsEncoder;

impl Encoder for IcsEncoder {
    fn encode(&self, object: &Object<'_>, _options: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//primateria//EN\r\n".to_owned();
        for row in line::rows(object, WHAT)? {
            let mut kind = KINDS[0];
            let mut lines: Vec<Line> = Vec::with_capacity(row.len());
            // Whole parts, after the properties.
            let mut parts = Vec::new();
            for (key, value) in row {
                if key.trim().eq_ignore_ascii_case(KIND) {
                    let known = KINDS
                        .iter()
                        .find(|kind| kind.eq_ignore_ascii_case(value.trim()));
                    kind = known.ok_or(Error::WouldLoseData(WHAT))?;
                    continue;
                }
                let mut line = property(&key).ok_or(Error::WouldLoseData(WHAT))?;
                match &*line.name {
                    "BEGIN" | "END" => return Err(Error::WouldLoseData(WHAT)),
                    "VALARM" => {
                        parts.push((line.name, inner_lines(&value)?));
                        continue;
                    }
                    name if TEXT.contains(&name) => line.value = escape(&value),
                    name if DATES.contains(&name) => {
                        let date = from_iso(value.trim());
                        let as_is = || to_iso(value.trim()).map(|_| value.trim().to_owned());
                        line.value = date.or_else(as_is).ok_or(Error::WouldLoseData(
                            "ics: a date must be like 2026-12-22 or 2026-12-22T10:00:00",
                        ))?;
                        if line.value.len() == 8 && line.param("VALUE").is_none() {
                            line.params.push_str(";VALUE=DATE");
                        }
                    }
                    _ if value.contains(['\n', '\r']) => {
                        return Err(Error::WouldLoseData("ics: line break outside a text"));
                    }
                    _ => line.value = value,
                }
                lines.push(line);
            }
            let has = |name: &str| lines.iter().any(|line| line.name == name);
            if kind == KINDS[0] && !has("DTSTART") {
                return Err(Error::WouldLoseData("ics: event without DTSTART"));
            }
            let mut entry = String::new();
            for line in &lines {
                write_line(&mut entry, &format!("{}:{}", line.key(), line.value));
            }
            out.push_str(&format!("BEGIN:{kind}\r\n"));
            if !has("UID") {
                out.push_str(&format!("UID:{:016x}@primateria\r\n", hash(&entry)));
            }
            if !has("DTSTAMP") {
                out.push_str("DTSTAMP:19700101T000000Z\r\n");
            }
            out.push_str(&entry);
            for (name, lines) in parts {
                out.push_str(&format!("BEGIN:{name}\r\n"));
                for line in lines {
                    write_line(&mut out, &line);
                }
                out.push_str(&format!("END:{name}\r\n"));
            }
            out.push_str(&format!("END:{kind}\r\n"));
        }
        out.push_str("END:VCALENDAR\r\n");
        Ok(out.into_bytes())
    }
}

/// The lines of a reminder, each of which must be one, with every part ended.
fn inner_lines(text: &str) -> Result<Vec<String>> {
    let bad = Error::WouldLoseData("ics: malformed VALARM");
    let mut open = Vec::new();
    let mut out = Vec::new();
    for row in text.lines() {
        let Some(line) = Line::parse(row) else {
            return Err(bad);
        };
        match &*line.name {
            "BEGIN" => open.push(line.value.clone()),
            "END" if open.pop() != Some(line.value.clone()) => return Err(bad),
            _ => {}
        }
        out.push(format!("{}:{}", line.key(), line.value));
    }
    if open.is_empty() {
        Ok(out)
    } else {
        Err(bad)
    }
}

/// FNV-1a.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (ics, iso) in [
            ("20261222", "2026-12-22"),
            ("20261222T100000", "2026-12-22T10:00:00"),
            ("20261222T100000Z", "2026-12-22T10:00:00Z"),
        ] {
            assert_eq!(to_iso(ics).as_deref(), Some(iso));
            assert_eq!(from_iso(iso).as_deref(), Some(ics));
        }
        for (iso, ics) in [
            ("2026-12-22 10:00", "20261222T100000"),
            ("2026-12-22T10:00:00.000", "20261222T100000"),
            ("2026-12-22T10:00:00+00:00", "20261222T100000Z"),
        ] {
            assert_eq!(from_iso(iso).as_deref(), Some(ics));
        }
        for bad in [
            "22/12/2026",
            "2026-12-22T10:00:00-03:00",
            "2026-12-22T10",
            "",
            "2026-12-22T10:00:00.5",
        ] {
            assert_eq!(from_iso(bad), None, "{bad}");
        }
        assert_eq!(to_iso("20261222T10"), None);
        assert_eq!(to_iso("2026122é"), None);
    }
}
