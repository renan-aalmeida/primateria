use crate::{Error, Result};

/// 512 MiB: about 45 minutes of CD-quality WAV. Image memory stays bounded by
/// the pixel limits.
pub const DEFAULT_MAX_INPUT_BYTES: usize = 512 * 1024 * 1024;
pub const DEFAULT_MAX_DIMENSION: u32 = 16_384;
pub const DEFAULT_MAX_PIXELS: u64 = 64 * 1024 * 1024;
/// About 46 minutes of 48 kHz stereo.
pub const DEFAULT_MAX_AUDIO_SAMPLES: u64 = 1 << 28;
pub const DEFAULT_MAX_DATA_DEPTH: u32 = 128;
pub const DEFAULT_MAX_DATA_NODES: u64 = 1 << 24;

/// Caps a decode stays within, so hostile input can't exhaust memory or the stack.
/// Going past one is `Error::LimitExceeded`. `Limits::default()` uses the `DEFAULT_*` constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest input accepted, in bytes.
    pub max_input_bytes: usize,
    /// Largest image width or height, in pixels.
    pub max_dimension: u32,
    /// Largest image area, width × height. The frames or pages of a file may have 4
    /// times this together.
    pub max_pixels: u64,
    /// Samples across all channels.
    pub max_audio_samples: u64,
    /// Nesting of arrays and maps, and of a document's quotes, lists,
    /// emphasis and links. Dropping a `Value` recurses, so keep this
    /// in the low thousands at most: a far higher cap lets hostile input
    /// overflow the stack.
    pub max_data_depth: u32,
    /// Values a data decoder creates, aliases included, and the table cells of a
    /// document that merged ones cover.
    pub max_data_nodes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_input_bytes: DEFAULT_MAX_INPUT_BYTES,
            max_dimension: DEFAULT_MAX_DIMENSION,
            max_pixels: DEFAULT_MAX_PIXELS,
            max_audio_samples: DEFAULT_MAX_AUDIO_SAMPLES,
            max_data_depth: DEFAULT_MAX_DATA_DEPTH,
            max_data_nodes: DEFAULT_MAX_DATA_NODES,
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

    /// `LimitExceeded("audio samples")` when `samples > max_audio_samples`.
    pub fn check_audio_samples(&self, samples: u64) -> Result<()> {
        if samples > self.max_audio_samples {
            return Err(Error::LimitExceeded("audio samples"));
        }
        Ok(())
    }

    /// `LimitExceeded("data depth")` when `depth > max_data_depth`.
    pub fn check_data_depth(&self, depth: u32) -> Result<()> {
        if depth > self.max_data_depth {
            return Err(Error::LimitExceeded("data depth"));
        }
        Ok(())
    }

    /// `LimitExceeded("data nodes")` when `nodes > max_data_nodes`.
    pub fn check_data_nodes(&self, nodes: u64) -> Result<()> {
        if nodes > self.max_data_nodes {
            return Err(Error::LimitExceeded("data nodes"));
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
        assert_eq!(limits.max_input_bytes, 512 * 1024 * 1024);
        assert_eq!(limits.max_audio_samples, 1 << 28);
        assert_eq!(limits.max_data_depth, 128);
        assert_eq!(limits.max_data_nodes, 1 << 24);
        assert_eq!(limits.max_dimension, 16_384);
        assert_eq!(limits.max_pixels, 64 * 1024 * 1024);
    }

    #[test]
    fn class_limits_accept_max_and_reject_max_plus_one() {
        let limits = Limits::default();
        assert!(limits.check_audio_samples(1 << 28).is_ok());
        assert!(matches!(
            limits.check_audio_samples((1 << 28) + 1),
            Err(Error::LimitExceeded("audio samples"))
        ));
        assert!(limits.check_data_depth(128).is_ok());
        assert!(matches!(
            limits.check_data_depth(129),
            Err(Error::LimitExceeded("data depth"))
        ));
        assert!(limits.check_data_nodes(1 << 24).is_ok());
        assert!(matches!(
            limits.check_data_nodes((1 << 24) + 1),
            Err(Error::LimitExceeded("data nodes"))
        ));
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
