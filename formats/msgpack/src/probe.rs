use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct MsgpackProbe;

impl Probe for MsgpackProbe {
    /// `Weak` when the whole input is exactly one well-formed MessagePack
    /// value by its markers and lengths (text is not checked for UTF-8), else
    /// `No`. MessagePack has no magic, and most single bytes are a value, so
    /// it is registered after the text formats: a short text file stays text.
    /// Without allocating, the walk stops at the first marker or length that
    /// does not fit.
    fn probe(&self, input: &[u8]) -> Confidence {
        if is_one_value(input) {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

fn is_one_value(input: &[u8]) -> bool {
    let mut pos = 0;
    // Values still to read: containers add their items to it.
    let mut pending: u64 = 1;
    while pending > 0 {
        let Some(&marker) = input.get(pos) else {
            return false;
        };
        pos += 1;
        pending -= 1;
        let mut len = |width: usize| -> Option<u64> {
            let bytes = input.get(pos..pos + width)?;
            pos += width;
            Some(bytes.iter().fold(0, |len, &b| (len << 8) | u64::from(b)))
        };
        // Payload bytes to skip and items to add.
        let (skip, items) = match marker {
            0x00..=0x7f | 0xc0 | 0xc2 | 0xc3 | 0xe0..=0xff => (0, 0),
            0x80..=0x8f => (0, 2 * u64::from(marker & 0x0f)),
            0x90..=0x9f => (0, u64::from(marker & 0x0f)),
            0xa0..=0xbf => (u64::from(marker & 0x1f), 0),
            0xc1 => return false,
            0xc4 | 0xd9 => (len(1).unwrap_or(u64::MAX), 0),
            0xc5 | 0xda => (len(2).unwrap_or(u64::MAX), 0),
            0xc6 | 0xdb => (len(4).unwrap_or(u64::MAX), 0),
            // ext 8/16/32: a length, then the type byte and the data.
            0xc7 => (len(1).map_or(u64::MAX, |n| n + 1), 0),
            0xc8 => (len(2).map_or(u64::MAX, |n| n + 1), 0),
            0xc9 => (len(4).map_or(u64::MAX, |n| n + 1), 0),
            0xcc | 0xd0 => (1, 0),
            0xcd | 0xd1 => (2, 0),
            0xca | 0xce | 0xd2 => (4, 0),
            0xcb | 0xcf | 0xd3 => (8, 0),
            // fixext 1/2/4/8/16: the type byte and the data.
            0xd4..=0xd8 => (1 + (1 << (marker - 0xd4)), 0),
            0xdc => (0, len(2).unwrap_or(u64::MAX)),
            0xdd => (0, len(4).unwrap_or(u64::MAX)),
            0xde => (0, len(2).map_or(u64::MAX, |n| 2 * n)),
            0xdf => (0, len(4).map_or(u64::MAX, |n| 2 * n)),
        };
        let left = (input.len() - pos.min(input.len())) as u64;
        if skip > left {
            return false;
        }
        pos += skip as usize;
        pending = pending.saturating_add(items);
        // Every item takes at least one byte.
        if pending > left - skip {
            return false;
        }
    }
    pos == input.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(input: &[u8]) -> Confidence {
        MsgpackProbe.probe(input)
    }

    #[test]
    fn one_whole_value_is_weak() {
        for input in [
            &b"\x82\xa7compact\xc3\xa6schema\x00"[..],
            b"\x00",
            b"\xc0",
            b"\x93\x01\xa1a\x90",
            b"\xdc\x00\x02\xc2\xc3",
            b"\xc4\x02\x00\x01",
            b"\xcb\x3f\xf8\x00\x00\x00\x00\x00\x00",
            b"\xd6\xff\x00\x00\x00\x00",
            b"\xc7\x01\x05\x00",
        ] {
            assert_eq!(probe(input), Confidence::Weak, "{input:02x?}");
        }
    }

    #[test]
    fn anything_else_is_no() {
        for input in [
            &b""[..],
            b"\x01\x02",
            b"{\"a\": 1}",
            b"\x89PNG\r\n\x1a\n",
            b"RIFF\x24\x00\x00\x00WAVE",
            b"\xc1",
            b"\x92\x01",
            b"\xa5abc",
            b"\xdd\xff\xff\xff\xff",
            b"\xdf\xff\xff\xff\xff\x00",
            b"\xc6\xff\xff\xff\xff",
            b"\xcb\x00",
        ] {
            assert_eq!(probe(input), Confidence::No, "{input:02x?}");
        }
    }
}
