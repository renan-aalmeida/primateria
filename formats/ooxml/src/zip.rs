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
        let eocd = (earliest..=input.len().saturating_sub(22))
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
