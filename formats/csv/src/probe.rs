use midas_core::{Confidence, Error, Probe};

use crate::reader::{detect, Reader, UNTERMINATED};

/// The probe reads this much of the input.
const HEAD: usize = 64 * 1024;
/// Data records after the header that must match its field count.
const RECORDS: usize = 5;

#[derive(Debug, Default, Clone, Copy)]
pub struct CsvProbe;

impl Probe for CsvProbe {
    /// `Weak` when the first 64 KiB are UTF-8 without NUL, the header is
    /// complete and has at least one `,` `;` or `\t` outside quotes, and the
    /// first up to 5 complete records after it parse with the header's field
    /// count. `No` otherwise, and for input whose first non-space character
    /// (after a BOM) is `{`, `[` or `<`: JSON and XML.
    fn probe(&self, input: &[u8]) -> Confidence {
        if looks_like_csv(input) {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

fn looks_like_csv(input: &[u8]) -> bool {
    let head = &input[..input.len().min(HEAD)];
    let truncated = head.len() < input.len();
    let text = match std::str::from_utf8(head) {
        Ok(text) => text,
        // A character the head cuts in two is not invalid UTF-8.
        Err(err) if truncated && err.error_len().is_none() => {
            std::str::from_utf8(&head[..err.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return false,
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.contains('\0') || matches!(text.trim_start().bytes().next(), Some(b'{' | b'[' | b'<')) {
        return false;
    }
    let (delimiter, count) = detect(text);
    if count == 0 {
        return false;
    }
    let mut reader = Reader::new(text, delimiter);
    let mut fields = Vec::new();
    let mut header_fields = None;
    for _ in 0..=RECORDS {
        match reader.next_record(&mut fields, &mut || Ok(())) {
            Ok(false) => break,
            // The record the head cuts is not complete: judge by the ones before it.
            Ok(true) if truncated && reader.at_end() => break,
            Err(Error::Corrupt(message)) if truncated && message == UNTERMINATED => break,
            Err(_) => return false,
            Ok(true) => match header_fields {
                None => header_fields = Some(fields.len()),
                Some(len) if len != fields.len() => return false,
                Some(_) => {}
            },
        }
    }
    header_fields.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(input: impl AsRef<[u8]>) -> Confidence {
        CsvProbe.probe(input.as_ref())
    }

    #[test]
    fn delimited_records_with_matching_counts_are_weak() {
        assert_eq!(probe("a,b\n1,2\n"), Confidence::Weak);
        assert_eq!(probe("a,b"), Confidence::Weak);
        assert_eq!(
            probe("\u{feff}nome;valor\r\nJoão;\"1,50\"\r\n"),
            Confidence::Weak
        );
        assert_eq!(probe("a\tb\n1\t2"), Confidence::Weak);
        assert_eq!(probe("\n\na,b\n\n1,2\n"), Confidence::Weak);
        // Only the first 5 data records are checked.
        assert_eq!(probe("a,b\n1,2\n1,2\n1,2\n1,2\n1,2\n1\n"), Confidence::Weak);
    }

    #[test]
    fn other_input_is_no() {
        assert_eq!(probe(""), Confidence::No);
        assert_eq!(probe("name\nJoe\n"), Confidence::No);
        assert_eq!(probe("a,b\n1,2\n1,2\n1,2\n1,2\n1\n"), Confidence::No);
        assert_eq!(probe("a,b\n1,2,3\n"), Confidence::No);
        assert_eq!(probe("a,b\"c\n"), Confidence::No);
        assert_eq!(probe("a,\"b\n"), Confidence::No);
        assert_eq!(probe("a,b\0\n"), Confidence::No);
        assert_eq!(probe(b"a,b\n\xff,1\n"), Confidence::No);
        assert_eq!(probe(b"\xff\xfea\0,\0b\0"), Confidence::No);
        assert_eq!(probe("{\"a\": 1, \"b\": 2}"), Confidence::No);
        assert_eq!(probe("  \n[1, 2, 3]"), Confidence::No);
        assert_eq!(probe("\u{feff}[1, 2]"), Confidence::No);
        assert_eq!(probe("<a x=\"1,2\"/>"), Confidence::No);
        assert_eq!(probe("key: value, other\nnext: line\n"), Confidence::No);
    }

    #[test]
    fn a_record_the_head_cuts_is_not_judged() {
        let mut input = String::from("a,b\n1,2\n");
        let rows = input.len();
        // A long quoted field that runs past the head...
        input.push_str("3,\"");
        input.push_str(&"x".repeat(HEAD));
        input.push_str("\"\n");
        assert_eq!(probe(&input), Confidence::Weak);
        // ...an unquoted one...
        input.truncate(rows);
        input.push_str(&"y".repeat(HEAD));
        assert_eq!(probe(&input), Confidence::Weak);
        // ...and a character cut in two at the head's end.
        input.truncate(rows);
        input.push_str(&"z".repeat(HEAD - rows - 1));
        input.push('é');
        assert_eq!(input.len(), HEAD + 1);
        assert_eq!(probe(&input), Confidence::Weak);
    }

    #[test]
    fn a_header_the_head_cuts_is_no() {
        assert_eq!(probe(format!("a,{}", "b".repeat(HEAD))), Confidence::No);
    }
}
