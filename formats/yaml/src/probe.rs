use midas_core::{Confidence, Probe};

/// The probe reads this much of the input.
const HEAD: usize = 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct YamlProbe;

impl Probe for YamlProbe {
    /// `Weak` when the first 1 KiB is UTF-8 without NUL bytes (a character
    /// cut by the 1 KiB mark is fine), else `No`. YAML has no magic and reads
    /// almost any text, so the wiring registers it last among data formats.
    /// Empty input is `No`: claiming it would turn "unknown format" into a
    /// class mismatch for every empty file.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.is_empty() {
            return Confidence::No;
        }
        let head = &input[..input.len().min(HEAD)];
        let utf8 = match std::str::from_utf8(head) {
            Ok(_) => true,
            Err(err) => err.error_len().is_none() && input.len() > HEAD,
        };
        if utf8 && !head.contains(&0) {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_text_is_weak() {
        for input in [
            &b"a: 1\n"[..],
            b"{\"a\": 1}",
            b"a,b\n1,2\n",
            "ü: ö".as_bytes(),
        ] {
            assert_eq!(YamlProbe.probe(input), Confidence::Weak, "{input:?}");
        }
        // A two-byte character cut by the 1 KiB mark.
        let mut cut = vec![b'a'; HEAD - 1];
        cut.extend_from_slice("é".as_bytes());
        assert_eq!(YamlProbe.probe(&cut), Confidence::Weak);
    }

    #[test]
    fn nul_or_invalid_utf8_is_no() {
        assert_eq!(YamlProbe.probe(b""), Confidence::No);
        assert_eq!(YamlProbe.probe(b"a: 1\0"), Confidence::No);
        assert_eq!(YamlProbe.probe(b"a: \xFF"), Confidence::No);
        assert_eq!(YamlProbe.probe(b"a\xC3"), Confidence::No);
        assert_eq!(
            YamlProbe.probe(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
            Confidence::No
        );
        assert_eq!(YamlProbe.probe(b"\xFF\xFEa\0:\0"), Confidence::No);
        // Only the head is read: a NUL past 1 KiB is not seen.
        let mut late = vec![b'a'; HEAD];
        late.push(0);
        assert_eq!(YamlProbe.probe(&late), Confidence::Weak);
    }
}
