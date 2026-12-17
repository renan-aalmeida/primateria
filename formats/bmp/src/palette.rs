//! Palette sizing, BGR/BGRA entry reading and index lookup.

use primateria_core::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Palette {
    entries: Vec<[u8; 3]>,
}

impl Palette {
    /// `Corrupt("bmp: palette index out of range")` when `index >= entries.len()`.
    pub(crate) fn get(&self, index: usize) -> Result<[u8; 3]> {
        if index >= self.len() {
            return Err(Error::Corrupt("bmp: palette index out of range"));
        }
        Ok(self.entries[index])
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Reads `bfOffBits`-bounded palette entries starting at `offset`.
///
/// `colors_used > 1 << bpp` is `Corrupt("bmp: invalid palette size")`; entries
/// running past `end` or past the input are `Corrupt("bmp: truncated data")`.
/// `colors_used == 0` means `1 << bpp` entries. `entry_size` is 3 (core) or 4;
/// a 4-byte entry's fourth byte is ignored.
pub(crate) fn read_palette(
    input: &[u8],
    offset: usize,
    entry_size: usize,
    bpp: u16,
    colors_used: u32,
    end: usize,
) -> Result<Palette> {
    let maximum = 1u64 << bpp;
    if u64::from(colors_used) > maximum {
        return Err(Error::Corrupt("bmp: invalid palette size"));
    }
    let count = if colors_used == 0 {
        maximum
    } else {
        u64::from(colors_used)
    };
    let bytes = count
        .checked_mul(entry_size as u64)
        .ok_or(Error::Corrupt("bmp: truncated data"))?;
    let palette_end = (offset as u64)
        .checked_add(bytes)
        .ok_or(Error::Corrupt("bmp: truncated data"))?;
    if palette_end > end as u64 || palette_end > input.len() as u64 {
        return Err(Error::Corrupt("bmp: truncated data"));
    }

    let count = count as usize;
    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let start = offset + index * entry_size;
        entries.push([input[start + 2], input[start + 1], input[start]]);
    }
    Ok(Palette { entries })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_four_byte_entries() {
        let input = [0u8, 0, 255, 0];
        let palette = read_palette(&input, 0, 4, 8, 1, 4).expect("palette");
        assert_eq!(palette.get(0).expect("entry"), [255, 0, 0]);
    }

    #[test]
    fn reads_three_byte_core_entries() {
        let input = [1u8, 2, 3, 4, 5, 6];
        let palette = read_palette(&input, 0, 3, 8, 2, 6).expect("palette");
        assert_eq!(palette.get(0).expect("entry"), [3, 2, 1]);
        assert_eq!(palette.get(1).expect("entry"), [6, 5, 4]);
    }

    #[test]
    fn default_count_is_one_shift_bpp() {
        let input = [0u8; 8];
        let palette = read_palette(&input, 0, 4, 1, 0, 8).expect("palette");
        assert_eq!(palette.len(), 2);
    }

    #[test]
    fn explicit_count_is_honoured() {
        let input = [0u8; 12];
        let palette = read_palette(&input, 0, 4, 8, 3, 12).expect("palette");
        assert_eq!(palette.len(), 3);
    }

    #[test]
    fn count_above_one_shift_bpp_is_invalid() {
        assert!(matches!(
            read_palette(&[0u8; 12], 0, 4, 1, 3, 12),
            Err(Error::Corrupt("bmp: invalid palette size"))
        ));
    }

    #[test]
    fn truncated_palette_is_truncated_data() {
        assert!(matches!(
            read_palette(&[0u8; 4], 0, 4, 8, 2, 4),
            Err(Error::Corrupt("bmp: truncated data"))
        ));
    }

    #[test]
    fn palette_past_end_is_truncated_data() {
        assert!(matches!(
            read_palette(&[0u8; 8], 0, 4, 8, 2, 4),
            Err(Error::Corrupt("bmp: truncated data"))
        ));
    }

    #[test]
    fn lookup_returns_bgr() {
        let input = [10u8, 20, 30, 40];
        let palette = read_palette(&input, 0, 4, 8, 1, 4).expect("palette");
        assert_eq!(palette.get(0).expect("entry"), [30, 20, 10]);
    }

    #[test]
    fn lookup_past_palette_is_out_of_range() {
        let palette = read_palette(&[0u8; 4], 0, 4, 8, 1, 4).expect("palette");
        assert!(matches!(
            palette.get(1),
            Err(Error::Corrupt("bmp: palette index out of range"))
        ));
    }
}
