use crate::{Error, Result};

pub const DEFAULT_MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_MAX_DIMENSION: u32 = 16_384;
pub const DEFAULT_MAX_PIXELS: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_dimension: u32,
    pub max_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_input_bytes: DEFAULT_MAX_INPUT_BYTES,
            max_dimension: DEFAULT_MAX_DIMENSION,
            max_pixels: DEFAULT_MAX_PIXELS,
        }
    }
}

impl Limits {
    /// `LimitExceeded("input bytes")` when `len > max_input_bytes`.
    pub fn check_input_len(&self, len: usize) -> Result<()> {
        if len > self.max_input_bytes {
            return Err(Error::LimitExceeded("input bytes"));
        }
        Ok(())
    }

    /// `Corrupt("dimensions: zero")` for a zero axis;
    /// `LimitExceeded("dimension")` when an axis exceeds `max_dimension`;
    /// `LimitExceeded("pixels")` when `width * height` exceeds `max_pixels`.
    pub fn check_dimensions(&self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("dimensions: zero"));
        }
        if width > self.max_dimension || height > self.max_dimension {
            return Err(Error::LimitExceeded("dimension"));
        }
        if u64::from(width) * u64::from(height) > self.max_pixels {
            return Err(Error::LimitExceeded("pixels"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_values_are_the_documented_ones() {
        let limits = Limits::default();
        assert_eq!(limits.max_input_bytes, 64 * 1024 * 1024);
        assert_eq!(limits.max_dimension, 16_384);
        assert_eq!(limits.max_pixels, 64 * 1024 * 1024);
    }

    #[test]
    fn check_input_len_accepts_limit() {
        let limits = Limits::default();
        assert!(limits.check_input_len(limits.max_input_bytes).is_ok());
    }

    #[test]
    fn check_input_len_rejects_limit_plus_one() {
        let limits = Limits::default();
        let err = limits
            .check_input_len(limits.max_input_bytes + 1)
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("input bytes")));
    }

    #[test]
    fn check_dimensions_accepts_max() {
        let limits = Limits::default();
        assert!(limits.check_dimensions(16384, 4096).is_ok());
    }

    #[test]
    fn check_dimensions_rejects_dimension_over_max() {
        let limits = Limits::default();
        let err = limits.check_dimensions(16385, 1).unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn check_dimensions_rejects_pixel_count_over_max() {
        let limits = Limits::default();
        let err = limits.check_dimensions(8193, 8192).unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("pixels")));
        assert_eq!(err.to_string(), "limit exceeded: pixels");
    }

    #[test]
    fn check_dimensions_rejects_zero() {
        let limits = Limits::default();
        let err = limits.check_dimensions(0, 1).unwrap_err();
        assert!(matches!(err, Error::Corrupt("dimensions: zero")));
    }
}
