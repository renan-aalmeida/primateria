//! Bitfield mask validation and channel extraction.

use primateria_core::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChannelMask {
    pub shift: u32,
    pub len: u32,
}

impl ChannelMask {
    /// Zero mask, a non-contiguous mask, or one that does not fit in
    /// `pixel_bits` is `Corrupt("bmp: invalid colour masks")`.
    pub(crate) fn from_mask(mask: u32, pixel_bits: u32) -> Result<Self> {
        let candidate = ChannelMask {
            shift: mask.trailing_zeros(),
            len: mask.count_ones(),
        };
        if candidate.is_zero() {
            return Err(Error::Corrupt("bmp: invalid colour masks"));
        }
        if u64::from(mask >> candidate.shift) != (1u64 << candidate.len) - 1 {
            return Err(Error::Corrupt("bmp: invalid colour masks"));
        }
        if candidate.shift + candidate.len > pixel_bits {
            return Err(Error::Corrupt("bmp: invalid colour masks"));
        }
        Ok(candidate)
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.len == 0
    }

    /// `(v * 255 + (2^len - 1) / 2) / (2^len - 1)` in `u64`, clamped to 255.
    pub(crate) fn extract(&self, word: u32) -> u8 {
        let max = (1u64 << self.len) - 1;
        let value = u64::from((word >> self.shift) & (max as u32));
        ((value * 255 + max / 2) / max).min(255) as u8
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Masks {
    pub red: ChannelMask,
    pub green: ChannelMask,
    pub blue: ChannelMask,
    pub alpha: Option<ChannelMask>,
}

/// `Corrupt("bmp: invalid colour masks")` when any RGB mask is zero, when two
/// RGB masks overlap, or from any per-mask rule above. A zero alpha mask
/// yields `alpha: None`; a non-zero one is validated like an RGB mask.
pub(crate) fn from_masks(
    red: u32,
    green: u32,
    blue: u32,
    alpha: u32,
    pixel_bits: u32,
) -> Result<Masks> {
    if red & green != 0 || red & blue != 0 || green & blue != 0 {
        return Err(Error::Corrupt("bmp: invalid colour masks"));
    }
    Ok(Masks {
        red: ChannelMask::from_mask(red, pixel_bits)?,
        green: ChannelMask::from_mask(green, pixel_bits)?,
        blue: ChannelMask::from_mask(blue, pixel_bits)?,
        alpha: if alpha == 0 {
            None
        } else {
            Some(ChannelMask::from_mask(alpha, pixel_bits)?)
        },
    })
}

/// `0x7C00/0x03E0/0x001F`, no alpha.
pub(crate) fn rgb555() -> Masks {
    Masks {
        red: ChannelMask { shift: 10, len: 5 },
        green: ChannelMask { shift: 5, len: 5 },
        blue: ChannelMask { shift: 0, len: 5 },
        alpha: None,
    }
}

/// `0x00FF0000/0x0000FF00/0x000000FF`, no alpha (32-bpp `BI_RGB` stays opaque).
pub(crate) fn rgb888() -> Masks {
    Masks {
        red: ChannelMask { shift: 16, len: 8 },
        green: ChannelMask { shift: 8, len: 8 },
        blue: ChannelMask { shift: 0, len: 8 },
        alpha: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_contiguous_mask() {
        for mask in [0x0F0F_0F0Fu32, 0x00FF_00FF] {
            assert!(matches!(
                ChannelMask::from_mask(mask, 32),
                Err(Error::Corrupt("bmp: invalid colour masks"))
            ));
        }
    }

    #[test]
    fn rejects_zero_rgb_mask() {
        assert!(matches!(
            from_masks(0, 0x0000_FF00, 0x0000_00FF, 0, 32),
            Err(Error::Corrupt("bmp: invalid colour masks"))
        ));
    }

    #[test]
    fn rejects_overlapping_rgb_masks() {
        assert!(matches!(
            from_masks(0x00FF_0000, 0x00FF_0000, 0x0000_00FF, 0, 32),
            Err(Error::Corrupt("bmp: invalid colour masks"))
        ));
    }

    #[test]
    fn rejects_mask_wider_than_pixel() {
        assert!(matches!(
            ChannelMask::from_mask(0x1_FFFF, 16),
            Err(Error::Corrupt("bmp: invalid colour masks"))
        ));
        assert!(matches!(
            from_masks(0x7C00, 0x03E0, 0x001F, 0x1_FFFF, 16),
            Err(Error::Corrupt("bmp: invalid colour masks"))
        ));
    }

    #[test]
    fn zero_alpha_mask_means_none() {
        let masks = from_masks(0x7C00, 0x03E0, 0x001F, 0, 16).expect("masks");
        assert!(masks.alpha.is_none());
    }

    #[test]
    fn extracts_5_bit_channel() {
        let channel = ChannelMask::from_mask(0x7C00, 16).expect("mask");
        assert_eq!(channel.extract(0x0000), 0);
        assert_eq!(channel.extract(0x0400), 8);
        assert_eq!(channel.extract(0x7C00), 255);
    }

    #[test]
    fn extracts_6_bit_channel() {
        let channel = ChannelMask::from_mask(0x07E0, 16).expect("mask");
        assert_eq!(channel.extract(0x0020), 4);
        assert_eq!(channel.extract(0x07E0), 255);
    }

    #[test]
    fn extracts_8_bit_channel() {
        let channel = ChannelMask::from_mask(0x0000_00FF, 32).expect("mask");
        assert_eq!(channel.extract(1), 1);
        assert_eq!(channel.extract(0xFF), 255);
    }

    #[test]
    fn extracts_10_bit_channel() {
        let channel = ChannelMask::from_mask(0x3FF, 16).expect("mask");
        assert_eq!(channel.extract(1), 0);
        assert_eq!(channel.extract(3), 1);
        assert_eq!(channel.extract(512), 128);
        assert_eq!(channel.extract(1023), 255);
    }

    #[test]
    fn rgb555_and_rgb888_presets() {
        let five = rgb555();
        assert_eq!(five.red, ChannelMask { shift: 10, len: 5 });
        assert_eq!(five.green, ChannelMask { shift: 5, len: 5 });
        assert_eq!(five.blue, ChannelMask { shift: 0, len: 5 });
        assert!(five.alpha.is_none());

        let eight = rgb888();
        assert_eq!(eight.red, ChannelMask { shift: 16, len: 8 });
        assert_eq!(eight.green, ChannelMask { shift: 8, len: 8 });
        assert_eq!(eight.blue, ChannelMask { shift: 0, len: 8 });
        assert!(eight.alpha.is_none());
    }
}
