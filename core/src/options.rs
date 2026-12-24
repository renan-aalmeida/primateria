use crate::{Error, Result};

/// Chroma subsampling of a lossy image encoder: how many luma samples share
/// one pair of chroma samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Subsampling {
    /// 4:4:4, chroma at full resolution.
    Y444,
    /// 4:2:2, chroma halved horizontally.
    Y422,
    /// 4:2:0, chroma halved horizontally and vertically.
    Y420,
}

/// Settings for `Encoder::encode`. Encoders ignore the ones they have no use for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct EncodeOptions {
    quality: Option<u8>,
    background: [u8; 3],
    bitrate: Option<u16>,
    subsampling: Option<Subsampling>,
    tables_only: bool,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        EncodeOptions {
            quality: None,
            background: [255, 255, 255],
            bitrate: None,
            subsampling: None,
            tables_only: false,
        }
    }
}

impl EncodeOptions {
    /// Lossy quality, `1..=100`; checked by `validate`, not here.
    pub fn with_quality(self, quality: u8) -> Self {
        EncodeOptions {
            quality: Some(quality),
            ..self
        }
    }

    /// `None` means the encoder's own default.
    pub fn quality(&self) -> Option<u8> {
        self.quality
    }

    /// RGB that encoders without alpha composite transparent pixels onto.
    pub fn with_background(self, rgb: [u8; 3]) -> Self {
        EncodeOptions {
            background: rgb,
            ..self
        }
    }

    /// Defaults to white, `[255, 255, 255]`.
    pub fn background(&self) -> [u8; 3] {
        self.background
    }

    /// Bitrate of lossy audio in kbit/s. Each format has its own list of
    /// bitrates, so the encoder checks it, not `validate`.
    pub fn with_bitrate(self, kbps: u16) -> Self {
        EncodeOptions {
            bitrate: Some(kbps),
            ..self
        }
    }

    /// `None` means the encoder's own default.
    pub fn bitrate(&self) -> Option<u16> {
        self.bitrate
    }

    /// Chroma subsampling of lossy image encoders.
    pub fn with_subsampling(self, subsampling: Subsampling) -> Self {
        EncodeOptions {
            subsampling: Some(subsampling),
            ..self
        }
    }

    /// `None` means the encoder's own default.
    pub fn subsampling(&self) -> Option<Subsampling> {
        self.subsampling
    }

    /// Lets a document become data without what is not in its tables.
    pub fn with_tables_only(self, tables_only: bool) -> Self {
        EncodeOptions {
            tables_only,
            ..self
        }
    }

    /// By default such a document is `WouldLoseData`.
    pub fn tables_only(&self) -> bool {
        self.tables_only
    }

    /// `InvalidOption("quality must be 1..=100")` for a quality of 0 or above 100.
    pub fn validate(&self) -> Result<()> {
        match self.quality {
            Some(0) | Some(101..) => Err(Error::InvalidOption("quality must be 1..=100")),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_encoder_quality_and_white() {
        let opts = EncodeOptions::default();
        assert_eq!(opts.quality(), None);
        assert_eq!(opts.background(), [255, 255, 255]);
        assert_eq!(opts.subsampling(), None);
        assert!(opts.validate().is_ok());
    }

    #[test]
    fn builders_set_each_field() {
        let opts = EncodeOptions::default()
            .with_quality(42)
            .with_background([1, 2, 3])
            .with_subsampling(Subsampling::Y420);
        assert_eq!(opts.quality(), Some(42));
        assert_eq!(opts.background(), [1, 2, 3]);
        assert_eq!(opts.subsampling(), Some(Subsampling::Y420));
    }

    #[test]
    fn validate_accepts_1_to_100_only() {
        for quality in [1u8, 50, 100] {
            assert!(EncodeOptions::default()
                .with_quality(quality)
                .validate()
                .is_ok());
        }
        for quality in [0u8, 101, 255] {
            let err = EncodeOptions::default()
                .with_quality(quality)
                .validate()
                .unwrap_err();
            assert!(matches!(
                err,
                Error::InvalidOption("quality must be 1..=100")
            ));
        }
    }
}
