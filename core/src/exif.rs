//! Just enough of a TIFF-structured EXIF blob (`II`/`MM`, 42, IFD0) to read
//! and reset the Orientation tag. EXIF is ancillary: anything malformed reads
//! as "no orientation" and never fails a decode.

const ORIENTATION: u16 = 0x0112;
const SHORT: u16 = 3;

/// The Orientation (1..=8) in IFD0 of a TIFF-structured EXIF blob, as kept in
/// `Metadata::exif`. `None` when the tag is absent, is not one SHORT, is out of
/// range, or the blob is malformed.
pub fn orientation(exif: &[u8]) -> Option<u8> {
    let (at, big_endian) = find(exif)?;
    let value = read_u16(exif, at, big_endian)?;
    u8::try_from(value).ok().filter(|v| (1..=8).contains(v))
}

/// Sets the Orientation value to 1 when `find` locates it; otherwise leaves
/// `exif` alone.
pub(crate) fn reset_orientation(exif: &mut [u8]) {
    if let Some((at, big_endian)) = find(exif) {
        let one = if big_endian {
            1u16.to_be_bytes()
        } else {
            1u16.to_le_bytes()
        };
        if let Some(value) = exif.get_mut(at..at.saturating_add(2)) {
            value.copy_from_slice(&one);
        }
    }
}

/// Offset of the Orientation value and whether the blob is big-endian.
fn find(exif: &[u8]) -> Option<(usize, bool)> {
    let big_endian = match exif.get(..4)? {
        b"II*\0" => false,
        b"MM\0*" => true,
        _ => return None,
    };
    let ifd = usize::try_from(read_u32(exif, 4, big_endian)?).ok()?;
    let count = usize::from(read_u16(exif, ifd, big_endian)?);
    let first = ifd.checked_add(2)?;
    let end = first.checked_add(count.checked_mul(12)?)?;
    // The whole entry table must be in the blob; every offset below is then in range.
    exif.get(first..end)?;
    let entry = (0..count)
        .map(|i| first + i * 12)
        .find(|&entry| read_u16(exif, entry, big_endian) == Some(ORIENTATION))?;
    let well_formed = read_u16(exif, entry + 2, big_endian) == Some(SHORT)
        && read_u32(exif, entry + 4, big_endian) == Some(1);
    well_formed.then_some((entry + 8, big_endian))
}

fn read_u16(bytes: &[u8], at: usize, big_endian: bool) -> Option<u16> {
    let raw = *bytes.get(at..at.checked_add(2)?)?.first_chunk()?;
    Some(if big_endian {
        u16::from_be_bytes(raw)
    } else {
        u16::from_le_bytes(raw)
    })
}

fn read_u32(bytes: &[u8], at: usize, big_endian: bool) -> Option<u32> {
    let raw = *bytes.get(at..at.checked_add(4)?)?.first_chunk()?;
    Some(if big_endian {
        u32::from_be_bytes(raw)
    } else {
        u32::from_le_bytes(raw)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IFD0 at offset 8 with a Make entry (ASCII, out of line) and an
    /// Orientation entry of `kind`, `count` and `value`.
    fn blob(big_endian: bool, kind: u16, count: u32, value: u16) -> Vec<u8> {
        let u16b = |v: u16| {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u32b = |v: u32| {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let mut out = if big_endian {
            b"MM\0*".to_vec()
        } else {
            b"II*\0".to_vec()
        };
        out.extend(u32b(8));
        out.extend(u16b(2));
        out.extend(u16b(0x010F));
        out.extend(u16b(2));
        out.extend(u32b(6));
        out.extend(u32b(38));
        out.extend(u16b(ORIENTATION));
        out.extend(u16b(kind));
        out.extend(u32b(count));
        out.extend(u16b(value));
        out.extend([0, 0]);
        out.extend(u32b(0));
        out.extend(b"Midas\0");
        out
    }

    #[test]
    fn reads_all_eight_values_in_both_byte_orders() {
        for big_endian in [false, true] {
            for value in 1..=8 {
                assert_eq!(
                    orientation(&blob(big_endian, SHORT, 1, value)),
                    Some(value as u8),
                    "big endian {big_endian}, value {value}"
                );
            }
        }
    }

    #[test]
    fn hostile_blobs_are_none() {
        let valid = blob(false, SHORT, 1, 6);
        let with = |at: usize, bytes: &[u8]| {
            let mut out = valid.clone();
            out[at..at + bytes.len()].copy_from_slice(bytes);
            out
        };
        let cases: [(&str, Vec<u8>); 13] = [
            ("empty", Vec::new()),
            ("truncated byte order", b"II*".to_vec()),
            ("truncated ifd offset", b"II*\0\x08\0".to_vec()),
            ("wrong magic", with(2, &[43, 0])),
            ("mixed byte order", with(0, b"IM")),
            ("ifd offset past the end", with(4, &200u32.to_le_bytes())),
            ("ifd offset u32::MAX", with(4, &u32::MAX.to_le_bytes())),
            ("entry count past the end", with(8, &3u16.to_le_bytes())),
            ("wrong type", blob(false, 4, 1, 6)),
            ("count of two", blob(false, SHORT, 2, 6)),
            ("value 0", blob(true, SHORT, 1, 0)),
            ("value 9", blob(true, SHORT, 1, 9)),
            ("value 262", blob(false, SHORT, 1, 0x0106)),
        ];
        for (what, bytes) in cases {
            assert_eq!(orientation(&bytes), None, "{what}");
        }
        assert_eq!(orientation(&with(22, &0x0110u16.to_le_bytes())), None);
    }

    #[test]
    fn prefixes_and_byte_flips_never_panic() {
        for big_endian in [false, true] {
            let valid = blob(big_endian, SHORT, 1, 3);
            // The entry table ends at byte 34; any shorter prefix is malformed.
            for len in 0..valid.len() {
                let found = orientation(&valid[..len]);
                assert_eq!(found, (len >= 34).then_some(3), "prefix {len}");
                reset_orientation(&mut valid[..len].to_vec());
            }
            for at in 0..valid.len() {
                for byte in [0x00, 0x01, 0x7F, 0xFF] {
                    let mut flipped = valid.clone();
                    flipped[at] = byte;
                    let _ = orientation(&flipped);
                    reset_orientation(&mut flipped);
                }
            }
        }
    }

    #[test]
    fn reset_writes_one_in_place() {
        for big_endian in [false, true] {
            let mut bytes = blob(big_endian, SHORT, 1, 6);
            let before = bytes.clone();
            reset_orientation(&mut bytes);
            assert_eq!(orientation(&bytes), Some(1));
            let changed: Vec<usize> = (0..bytes.len())
                .filter(|&i| bytes[i] != before[i])
                .collect();
            assert_eq!(changed, vec![if big_endian { 31 } else { 30 }]);
        }
        let mut wrong_type = blob(false, 4, 1, 6);
        let before = wrong_type.clone();
        reset_orientation(&mut wrong_type);
        assert_eq!(wrong_type, before, "an unusable entry is left alone");
    }
}
