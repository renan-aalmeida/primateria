//! BSON has no magic number: the probe walks the first document's structure.

use primateria_core::{Confidence, Probe};

/// Documents nested deeper than this are not walked: the probe says `No`.
const MAX_DEPTH: u32 = 64;

#[derive(Debug, Default, Clone, Copy)]
pub struct BsonProbe;

impl Probe for BsonProbe {
    /// `Certain` when the input starts with a document whose length, element
    /// types, keys and value sizes all agree, and that document ends the input
    /// or is followed by another document's plausible length; `No` otherwise.
    fn probe(&self, input: &[u8]) -> Confidence {
        let Some(end) = walk(input, 0, 0) else {
            return Confidence::No;
        };
        let next = input
            .get(end..end + 4)
            .map(|len| i32::from_le_bytes(len.try_into().expect("4 bytes")));
        let follows = match next {
            None => end == input.len(),
            Some(len) => len >= 5 && usize::try_from(len).is_ok_and(|len| len <= input.len() - end),
        };
        if follows {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

fn int32(input: &[u8], at: usize) -> Option<usize> {
    let bytes = input.get(at..at.checked_add(4)?)?;
    usize::try_from(i32::from_le_bytes(bytes.try_into().ok()?)).ok()
}

/// Past a NUL-terminated key at `at`, within `end`.
fn cstring(input: &[u8], at: usize, end: usize) -> Option<usize> {
    let len = input.get(at..end)?.iter().position(|&b| b == 0)?;
    Some(at + len + 1)
}

/// Where the document at `at` ends, if its structure holds together.
fn walk(input: &[u8], at: usize, depth: u32) -> Option<usize> {
    if depth > MAX_DEPTH {
        return None;
    }
    let len = int32(input, at)?;
    let end = at.checked_add(len)?;
    if len < 5 || end > input.len() || input[end - 1] != 0 {
        return None;
    }
    let mut pos = at + 4;
    loop {
        let kind = *input.get(pos)?;
        pos += 1;
        if kind == 0 {
            return (pos == end).then_some(end);
        }
        pos = cstring(input, pos, end - 1)?;
        let size = match kind {
            0x01 | 0x09 | 0x11 | 0x12 => 8,
            0x02 | 0x0D | 0x0E => 4 + int32(input, pos)?,
            0x03 | 0x04 => walk(input, pos, depth + 1)? - pos,
            0x05 => 5 + int32(input, pos)?,
            0x06 | 0x0A | 0x7F | 0xFF => 0,
            0x07 => 12,
            0x08 => 1,
            0x10 => 4,
            0x13 => 16,
            0x0B => {
                let after = cstring(input, cstring(input, pos, end)?, end)?;
                after - pos
            }
            0x0C => 4 + int32(input, pos)? + 12,
            0x0F => int32(input, pos)?,
            _ => return None,
        };
        pos = pos.checked_add(size)?;
        if pos >= end {
            return None;
        }
    }
}
