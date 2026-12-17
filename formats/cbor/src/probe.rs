use primateria_core::{Confidence, Limits, Probe};

/// The self-describe tag 55799 (RFC 8949 section 3.4.6).
const SELF_DESCRIBE: &[u8] = b"\xd9\xd9\xf7";

#[derive(Debug, Default, Clone, Copy)]
pub struct CborProbe;

impl Probe for CborProbe {
    /// `Certain` after the self-describe tag `d9 d9 f7`. Else `Weak` when the
    /// whole input is exactly one well-formed CBOR item by its heads and
    /// lengths (text is not checked for UTF-8), nested at most as deep as the
    /// default `max_data_depth`, and `No` otherwise. CBOR has no other magic,
    /// so it is registered after the text formats and MessagePack.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(SELF_DESCRIBE) {
            return Confidence::Certain;
        }
        let mut pos = 0;
        if skip(input, &mut pos, 0).is_some() && pos == input.len() {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

/// Moves `pos` past one item, without allocating. `None` when it does not fit.
fn skip(input: &[u8], pos: &mut usize, depth: u32) -> Option<()> {
    if depth > Limits::default().max_data_depth {
        return None;
    }
    let initial = *input.get(*pos)?;
    *pos += 1;
    let info = initial & 0x1f;
    let argument = match info {
        0..=23 => Some(u64::from(info)),
        24..=27 => {
            let width = 1usize << (info - 24);
            let bytes = input.get(*pos..*pos + width)?;
            *pos += width;
            Some(bytes.iter().fold(0, |n, &b| (n << 8) | u64::from(b)))
        }
        28..=30 => return None,
        _ => None,
    };
    let items = |pos: &mut usize, count: Option<u64>| -> Option<()> {
        match count {
            // Each item takes a byte, so a bad count runs out of input.
            Some(n) => (0..n).try_for_each(|_| skip(input, pos, depth + 1)),
            None => loop {
                if input.get(*pos)? == &0xff {
                    *pos += 1;
                    return Some(());
                }
                skip(input, pos, depth + 1)?;
            },
        }
    };
    match (initial >> 5, argument) {
        (0 | 1 | 7, Some(_)) => Some(()),
        (2 | 3, Some(len)) => {
            let end = pos.checked_add(usize::try_from(len).ok()?)?;
            (end <= input.len()).then(|| *pos = end)
        }
        // Chunks: definite strings of the same major type.
        (major @ (2 | 3), None) => loop {
            let next = *input.get(*pos)?;
            if next == 0xff {
                *pos += 1;
                return Some(());
            }
            if next >> 5 != major || next & 0x1f == 31 {
                return None;
            }
            skip(input, pos, depth + 1)?;
        },
        (4, count) => items(pos, count),
        (5, Some(n)) => items(pos, n.checked_mul(2)),
        (5, None) => items(pos, None),
        (6, Some(_)) => skip(input, pos, depth + 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(input: &[u8]) -> Confidence {
        CborProbe.probe(input)
    }

    #[test]
    fn self_described_input_is_certain() {
        assert_eq!(probe(b"\xd9\xd9\xf7\x80"), Confidence::Certain);
    }

    #[test]
    fn one_whole_item_is_weak() {
        for input in [
            &b"\x00"[..],
            b"\xa2\x61a\x01\x61b\x82\x02\x03",
            b"\xbf\x63Fun\xf5\x63Amt\x21\xff",
            b"\x9f\x01\x82\x02\x03\x9f\x04\x05\xff\xff",
            b"\x5f\x42\x01\x02\x43\x03\x04\x05\xff",
            b"\xc0\x74\x32\x30\x31\x33\x2d\x30\x33\x2d\x32\x31\x54\x32\x30\x3a\x30\x34\x3a\x30\x30\x5a",
            b"\xfb\x3f\xf1\x99\x99\x99\x99\x99\x9a",
        ] {
            assert_eq!(probe(input), Confidence::Weak, "{input:02x?}");
        }
    }

    #[test]
    fn anything_else_is_no() {
        let mut deep = vec![0x81; 200];
        deep.push(0x80);
        for input in [
            &b""[..],
            b"\x01\x02",
            b"\x83\x01\x02",
            b"\x9f\x01",
            b"\xff",
            b"\x1c",
            b"\x1f",
            b"\x5f\x61a\xff",
            b"\x9a\xff\xff\xff\xff",
            b"\x5b\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\x89PNG\r\n\x1a\n",
            &deep,
        ] {
            assert_eq!(probe(input), Confidence::No, "{input:02x?}");
        }
    }
}
