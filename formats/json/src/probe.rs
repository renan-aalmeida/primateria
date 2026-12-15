use midas_core::{Confidence, Probe};

use crate::{is_whitespace, BOM};

/// How much of the input the probe looks at.
const HEAD: usize = 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct JsonProbe;

impl Probe for JsonProbe {
    /// `Weak` when the first byte after a BOM and whitespace is `{`, or `[`
    /// followed by `]` or the start of a value (`[[` looks one level deeper),
    /// so TOML's `[table]` and `[[array]]` are `No`. `No` for NUL bytes or
    /// invalid UTF-8 in the first 1024 bytes, and for everything else: JSON
    /// has no magic, so a top-level scalar is not claimed.
    fn probe(&self, input: &[u8]) -> Confidence {
        let head = &input[..input.len().min(HEAD)];
        if head.contains(&0) {
            return Confidence::No;
        }
        if let Err(err) = std::str::from_utf8(head) {
            // A character cut by the end of the head is fine; a bad byte is not.
            if err.error_len().is_some() || head.len() == input.len() {
                return Confidence::No;
            }
        }
        let rest = skip_whitespace(head.strip_prefix(BOM).unwrap_or(head));
        let mut rest = match rest {
            [b'{', ..] => return Confidence::Weak,
            [b'[', rest @ ..] => skip_whitespace(rest),
            _ => return Confidence::No,
        };
        while let [b'[', inner @ ..] = rest {
            rest = skip_whitespace(inner);
        }
        let starts_value = match rest {
            [b'{' | b'"' | b'-' | b'0'..=b'9' | b']', ..] => true,
            _ => [&b"true"[..], b"false", b"null"].iter().any(|word| {
                rest.strip_prefix(*word).is_some_and(|after| {
                    after
                        .first()
                        .is_none_or(|&byte| is_whitespace(byte) || matches!(byte, b',' | b']'))
                })
            }),
        };
        if starts_value {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

fn skip_whitespace(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|&byte| !is_whitespace(byte))
        .unwrap_or(bytes.len());
    &bytes[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(input: &[u8]) -> Confidence {
        JsonProbe.probe(input)
    }

    #[test]
    fn objects_and_arrays_are_weak() {
        for input in [
            &b"{"[..],
            b"{}",
            b"{\"a\": 1}",
            b" \t\r\n{",
            b"\xEF\xBB\xBF{}",
            b"\xEF\xBB\xBF  [1]",
            b"[]",
            b"[ ]",
            b"[1, 2]",
            b"[-1]",
            b"[\"a\"]",
            b"[{}]",
            b"[[1]]",
            b"[ [ [] ] ]",
            b"[true]",
            b"[false, 1]",
            b"[null ]",
            b"[\n  true\n]",
            b"[true",
        ] {
            assert_eq!(probe(input), Confidence::Weak, "{:?}", input.escape_ascii());
        }
    }

    #[test]
    fn toml_tables_and_other_text_are_no() {
        for input in [
            &b""[..],
            b"   ",
            b"[",
            b"[table]",
            b"[ table ]",
            b"[[products]]",
            b"[truex]",
            b"[nullable]",
            b"[false-friends]",
            b"key = \"value\"\n[table]",
            b"\"top-level string\"",
            b"42",
            b"true",
            b"# comment\n{}",
            b"a: 1",
            b"<?xml version=\"1.0\"?>",
            b"\xEF\xBB\xBF",
        ] {
            assert_eq!(probe(input), Confidence::No, "{:?}", input.escape_ascii());
        }
    }

    #[test]
    fn nul_bytes_and_invalid_utf8_are_no() {
        assert_eq!(probe(b"{\"a\": \"\0\"}"), Confidence::No);
        assert_eq!(probe(b"[\0]"), Confidence::No);
        // UTF-16LE and UTF-16BE `{}`.
        assert_eq!(probe(b"{\0}\0"), Confidence::No);
        assert_eq!(probe(b"\0{\0}"), Confidence::No);
        assert_eq!(probe(b"{\"a\": \"\xFF\"}"), Confidence::No);
        assert_eq!(probe(b"[\"\xC3\"]"), Confidence::No);
        // A character cut short at the very end of a short input is invalid too.
        assert_eq!(probe(b"[\"\xC3"), Confidence::No);
    }

    #[test]
    fn only_the_head_is_checked() {
        // A three-byte character cut by the end of the head is fine.
        let mut long = b"[\"".to_vec();
        long.extend("€".repeat(400).as_bytes());
        long.extend(b"\"]");
        assert!(std::str::from_utf8(&long[..HEAD]).is_err());
        assert_eq!(probe(&long), Confidence::Weak);
        // Bad bytes after the head are the decoder's business.
        let mut tail = b"[".to_vec();
        tail.extend([b' '; HEAD]);
        tail.extend(b"\xFF\0]");
        assert_eq!(probe(&tail), Confidence::No, "only whitespace in the head");
        let mut tail = b"[1".to_vec();
        tail.extend([b' '; HEAD]);
        tail.extend(b"\xFF\0]");
        assert_eq!(probe(&tail), Confidence::Weak);
    }
}
