/// Whether `text` is an RFC 3339 `date-time` as tag 0 takes it (RFC 8949
/// section 3.4.1): `YYYY-MM-DDTHH:MM:SS`, an optional fraction, then `Z` or
/// `+HH:MM` / `-HH:MM`. Only the shape is checked, not the calendar.
pub(crate) fn is_date_time(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = |from: usize, to: usize| {
        b.get(from..to)
            .is_some_and(|run| run.iter().all(u8::is_ascii_digit))
    };
    let shape = digits(0, 4)
        && b.get(4) == Some(&b'-')
        && digits(5, 7)
        && b.get(7) == Some(&b'-')
        && digits(8, 10)
        && b.get(10) == Some(&b'T')
        && digits(11, 13)
        && b.get(13) == Some(&b':')
        && digits(14, 16)
        && b.get(16) == Some(&b':')
        && digits(17, 19);
    if !shape {
        return false;
    }
    let mut rest = &b[19..];
    if let [b'.', tail @ ..] = rest {
        let fraction = tail.iter().take_while(|c| c.is_ascii_digit()).count();
        if fraction == 0 {
            return false;
        }
        rest = &tail[fraction..];
    }
    match rest {
        [b'Z'] => true,
        [b'+' | b'-', offset @ ..] => {
            matches!(offset, [h1, h2, b':', m1, m2] if [h1, h2, m1, m2].iter().all(|c| c.is_ascii_digit()))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_date_times_with_an_offset_only() {
        for good in [
            "2013-03-21T20:04:00Z",
            "1979-05-27T07:32:00.999999-07:00",
            "1979-05-27T00:32:00+09:30",
        ] {
            assert!(is_date_time(good), "{good}");
        }
        for bad in [
            "1979-05-27",
            "07:32:00",
            "1979-05-27T07:32:00",
            "1979-05-27 07:32:00Z",
            "1979-05-27t07:32:00Z",
            "1979-05-27T07:32:00.Z",
            "1979-05-27T07:32:00+0900",
            "1979-05-27T07:32:00Zx",
            "",
        ] {
            assert!(!is_date_time(bad), "{bad}");
        }
    }
}
