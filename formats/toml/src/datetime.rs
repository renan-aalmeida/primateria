//! TOML 1.0 dates and times: offset date-time, local date-time, local date and
//! local time, with RFC 3339 ranges.

/// Parses the datetime at the start of `s`. Returns the normalized text and
/// the number of bytes read, or `None` when `s` does not start with a valid
/// one.
///
/// The text keeps the source digits, fractional seconds as written; the
/// separator becomes `T` (it may be `T`, `t` or a space) and a `z` offset
/// becomes `Z`. Months are 01–12, days fit the month (leap years included),
/// hours 00–23, minutes 00–59 and seconds 00–59: a leap second `:60` is
/// rejected, as Python's `tomllib` does. A local time takes no offset; what
/// follows it is left to the caller.
pub(crate) fn parse(s: &[u8]) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut at = 0;
    let dated = s.get(4) == Some(&b'-');
    if dated {
        let year = number(s, 0, 4)?;
        let month = number(s, 5, 2)?;
        let day = number(s, 8, 2)?;
        if s[7] != b'-' || !(1..=12).contains(&month) || day == 0 || day > days_in(year, month) {
            return None;
        }
        push(&mut out, &s[..10]);
        at = 10;
        match s.get(10) {
            Some(b'T' | b't') => {}
            Some(b' ') if s.get(11).is_some_and(u8::is_ascii_digit) => {}
            _ => return Some((out, at)),
        }
        out.push('T');
        at = 11;
    }
    let hour = number(s, at, 2)?;
    let minute = number(s, at + 3, 2)?;
    let second = number(s, at + 6, 2)?;
    if s[at + 2] != b':' || s[at + 5] != b':' || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    push(&mut out, &s[at..at + 8]);
    at += 8;
    if s.get(at) == Some(&b'.') {
        let digits = s[at + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits == 0 {
            return None;
        }
        push(&mut out, &s[at..at + 1 + digits]);
        at += 1 + digits;
    }
    if dated {
        match s.get(at) {
            Some(b'Z' | b'z') => {
                out.push('Z');
                at += 1;
            }
            Some(b'+' | b'-') => {
                let hours = number(s, at + 1, 2)?;
                let minutes = number(s, at + 4, 2)?;
                if s[at + 3] != b':' || hours > 23 || minutes > 59 {
                    return None;
                }
                push(&mut out, &s[at..at + 6]);
                at += 6;
            }
            _ => {}
        }
    }
    Some((out, at))
}

/// The `len` ASCII digits at `s[at..]` as a number; `None` if any is missing.
fn number(s: &[u8], at: usize, len: usize) -> Option<u32> {
    let digits = s.get(at..at + len)?;
    digits.iter().try_fold(0, |n, &b| {
        b.is_ascii_digit().then(|| n * 10 + u32::from(b - b'0'))
    })
}

fn days_in(year: u32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `bytes` is ASCII: digits, `-`, `:`, `.`, `+`, already checked.
fn push(out: &mut String, bytes: &[u8]) {
    out.extend(bytes.iter().map(|&b| char::from(b)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(s: &str) -> Option<String> {
        parse(s.as_bytes()).and_then(|(text, len)| (len == s.len()).then_some(text))
    }

    #[test]
    fn normalizes_separator_and_zone_and_keeps_fractions() {
        assert_eq!(
            full("1979-05-27 07:32:00z").as_deref(),
            Some("1979-05-27T07:32:00Z")
        );
        assert_eq!(
            full("1979-05-27t07:32:00.500+00:00").as_deref(),
            Some("1979-05-27T07:32:00.500+00:00")
        );
        assert_eq!(
            full("1979-05-27T00:32:00.123456789-00:00").as_deref(),
            Some("1979-05-27T00:32:00.123456789-00:00")
        );
        assert_eq!(full("07:32:00.000").as_deref(), Some("07:32:00.000"));
        assert_eq!(full("1979-05-27").as_deref(), Some("1979-05-27"));
    }

    #[test]
    fn validates_ranges_and_leap_years() {
        for good in [
            "2024-02-29",
            "2000-02-29",
            "0000-02-29",
            "1999-12-31T23:59:59",
        ] {
            assert!(full(good).is_some(), "{good}");
        }
        for bad in [
            "2021-02-30",
            "2023-02-29",
            "1900-02-29",
            "2021-04-31",
            "2021-13-01",
            "2021-00-10",
            "2021-01-00",
            "2021-01-01T24:00:00",
            "2021-01-01T23:60:00",
            "2021-01-01T23:59:60",
            "2021-01-01T00:00:00+24:00",
            "2021-01-01T00:00:00+05:60",
        ] {
            assert!(full(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn rejects_incomplete_forms() {
        for bad in [
            "2021-01-0",
            "2021-1-01",
            "2021-01-01T",
            "2021-01-01T07:32",
            "07:32",
            "7:32:00",
            "07:32:00.",
            "2021-01-01T07:32:00+05",
            "2021-01-01 07",
        ] {
            assert!(full(bad).is_none(), "{bad}");
        }
        // A local time takes no offset: the offset is left unread.
        assert_eq!(parse(b"07:32:00Z"), Some(("07:32:00".to_string(), 8)));
        // A date followed by a space and no time is a date.
        assert_eq!(
            parse(b"1979-05-27 # c"),
            Some(("1979-05-27".to_string(), 10))
        );
    }
}
