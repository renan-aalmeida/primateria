use midas_core::{Confidence, Probe};

use crate::chars::{is_name_start, is_space};

/// How much of the input the probe reads.
const HEAD: usize = 4096;

#[derive(Debug, Default, Clone, Copy)]
pub struct XmlProbe;

impl Probe for XmlProbe {
    /// Looks at the first 4 KiB. `No` when they hold a NUL byte or invalid
    /// UTF-8. After a UTF-8 BOM and whitespace: `Certain` on `<?xml` followed
    /// by whitespace; `Weak` on `<` followed by a name-start character, `<!--`
    /// or `<?`; `No` otherwise.
    fn probe(&self, input: &[u8]) -> Confidence {
        let head = &input[..input.len().min(HEAD)];
        if head.contains(&0) {
            return Confidence::No;
        }
        let text = match std::str::from_utf8(head) {
            Ok(text) => text,
            // A character cut by the end of the head is not an error.
            Err(err) if err.error_len().is_none() && head.len() < input.len() => {
                std::str::from_utf8(&head[..err.valid_up_to()]).unwrap_or_default()
            }
            Err(_) => return Confidence::No,
        };
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let text = text.trim_start_matches(is_space);
        if text
            .strip_prefix("<?xml")
            .is_some_and(|rest| rest.starts_with(is_space))
        {
            return Confidence::Certain;
        }
        if text.starts_with("<!--") || text.starts_with("<?") {
            return Confidence::Weak;
        }
        match text.strip_prefix('<').and_then(|rest| rest.chars().next()) {
            Some(c) if is_name_start(c) => Confidence::Weak,
            _ => Confidence::No,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(input: &[u8]) -> Confidence {
        XmlProbe.probe(input)
    }

    #[test]
    fn xml_declaration_is_certain() {
        assert_eq!(probe(b"<?xml version=\"1.0\"?><a/>"), Confidence::Certain);
        assert_eq!(probe(b"\xEF\xBB\xBF<?xml\tversion"), Confidence::Certain);
        assert_eq!(probe(b" \r\n\t<?xml\n"), Confidence::Certain);
    }

    #[test]
    fn markup_is_weak() {
        assert_eq!(probe(b"<a/>"), Confidence::Weak);
        assert_eq!(probe(b"  <svg:rect/>"), Confidence::Weak);
        assert_eq!(probe("<名前/>".as_bytes()), Confidence::Weak);
        assert_eq!(probe(b"<!-- note -->"), Confidence::Weak);
        assert_eq!(probe(b"<?pi?>"), Confidence::Weak);
        // No whitespace after `<?xml`: only a PI-like start.
        assert_eq!(probe(b"<?xml"), Confidence::Weak);
        assert_eq!(probe(b"<?xml-stylesheet href=\"a\"?>"), Confidence::Weak);
    }

    #[test]
    fn other_input_is_no() {
        for input in [
            &b""[..],
            b"   ",
            b"{\"a\": 1}",
            b"a,b\n1,2",
            b"<1a/>",
            b"< a/>",
            b"<!DOCTYPE html>",
            b"\x89PNG\r\n\x1a\n",
        ] {
            assert_eq!(probe(input), Confidence::No, "{input:?}");
        }
    }

    #[test]
    fn nul_or_invalid_utf8_is_no() {
        assert_eq!(probe(b"<?xml version=\"1.0\"?>\0"), Confidence::No);
        assert_eq!(probe(b"<a>\xFF</a>"), Confidence::No);
        assert_eq!(probe(b"<a>\xC3"), Confidence::No);
        // UTF-16 has NUL bytes in its ASCII.
        assert_eq!(probe(b"\xFF\xFE<\0?\0x\0m\0l\0 \0"), Confidence::No);
    }

    #[test]
    fn only_the_head_is_checked() {
        let mut input = b"<a>".to_vec();
        input.resize(HEAD - 1, b' ');
        // A two-byte character cut by the head's end is fine.
        input.extend_from_slice("é".as_bytes());
        assert_eq!(probe(&input), Confidence::Weak);
        input.push(0);
        assert_eq!(probe(&input), Confidence::Weak);
    }
}
