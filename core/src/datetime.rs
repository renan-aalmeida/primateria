//! Milliseconds since the Unix epoch (UTC) to and from RFC 3339 text, after
//! Howard Hinnant's `days_from_civil` algorithms. For formats that store a
//! point in time as a number: BSON datetimes, property list dates.

/// `2024-05-01T12:00:00.250Z`, the fraction only when not zero. `None`
/// outside years 0000 to 9999, which RFC 3339 cannot write.
pub fn from_millis(millis: i64) -> Option<String> {
    let seconds = millis.div_euclid(1000);
    let milli = millis.rem_euclid(1000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    if !(0..=9999).contains(&year) {
        return None;
    }
    let second_of_day = seconds.rem_euclid(86_400);
    let mut text = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        second_of_day / 3600,
        second_of_day / 60 % 60,
        second_of_day % 60
    );
    if milli != 0 {
        text.push_str(&format!(".{milli:03}"));
    }
    text.push('Z');
    Some(text)
}

/// The milliseconds an RFC 3339 `date-time` with a time zone stands for;
/// `None` for anything else, a leap second, or a fraction finer than a
/// millisecond, which a BSON datetime would lose.
pub fn to_millis(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    let number = |at: usize, len: usize| -> Option<i64> {
        let digits = b.get(at..at + len)?;
        digits
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| digits.iter().fold(0, |n, d| n * 10 + i64::from(d - b'0')))
    };
    let separators = [(4, b'-'), (7, b'-'), (13, b':'), (16, b':')];
    if separators.iter().any(|&(at, c)| b.get(at) != Some(&c))
        || !matches!(b.get(10), Some(b'T' | b't' | b' '))
    {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut at = 19;
    let mut milli = 0;
    if b.get(at) == Some(&b'.') {
        let digits = b[at + 1..]
            .iter()
            .take_while(|d| d.is_ascii_digit())
            .count();
        let fraction = &b[at + 1..at + 1 + digits];
        if digits == 0 || fraction.iter().skip(3).any(|&d| d != b'0') {
            return None;
        }
        for i in 0..3 {
            milli = milli * 10 + fraction.get(i).map_or(0, |d| i64::from(d - b'0'));
        }
        at += 1 + digits;
    }
    let offset = match b.get(at..)? {
        b"Z" | b"z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let (h, m) = (number(at + 1, 2)?, number(at + 4, 2)?);
            if h > 23 || m > 59 {
                return None;
            }
            let minutes = h * 60 + m;
            if *sign == b'-' {
                -minutes
            } else {
                minutes
            }
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset * 60;
    Some(seconds * 1000 + milli)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millis_to_text_and_back() {
        let cases = [
            (0, "1970-01-01T00:00:00Z"),
            (1_714_564_800_250, "2024-05-01T12:00:00.250Z"),
            (-1, "1969-12-31T23:59:59.999Z"),
            (951_782_400_000, "2000-02-29T00:00:00Z"),
            (-62_167_219_200_000, "0000-01-01T00:00:00Z"),
            (253_402_300_799_999, "9999-12-31T23:59:59.999Z"),
        ];
        for (millis, text) in cases {
            assert_eq!(from_millis(millis).as_deref(), Some(text), "{millis}");
            assert_eq!(to_millis(text), Some(millis), "{text}");
        }
        assert_eq!(from_millis(253_402_300_800_000), None);
        assert_eq!(from_millis(i64::MIN), None);
    }

    #[test]
    fn offsets_fractions_and_refusals() {
        assert_eq!(to_millis("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(to_millis("1969-12-31t21:00:00.5-03:00"), Some(500));
        assert_eq!(to_millis("1970-01-01T00:00:00.123000Z"), Some(123));
        assert_eq!(to_millis("1970-01-01T00:00:00.1234Z"), None);
        assert_eq!(to_millis("1979-05-27"), None);
        assert_eq!(to_millis("1979-05-27T07:32:00"), None);
        assert_eq!(to_millis("2023-02-29T00:00:00Z"), None);
        assert_eq!(to_millis("2016-12-31T23:59:60Z"), None);
    }
}
