//! Advanced SubStation Alpha (`.ass`) and SubStation Alpha (`.ssa`).

use std::borrow::Cow;

use primateria_core::text::{decode_text, decode_text_head, decode_windows_1252, InvalidText};
use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Object, Probe, Result,
};

use crate::{cue_from, cue_list, cues_value, Cue, HEAD};

/// The tags of SRT and WebVTT that `{\i1}` and the like stand for.
const TAGS: [char; 4] = ['b', 'i', 'u', 's'];

#[derive(Debug, Default, Clone, Copy)]
pub struct AssProbe;

impl Probe for AssProbe {
    /// `Certain` when the first line that is not blank or a `;` comment is
    /// `[Script Info]`.
    fn probe(&self, input: &[u8]) -> Confidence {
        let head = &input[..input.len().min(HEAD)];
        let text = match decode_text_head(input, HEAD) {
            Some(text) => text,
            None => Cow::Owned(decode_windows_1252(head)),
        };
        let mut lines = text.lines().map(str::trim);
        let first = lines.find(|line| !line.is_empty() && !line.starts_with(';'));
        match first {
            Some(line) if line.eq_ignore_ascii_case("[Script Info]") => Confidence::Certain,
            _ => Confidence::No,
        }
    }
}

/// Decodes the `Dialogue` lines to a list of cues (`start`, `end`, `text`,
/// and `name`, the speaker, when any line has one), sorted by start time.
///
/// In `text`, bold, italic, underline and strikeout become the tags SRT and
/// WebVTT have, `{\an8}` stays as written, as SRT files carry it, `\N` and
/// `\n` become line breaks and `\h` a no-break space. The rest of the look is
/// left out: styles, colours, fonts, positions, effects, drawings and blank
/// lines. So are `Comment` lines. Text that is not UTF-8 or UTF-16 with a BOM
/// is read as Windows-1252.
///
/// Errors: `Corrupt` for a file without an `[Events]` section, a `Dialogue`
/// line with too few fields or a bad timestamp; core's `check_input_len` and
/// `check_data_nodes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct AssDecoder;

impl Decoder for AssDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let text = match decode_text(input) {
            Ok(text) => text,
            Err(InvalidText::Utf8) => Cow::Owned(decode_windows_1252(input)),
            Err(InvalidText::Utf16) => return Err(Error::Corrupt("ass: invalid UTF-16")),
        };
        let mut section = "";
        let mut events = false;
        // Where each field is, in the order both versions use unless the
        // `Format` line says otherwise.
        let mut fields = Fields {
            count: 10,
            start: 1,
            end: 2,
            name: Some(4),
        };
        let mut cues = Vec::new();
        for line in text.lines() {
            let line = line.trim_start().trim_end_matches('\r');
            if line.starts_with('[') {
                section = line.trim_end();
                events |= is_events(section);
            }
            if !is_events(section) {
                continue;
            }
            let Some((kind, rest)) = line.split_once(':') else {
                continue;
            };
            if kind.eq_ignore_ascii_case("Format") {
                fields = Fields::parse(rest)?;
            } else if kind.eq_ignore_ascii_case("Dialogue") {
                // The text is last, and may have commas of its own.
                let parts: Vec<&str> = rest.splitn(fields.count, ',').collect();
                if parts.len() < fields.count {
                    return Err(Error::Corrupt("ass: too few fields"));
                }
                let time = |at: usize| {
                    parse_time(parts[at].trim()).ok_or(Error::Corrupt("ass: bad timestamp"))
                };
                let (start, end) = (time(fields.start)?, time(fields.end)?);
                if let Some(text) = plain(parts[fields.count - 1]) {
                    cues.push(Cue {
                        start,
                        end,
                        name: fields.name.map_or("", |at| parts[at].trim()).to_owned(),
                        text,
                        ..Cue::default()
                    });
                }
            }
        }
        if !events {
            return Err(Error::Corrupt("ass: no [Events] section"));
        }
        // Players do not need the lines in order; SRT readers do.
        cues.sort_by_key(|cue| cue.start);
        Ok(Object::Data(cues_value(cues, limits)?))
    }
}

fn is_events(section: &str) -> bool {
    section.eq_ignore_ascii_case("[Events]")
}

struct Fields {
    count: usize,
    start: usize,
    end: usize,
    name: Option<usize>,
}

impl Fields {
    fn parse(format: &str) -> Result<Fields> {
        let names: Vec<&str> = format.split(',').map(str::trim).collect();
        let find = |name: &str| names.iter().position(|n| n.eq_ignore_ascii_case(name));
        let last = names.last().is_some_and(|n| n.eq_ignore_ascii_case("Text"));
        match (find("Start"), find("End"), last) {
            (Some(start), Some(end), true) => Ok(Fields {
                count: names.len(),
                start,
                end,
                name: find("Name").or_else(|| find("Actor")),
            }),
            _ => Err(Error::Corrupt("ass: bad Format line")),
        }
    }
}

/// Milliseconds of `H:MM:SS.cc`; the fraction may have one to three digits.
fn parse_time(text: &str) -> Option<u64> {
    let (clock, fraction) = text.split_once(['.', ',']).unwrap_or((text, "0"));
    let mut parts = clock.split(':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    let number = |digits: &str, max: u64| -> Option<u64> {
        let all = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        digits.parse().ok().filter(|n| all && *n < max)
    };
    let millis = match fraction.len() {
        1..=3 => number(fraction, 1000)? * 10u64.pow(3 - fraction.len() as u32),
        _ => return None,
    };
    let (hours, minutes) = (number(hours, 1 << 32)?, number(minutes, 60)?);
    let seconds = number(seconds, 60)?;
    let whole = parts.next().is_none();
    whole.then_some(((hours * 60 + minutes) * 60 + seconds) * 1000 + millis)
}

/// The text of a `Dialogue` line with SRT's tags; `None` for one that only
/// draws.
fn plain(text: &str) -> Option<String> {
    let mut out = Text::default();
    let mut drawing = false;
    let mut drew = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '{' if rest.contains('}') => {
                let (inside, after) = rest.split_once('}').expect("checked");
                rest = after;
                for code in inside.split('\\').skip(1) {
                    let code = code.trim();
                    if let Some(on) = code.strip_prefix('p').and_then(|n| n.parse::<u32>().ok()) {
                        drawing = on > 0;
                        drew |= drawing;
                    } else if alignment(code) {
                        out.push_raw(&format!("{{\\{code}}}"));
                    } else {
                        out.style(code);
                    }
                }
            }
            _ if drawing => {}
            '\\' => match rest.chars().next() {
                Some('N' | 'n') => {
                    rest = &rest[1..];
                    out.push('\n');
                }
                Some('h') => {
                    rest = &rest[1..];
                    out.push('\u{a0}');
                }
                Some(brace @ ('{' | '}')) => {
                    rest = &rest[1..];
                    out.push(brace);
                }
                _ => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    let text = out.finish();
    (!drew || !text.is_empty()).then_some(text)
}

/// `an1` to `an9`.
fn alignment(code: &str) -> bool {
    matches!(code.as_bytes(), [b'a', b'n', b'1'..=b'9'])
}

/// Text whose tags open only once there is something for them to hold.
#[derive(Default)]
struct Text {
    out: String,
    /// Which of `TAGS` the text now has.
    on: [bool; 4],
    /// The tags open in `out`, innermost last.
    open: Vec<usize>,
    /// A line break not written yet: it may turn out to be the last.
    line: bool,
}

impl Text {
    /// An override such as `i1`, `b700` or `r`.
    fn style(&mut self, code: &str) {
        if code.starts_with('r') {
            self.on = [false; 4];
        }
        for (at, tag) in TAGS.iter().enumerate() {
            // A code of its own, not the start of `\blur` or `\shad`; with no
            // number it goes back to the style's look.
            if let Some(value) = code.strip_prefix(*tag) {
                if value.is_empty() || value.bytes().all(|b| b.is_ascii_digit()) {
                    let weight = value.parse().unwrap_or(0);
                    self.on[at] = weight == 1 || weight >= 600;
                }
            }
        }
    }

    fn push(&mut self, c: char) {
        if c == '\n' {
            self.line = true;
            return;
        }
        // Close what ended, and what was opened inside of it.
        if let Some(first) = self.open.iter().position(|&tag| !self.on[tag]) {
            for tag in self.open.drain(first..).rev() {
                self.out.push_str(&format!("</{}>", TAGS[tag]));
            }
        }
        // Blank lines are spacing, and SRT and WebVTT cannot hold them.
        if std::mem::take(&mut self.line) {
            let blank = self.out.rsplit('\n').next().unwrap_or("").trim().is_empty();
            if !blank {
                self.out.push('\n');
            }
        }
        for (tag, name) in TAGS.iter().enumerate() {
            if self.on[tag] && !self.open.contains(&tag) {
                self.out.push_str(&format!("<{name}>"));
                self.open.push(tag);
            }
        }
        self.out.push(c);
    }

    fn push_raw(&mut self, text: &str) {
        self.out.push_str(text);
    }

    fn finish(mut self) -> String {
        for tag in self.open.drain(..).rev() {
            self.out.push_str(&format!("</{}>", TAGS[tag]));
        }
        self.out
    }
}

const HEADER: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 384
PlayResY: 288
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,16,&Hffffff,&Hffffff,&H0,&H0,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

/// Encodes a list of cue maps (`start`, `end`, `text`, `name` optional, as
/// decoded; `id` and `settings` are dropped) as an ASS script with one plain
/// style.
///
/// `<b>`, `<i>`, `<u>` and `<s>` become overrides, `<v Ana>` the speaker, and
/// other WebVTT and `<font>` tags are dropped; `{\an8}` stays. ASS counts
/// hundredths of a second, so times are rounded to the nearest one.
///
/// Errors: `WouldLoseData` for anything but a list of such maps, other keys,
/// a timestamp not `HH:MM:SS.mmm` or `MM:SS.mmm`, text with a blank line, a
/// backslash that ASS would read as a line break, or a speaker with a comma
/// or line break.
#[derive(Debug, Default, Clone, Copy)]
pub struct AssEncoder;

impl Encoder for AssEncoder {
    fn encode(&self, object: &Object<'_>, _options: &EncodeOptions) -> Result<Vec<u8>> {
        const WHAT: &str = "ass: a list of cues with start, end and text";
        let mut out = HEADER.to_owned();
        for cue in cue_list(object, WHAT)? {
            let mut cue = cue_from(cue, WHAT)?;
            let text = overrides(&cue.text, &mut cue.name)?;
            if cue.name.contains([',', '\n', '\r']) {
                return Err(Error::WouldLoseData("ass: speaker with a comma"));
            }
            out.push_str(&format!(
                "Dialogue: 0,{},{},Default,{},0,0,0,,{text}\n",
                format_time(cue.start),
                format_time(cue.end),
                cue.name.trim()
            ));
        }
        Ok(out.into_bytes())
    }
}

/// `H:MM:SS.cc`.
fn format_time(millis: u64) -> String {
    let centis = (millis + 5) / 10;
    let (seconds, centis) = (centis / 100, centis % 100);
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    format!("{hours}:{minutes:02}:{seconds:02}.{centis:02}")
}

/// Cue text as ASS writes it. The first `<v Ana>` gives `name`, unless there
/// is one already.
fn overrides(text: &str, name: &mut String) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        match c {
            '\r' if after.starts_with('\n') => {}
            '\n' | '\r' => out.push_str("\\N"),
            '\u{a0}' => out.push_str("\\h"),
            '\\' if after.starts_with(['N', 'n', 'h', '{', '}']) => {
                return Err(Error::WouldLoseData("ass: a backslash ASS reads as a code"));
            }
            '{' if after.starts_with('\\') && after.contains('}') => {
                let end = after.find('}').expect("checked") + 2;
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '<' => {
                if let Some((inside, tail)) = after.split_once('>') {
                    if let Some(code) = tag(inside, name) {
                        out.push_str(&code);
                        rest = tail;
                        continue;
                    }
                }
                out.push('<');
            }
            c => out.push(c),
        }
        rest = after;
    }
    Ok(out)
}

/// What stands for the tag `<inside>`, `""` for one that ASS has no place
/// for; `None` if it is not a tag.
fn tag(inside: &str, name: &mut String) -> Option<String> {
    let (end, rest) = match inside.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, inside),
    };
    let word = rest.split([' ', '\t', '.', '\n']).next().unwrap_or("");
    let lower = word.to_ascii_lowercase();
    match &*lower {
        "b" | "i" | "u" | "s" => Some(format!("{{\\{lower}{}}}", u8::from(!end))),
        "v" => {
            let speaker = rest
                .split_once([' ', '\t'])
                .map_or("", |(_, name)| name.trim());
            if name.is_empty() {
                *name = speaker.to_owned();
            }
            Some(String::new())
        }
        "c" | "lang" | "ruby" | "rt" | "font" => Some(String::new()),
        // `<00:01.000>`, when the next word shows.
        _ if !end && crate::parse_time(inside).is_some() => Some(String::new()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use primateria_core::{Limits, Value};

    use super::*;

    fn decode(text: &str) -> Result<Value<'static>> {
        let limits = Limits::default();
        let object = AssDecoder.decode(text.as_bytes(), &DecodeContext::new(&limits))?;
        Ok(object.as_data().expect("data").clone().into_owned())
    }

    fn cue(entries: &[(&'static str, &'static str)]) -> Value<'static> {
        let entries = entries.iter();
        Value::Map(
            entries
                .map(|&(k, v)| (k.into(), Value::String(v.into())))
                .collect(),
        )
    }

    fn encode(cues: &[Value<'static>]) -> Result<String> {
        let object = Object::Data(Value::Array(cues.to_vec()));
        let bytes = AssEncoder.encode(&object, &EncodeOptions::default())?;
        Ok(String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("1:02:03.45"), Some(3_723_450));
        assert_eq!(parse_time("0:00:01.5"), Some(1500));
        assert_eq!(parse_time("0:00:01"), Some(1000));
        for bad in [
            "",
            "1:02",
            "0:60:00.00",
            "0:00:01.",
            "0:00:01.2345",
            "a:00:00.00",
            "0:0:0:0",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(format_time(3_723_446), "1:02:03.45");
        assert_eq!(format_time(59_999), "0:01:00.00");
    }

    #[test]
    fn dialogue_text() {
        for (ass, text) in [
            ("a, b", Some("a, b")),
            (r"{\i1}one{\i0} two", Some("<i>one</i> two")),
            (r"{\b1}{\i1}x{\b0}y", Some("<b><i>x</i></b><i>y</i>")),
            (r"{\b700}x{\r}y{\b400}z", Some("<b>x</b>yz")),
            (r"{\blur2\shad1\be1\fs20}x", Some("x")),
            (r"{\an8\pos(1,2)}top\N\Nline", Some("{\\an8}top\nline")),
            (r"\Na\hb\N", Some("a\u{a0}b")),
            (r"\{x\} C:\dir {comment}{open", Some("{x} C:\\dir {open")),
            (r"{\p1}m 0 0 l 9 9{\p0}", None),
            (r"{\p1}m 0 0{\p0}x", Some("x")),
            ("{\\i1}{\\i0}", Some("")),
        ] {
            assert_eq!(plain(ass).as_deref(), text, "{ass}");
        }
    }

    #[test]
    fn fields_come_in_the_order_of_the_format_line() {
        let file = "[Script Info]\n; c\n[Events]\n\
            Format: End, Start, Actor, Text\n\
            Dialogue: 0:00:05.00,0:00:04.00,Bia,later\n\
            Comment: 0:00:05.00,0:00:04.00,,no\n\
            Dialogue: 0:00:02.00,0:00:01.00,,a, b\n[Fonts]\nDialogue: x\n";
        assert_eq!(AssProbe.probe(file.as_bytes()), Confidence::Certain);
        assert_eq!(
            decode(file).unwrap(),
            Value::Array(vec![
                cue(&[
                    ("start", "00:00:01.000"),
                    ("end", "00:00:02.000"),
                    ("name", ""),
                    ("text", "a, b")
                ]),
                cue(&[
                    ("start", "00:00:04.000"),
                    ("end", "00:00:05.000"),
                    ("name", "Bia"),
                    ("text", "later")
                ]),
            ])
        );
        for bad in [
            "[Script Info]\n",
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,x",
            "[Events]\nDialogue: 0,x,0:00:02.00,Default,,0,0,0,,x",
            "[Events]\nFormat: Text, Start, End",
        ] {
            assert!(matches!(decode(bad), Err(Error::Corrupt(_))), "{bad}");
        }
    }

    #[test]
    fn what_is_written_reads_back() {
        let cues = [
            cue(&[
                ("start", "00:00:01.000"),
                ("end", "00:00:02.500"),
                ("name", "Ana"),
                ("text", "{\\an8}<i>oi</i>, {x}\n\u{a0}<b>é</b> < 3"),
            ]),
            cue(&[
                ("start", "01:00:00.010"),
                ("end", "01:00:01.000"),
                ("name", ""),
                ("text", ""),
            ]),
        ];
        let text = encode(&cues).unwrap();
        assert!(text.contains(
            "Dialogue: 0,0:00:01.00,0:00:02.50,Default,Ana,0,0,0,,{\\an8}{\\i1}oi{\\i0}, \\{x\\}\\N\\h{\\b1}é{\\b0} < 3\n"
        ), "{text}");
        assert_eq!(decode(&text).unwrap(), Value::Array(cues.to_vec()));
    }

    #[test]
    fn webvtt_tags_and_refusals() {
        let one = |text| {
            encode(&[cue(&[
                ("start", "00:01.000"),
                ("end", "00:02.000"),
                ("text", text),
            ])])
        };
        let line = |text| one(text).unwrap().lines().last().unwrap().to_owned();
        assert_eq!(
            line("<v Ana Lima>oi <c.red>a</c> <00:01.500>b</v>"),
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,Ana Lima,0,0,0,,oi a b"
        );
        assert!(line("a\r\nb\rc").ends_with(",,a\\Nb\\Nc"));
        for bad in ["C:\\new", "<v a, b>x", "a\n\nb"] {
            assert!(matches!(one(bad), Err(Error::WouldLoseData(_))), "{bad}");
        }
    }
}
