//! Just enough ZIP (PKWARE APPNOTE 6.3) to read an Office package: the
//! central directory, and stored or deflated members.

use primateria_core::{Error, Limits, Result};

const EOCD: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

fn corrupt(message: &'static str) -> Error {
    Error::Corrupt(message)
}

fn u16_at(input: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(input.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(input: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(input.get(at..at + 4)?.try_into().ok()?))
}

struct Entry<'a> {
    name: &'a [u8],
    method: u16,
    flags: u16,
    compressed: usize,
    size: usize,
    local: usize,
}

pub(crate) struct Archive<'a> {
    input: &'a [u8],
    entries: Vec<Entry<'a>>,
}

impl<'a> Archive<'a> {
    /// Reads the central directory. `Corrupt("zip: ...")` when there is none
    /// or it runs past the input; `UnsupportedFeature("zip: ZIP64")` for
    /// archives over 4 GiB or 65535 members.
    pub(crate) fn open(input: &'a [u8]) -> Result<Self> {
        // The end record is 22 bytes plus a comment of up to 65535.
        let earliest = input.len().saturating_sub(22 + 65_535);
        let last = input
            .len()
            .checked_sub(22)
            .ok_or(corrupt("zip: no end of central directory"))?;
        let eocd = (earliest..=last)
            .rev()
            .find(|&at| u32_at(input, at) == Some(EOCD))
            .ok_or(corrupt("zip: no end of central directory"))?;
        let count = u16_at(input, eocd + 10).expect("in the end record");
        let offset = u32_at(input, eocd + 16).expect("in the end record");
        if count == u16::MAX || offset == u32::MAX {
            return Err(Error::UnsupportedFeature("zip: ZIP64"));
        }
        let mut at = offset as usize;
        let mut entries = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            let field = |offset: usize| {
                u32_at(input, at + offset).ok_or(corrupt("zip: truncated central directory"))
            };
            if field(0)? != CENTRAL {
                return Err(corrupt("zip: bad central directory entry"));
            }
            let short = |offset: usize| {
                u16_at(input, at + offset)
                    .map(usize::from)
                    .ok_or(corrupt("zip: truncated central directory"))
            };
            let (name_len, extra_len, comment_len) = (short(28)?, short(30)?, short(32)?);
            let (compressed, size, local) = (field(20)?, field(24)?, field(42)?);
            if compressed == u32::MAX || size == u32::MAX || local == u32::MAX {
                return Err(Error::UnsupportedFeature("zip: ZIP64"));
            }
            let name = input
                .get(at + 46..at + 46 + name_len)
                .ok_or(corrupt("zip: truncated central directory"))?;
            entries.push(Entry {
                name,
                method: short(10)? as u16,
                flags: short(8)? as u16,
                compressed: compressed as usize,
                size: size as usize,
                local: local as usize,
            });
            at += 46 + name_len + extra_len + comment_len;
        }
        Ok(Self { input, entries })
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.name == name.as_bytes())
    }

    /// The member `name`, inflated; `None` when there is no such member.
    /// Its stated size counts against `check_input_len` before inflating, and
    /// inflation stops there, so a small archive cannot claim a huge output.
    pub(crate) fn read(&self, name: &str, limits: &Limits) -> Result<Option<Vec<u8>>> {
        let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.name == name.as_bytes())
        else {
            return Ok(None);
        };
        if entry.flags & 1 != 0 {
            return Err(Error::UnsupportedFeature("zip: encrypted member"));
        }
        limits.check_input_len(entry.size)?;
        let at = entry.local;
        if u32_at(self.input, at) != Some(LOCAL) {
            return Err(corrupt("zip: bad local header"));
        }
        let name_len =
            usize::from(u16_at(self.input, at + 26).ok_or(corrupt("zip: truncated member"))?);
        let extra_len =
            usize::from(u16_at(self.input, at + 28).ok_or(corrupt("zip: truncated member"))?);
        let start = at + 30 + name_len + extra_len;
        let data = self
            .input
            .get(start..start + entry.compressed)
            .ok_or(corrupt("zip: truncated member"))?;
        let bytes = match entry.method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, entry.size)
                .map_err(|_| corrupt("zip: bad deflate data"))?,
            _ => return Err(Error::UnsupportedFeature("zip: compression method")),
        };
        if bytes.len() != entry.size {
            return Err(corrupt("zip: member size mismatch"));
        }
        Ok(Some(bytes))
    }
}

/// A ZIP archive of `parts` in order, each deflated, dated 1980-01-01 so the
/// same parts give the same bytes. `UnsupportedFeature` past 4 GiB or 65534
/// parts, which need ZIP64.
pub(crate) fn write<N: AsRef<str>>(parts: &[(N, Vec<u8>)]) -> Result<Vec<u8>> {
    const TOO_BIG: Error = Error::UnsupportedFeature("zip: archive over 4 GiB (ZIP64)");
    const DOS_DATE: u16 = (1 << 5) | 1;
    let fit = |n: usize| u32::try_from(n).map_err(|_| TOO_BIG);
    if parts.len() >= usize::from(u16::MAX) {
        return Err(Error::UnsupportedFeature("zip: over 65534 members (ZIP64)"));
    }
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in parts {
        let name = name.as_ref();
        // OpenDocument and EPUB readers want `mimetype` stored, uncompressed.
        let stored = name == "mimetype";
        let packed = if stored {
            data.clone()
        } else {
            miniz_oxide::deflate::compress_to_vec(data, 6)
        };
        let (crc, size, packed_size, offset) = (
            crc32(data),
            fit(data.len())?,
            fit(packed.len())?,
            fit(out.len())?,
        );
        // Fields from "version needed" to the extra field's length, shared
        // by the local and the central header.
        let mut common = Vec::with_capacity(26);
        common.extend_from_slice(&20u16.to_le_bytes()); // version needed: 2.0
        common.extend_from_slice(&0u16.to_le_bytes()); // flags
        common.extend_from_slice(&(if stored { 0u16 } else { 8 }).to_le_bytes()); // store or deflate
        common.extend_from_slice(&0u16.to_le_bytes()); // time
        common.extend_from_slice(&DOS_DATE.to_le_bytes());
        common.extend_from_slice(&crc.to_le_bytes());
        common.extend_from_slice(&packed_size.to_le_bytes());
        common.extend_from_slice(&size.to_le_bytes());
        common.extend_from_slice(&(name.len() as u16).to_le_bytes());
        common.extend_from_slice(&0u16.to_le_bytes()); // extra field
        out.extend_from_slice(&LOCAL.to_le_bytes());
        out.extend_from_slice(&common);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);
        central.extend_from_slice(&CENTRAL.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&common);
        central.extend_from_slice(&[0; 6]); // comment length, disk, internal attributes
        central.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let (central_at, central_len, count) =
        (fit(out.len())?, fit(central.len())?, parts.len() as u16);
    out.extend_from_slice(&central);
    out.extend_from_slice(&EOCD.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // disk numbers
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&central_at.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment
    fit(out.len())?;
    Ok(out)
}

/// CRC-32 (ISO 3309), as ZIP stores it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn crc_of_the_check_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn written_archives_read_back() {
        let parts = [("a.xml", b"<a/>".to_vec()), ("dir/b.txt", vec![7; 5000])];
        let zip = write(&parts).unwrap();
        let archive = Archive::open(&zip).unwrap();
        for (name, data) in &parts {
            assert_eq!(
                archive.read(name, &Limits::default()).unwrap().as_ref(),
                Some(data)
            );
        }
        assert_eq!(write(&parts).unwrap(), zip);
    }

    #[test]
    fn an_end_record_signature_alone_is_corrupt() {
        // Found by cargo-fuzz: the signature without the record after it.
        for input in [&b"PK\x05\x06"[..], b"PK\x05\x06\0\0\0\0\0\0\x01\0"] {
            assert!(matches!(Archive::open(input), Err(Error::Corrupt(_))));
        }
    }
}
