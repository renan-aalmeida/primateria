use primateria_core::{Confidence, Probe};

use crate::dir;

#[derive(Debug, Default, Clone, Copy)]
pub struct IcoProbe;

impl Probe for IcoProbe {
    /// `Certain` when the `ICONDIR` has reserved 0, type 1 (ICO) or 2 (CUR),
    /// a count of at least 1, and every directory entry's `offset + size` lies
    /// inside the input. `Weak` when only that 6-byte header matches. `No`
    /// otherwise.
    fn probe(&self, input: &[u8]) -> Confidence {
        let Some((kind, count)) = dir::header(input) else {
            return Confidence::No;
        };
        let inside = dir::entries(input, kind, count)
            .is_some_and(|mut entries| entries.all(|entry| entry.payload(input).is_some()));
        if inside {
            Confidence::Certain
        } else {
            Confidence::Weak
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `ICONDIR` of `kind` with one entry pointing at `size` bytes at `offset`,
    /// followed by `trailing` zero bytes.
    fn one_entry(kind: u16, offset: u32, size: u32, trailing: usize) -> Vec<u8> {
        let mut bytes = vec![0, 0];
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&offset.to_le_bytes());
        bytes.resize(bytes.len() + trailing, 0);
        bytes
    }

    #[test]
    fn icon_and_cursor_with_entries_inside_the_input_are_certain() {
        for kind in [1, 2] {
            assert_eq!(
                IcoProbe.probe(&one_entry(kind, 22, 4, 4)),
                Confidence::Certain,
                "type {kind}"
            );
        }
    }

    #[test]
    fn entry_ending_exactly_at_the_input_end_is_certain() {
        let bytes = one_entry(1, 22, 4, 4);
        assert_eq!(bytes.len(), 26);
        assert_eq!(IcoProbe.probe(&bytes), Confidence::Certain);
    }

    #[test]
    fn matching_header_with_bad_entries_is_weak() {
        // Payload one byte past the end.
        assert_eq!(IcoProbe.probe(&one_entry(1, 22, 5, 4)), Confidence::Weak);
        // Offset past the end, and an offset + size that overflows u32.
        assert_eq!(IcoProbe.probe(&one_entry(1, 100, 0, 4)), Confidence::Weak);
        assert_eq!(
            IcoProbe.probe(&one_entry(1, u32::MAX, u32::MAX, 4)),
            Confidence::Weak
        );
        // The directory itself is cut short.
        assert_eq!(IcoProbe.probe(&[0, 0, 1, 0, 1, 0]), Confidence::Weak);
        assert_eq!(
            IcoProbe.probe(&one_entry(1, 22, 4, 4)[..21]),
            Confidence::Weak
        );
    }

    #[test]
    fn second_entry_out_of_bounds_is_weak() {
        let mut bytes = one_entry(1, 38, 4, 4);
        bytes[4] = 2;
        bytes.splice(
            22..22,
            [16, 16, 0, 0, 1, 0, 32, 0, 4, 0, 0, 0, 200, 0, 0, 0],
        );
        assert_eq!(IcoProbe.probe(&bytes), Confidence::Weak);
        bytes[34] = 38;
        assert_eq!(IcoProbe.probe(&bytes), Confidence::Certain);
    }

    #[test]
    fn other_headers_are_no() {
        assert_eq!(IcoProbe.probe(&[]), Confidence::No);
        assert_eq!(IcoProbe.probe(&[0, 0, 1, 0, 1]), Confidence::No);
        // Reserved not 0, type 0 or 3, count 0.
        assert_eq!(IcoProbe.probe(&[1, 0, 1, 0, 1, 0]), Confidence::No);
        assert_eq!(IcoProbe.probe(&[0, 0, 0, 0, 1, 0]), Confidence::No);
        assert_eq!(IcoProbe.probe(&[0, 0, 3, 0, 1, 0]), Confidence::No);
        assert_eq!(IcoProbe.probe(&[0, 0, 1, 0, 0, 0]), Confidence::No);
        assert_eq!(IcoProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
        assert_eq!(IcoProbe.probe(b"BM\x00\x00\x00\x00"), Confidence::No);
    }
}
