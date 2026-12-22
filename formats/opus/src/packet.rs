//! What is in an Opus packet (RFC 6716, section 3).

use primateria_core::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    Silk,
    /// SILK up to 8 kHz and CELT above.
    Hybrid,
    Celt,
}

/// What all frames of a packet have in common.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Kind {
    pub(crate) mode: Mode,
    /// The sample rate of SILK, in kHz.
    pub(crate) rate: usize,
    /// CELT's bands end here.
    pub(crate) end: usize,
    /// Samples in a frame, at 48 kHz.
    pub(crate) len: usize,
    pub(crate) channels: usize,
}

impl Kind {
    fn new(first: u8) -> Self {
        let config = usize::from(first >> 3);
        let (mode, rate, end, len) = match config {
            0..12 => {
                let (rate, end) = [(8, 13), (12, 17), (16, 17)][config >> 2];
                (Mode::Silk, rate, end, [480, 960, 1920, 2880][config & 3])
            }
            12..16 => (
                Mode::Hybrid,
                16,
                [19, 21][config >> 1 & 1],
                480 << (config & 1),
            ),
            _ => (
                Mode::Celt,
                0,
                [13, 17, 19, 21][config >> 2 & 3],
                120 << (config & 3),
            ),
        };
        Kind {
            mode,
            rate,
            end,
            len,
            channels: 1 + usize::from(first >> 2 & 1),
        }
    }
}

/// The frames of a packet.
#[derive(Debug, PartialEq)]
pub(crate) struct Frames<'a> {
    pub(crate) kind: Kind,
    pub(crate) data: Vec<&'a [u8]>,
}

impl Frames<'_> {
    /// Samples in the packet, at 48 kHz.
    pub(crate) fn len(&self) -> usize {
        self.kind.len * self.data.len()
    }
}

/// Splits a packet into its frames. `Corrupt("opus: bad packet")` when they do
/// not fit in it.
pub(crate) fn frames(packet: &[u8]) -> Result<Frames<'_>> {
    split(packet).ok_or(Error::Corrupt("opus: bad packet"))
}

fn split(packet: &[u8]) -> Option<Frames<'_>> {
    let (&first, mut rest) = packet.split_first()?;
    let kind = Kind::new(first);
    // Sizes of the frames but the last, when they are not all the same.
    let mut sizes = Vec::new();
    let mut count = 1;
    match first & 3 {
        0 => {}
        1 => count = 2,
        2 => sizes.push(size(&mut rest)?),
        _ => {
            let head = byte(&mut rest)?;
            count = usize::from(head & 63);
            if count == 0 || count * kind.len > 5760 {
                return None;
            }
            if head & 64 != 0 {
                let mut padding = 0;
                loop {
                    let more = byte(&mut rest)?;
                    padding += usize::from(more.min(254));
                    if more < 255 {
                        break;
                    }
                }
                rest = &rest[..rest.len().checked_sub(padding)?];
            }
            if head & 128 != 0 {
                for _ in 1..count {
                    sizes.push(size(&mut rest)?);
                }
                count = 1;
            }
        }
    }
    let mut data = Vec::with_capacity(sizes.len() + count);
    for size in sizes {
        let (frame, after) = rest.split_at_checked(size)?;
        data.push(frame);
        rest = after;
    }
    if rest.len() % count != 0 || rest.len() / count > 1275 {
        return None;
    }
    let size = rest.len() / count;
    data.extend((0..count).map(|i| &rest[i * size..][..size]));
    Some(Frames { kind, data })
}

fn byte(rest: &mut &[u8]) -> Option<u8> {
    let (&first, after) = rest.split_first()?;
    *rest = after;
    Some(first)
}

/// A frame's size, in one byte or two.
fn size(rest: &mut &[u8]) -> Option<usize> {
    let first = usize::from(byte(rest)?);
    Some(match first {
        252.. => first + 4 * usize::from(byte(rest)?),
        _ => first,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_holds_frames_in_four_ways() {
        let of = |packet: &[u8]| frames(packet).map(|f| f.data.concat().len() * 100 + f.data.len());
        // One frame; it may be empty.
        assert_eq!(of(&[0]).unwrap(), 1);
        assert_eq!(of(&[0, 1, 2, 3]).unwrap(), 301);
        // Two of the same size.
        assert_eq!(frames(&[1, 1, 2, 3, 4]).unwrap().data, [[1, 2], [3, 4]]);
        assert!(frames(&[1, 1, 2, 3]).is_err());
        // Two of their own sizes.
        let two = frames(&[2, 1, 7, 8, 9]).unwrap();
        assert_eq!(two.data, [&[7][..], &[8, 9]]);
        assert!(frames(&[2, 4, 7, 8, 9]).is_err());
        assert!(frames(&[2]).is_err());
        let long = [&[2, 252, 1][..], &[5; 256], &[6]].concat();
        assert_eq!(frames(&long).unwrap().data[0], [5; 256]);
        // Any number: all of one size, then with sizes and two bytes of padding.
        assert_eq!(frames(&[3, 3, 1, 2, 3]).unwrap().data, [[1], [2], [3]]);
        let three = frames(&[3, 0xC3, 2, 1, 0, 7, 8, 9, 0, 0]).unwrap();
        assert_eq!(three.data, [&[7][..], &[], &[8, 9]]);
        // None, and more than 120 ms.
        assert!(frames(&[3, 0]).is_err());
        assert!(frames(&[3, 13]).is_err());
        assert!(frames(&[3, 12]).is_ok());
        assert!(frames(&[]).is_err());
        assert!(frames(&[&[0][..], &[0; 1276]].concat()).is_err());
    }

    #[test]
    fn the_first_byte_says_what_the_frames_are() {
        let of = |config: u8| {
            let kind = Kind::new(config << 3);
            (kind.mode, kind.rate, kind.end, kind.len)
        };
        assert_eq!(of(0), (Mode::Silk, 8, 13, 480));
        assert_eq!(of(7), (Mode::Silk, 12, 17, 2880));
        assert_eq!(of(9), (Mode::Silk, 16, 17, 960));
        assert_eq!(of(12), (Mode::Hybrid, 16, 19, 480));
        assert_eq!(of(15), (Mode::Hybrid, 16, 21, 960));
        assert_eq!(of(16), (Mode::Celt, 0, 13, 120));
        assert_eq!(of(31), (Mode::Celt, 0, 21, 960));
        assert_eq!(Kind::new(4).channels, 2);
    }
}
