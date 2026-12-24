use crate::{Error, Result};

/// Decoded audio: interleaved samples plus metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    /// The samples.
    pub buffer: AudioBuffer,
    /// What the source says besides the samples.
    pub meta: AudioMeta,
}

impl Audio {
    /// `meta` is `AudioMeta::default()`.
    pub fn new(buffer: AudioBuffer) -> Self {
        Audio {
            buffer,
            meta: AudioMeta::default(),
        }
    }
}

/// Interleaved samples, channel order L R C LFE Ls Rs... (the WAV/SMPTE order).
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuffer {
    /// Frames per second, in Hz.
    pub sample_rate: u32,
    /// Samples per frame; `samples` interleaves them.
    pub channels: u16,
    /// Every channel's samples, interleaved frame by frame.
    pub samples: Samples,
}

/// Sample storage. Integer PCM keeps its bit depth so lossless paths stay
/// bit-exact. Depths that are not 8/16/24/32 are left-justified into the
/// next wider variant.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Samples {
    /// Unsigned 8-bit PCM, silence at 128.
    U8(Vec<u8>),
    /// Signed 16-bit PCM.
    I16(Vec<i16>),
    /// 24-bit values in `-(1 << 23)..(1 << 23)`, stored in an `i32`.
    I24(Vec<i32>),
    /// Signed 32-bit PCM.
    I32(Vec<i32>),
    /// 32-bit float, full scale at ±1.0.
    F32(Vec<f32>),
}

impl Samples {
    /// Number of samples across all channels.
    pub fn len(&self) -> usize {
        match self {
            Samples::U8(s) => s.len(),
            Samples::I16(s) => s.len(),
            Samples::I24(s) | Samples::I32(s) => s.len(),
            Samples::F32(s) => s.len(),
        }
    }

    /// `true` when there are no samples.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 8, 16, 24, 32 or 32 (float).
    pub fn bits(&self) -> u16 {
        match self {
            Samples::U8(_) => 8,
            Samples::I16(_) => 16,
            Samples::I24(_) => 24,
            Samples::I32(_) | Samples::F32(_) => 32,
        }
    }
}

/// What an audio file says besides its samples. Each format reads and writes what it can hold.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct AudioMeta {
    /// Text tags in the file's order: a Vorbis comment name in capitals, such as `TITLE` or
    /// `ARTIST`, and its value. A name may repeat. See [`tags`](crate::tags).
    pub tags: Vec<(String, String)>,
}

const I24_MIN: i32 = -(1 << 23);
const I24_MAX: i32 = (1 << 23) - 1;

impl AudioBuffer {
    /// `Corrupt("audio: zero sample rate")`, `Corrupt("audio: zero channels")`,
    /// `Corrupt("audio: samples not a multiple of channels")` or
    /// `Corrupt("audio: 24-bit sample out of range")`.
    pub fn new(sample_rate: u32, channels: u16, samples: Samples) -> Result<Self> {
        if sample_rate == 0 {
            return Err(Error::Corrupt("audio: zero sample rate"));
        }
        if channels == 0 {
            return Err(Error::Corrupt("audio: zero channels"));
        }
        if samples.len() % usize::from(channels) != 0 {
            return Err(Error::Corrupt("audio: samples not a multiple of channels"));
        }
        if let Samples::I24(values) = &samples {
            if values.iter().any(|v| !(I24_MIN..=I24_MAX).contains(v)) {
                return Err(Error::Corrupt("audio: 24-bit sample out of range"));
            }
        }
        Ok(AudioBuffer {
            sample_rate,
            channels,
            samples,
        })
    }

    /// Samples per channel.
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_counts_frames() {
        let buffer = AudioBuffer::new(48_000, 2, Samples::I16(vec![0; 10])).unwrap();
        assert_eq!(buffer.frames(), 5);
        assert_eq!(buffer.samples.bits(), 16);
    }

    #[test]
    fn audio_buffer_rejects_zero_rate() {
        let err = AudioBuffer::new(0, 1, Samples::U8(vec![])).unwrap_err();
        assert!(matches!(err, Error::Corrupt("audio: zero sample rate")));
    }

    #[test]
    fn audio_buffer_rejects_zero_channels() {
        let err = AudioBuffer::new(8_000, 0, Samples::U8(vec![])).unwrap_err();
        assert!(matches!(err, Error::Corrupt("audio: zero channels")));
    }

    #[test]
    fn audio_buffer_rejects_partial_frame() {
        let err = AudioBuffer::new(8_000, 2, Samples::F32(vec![0.0; 3])).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("audio: samples not a multiple of channels")
        ));
    }

    #[test]
    fn audio_buffer_rejects_i24_out_of_range() {
        assert!(AudioBuffer::new(8_000, 1, Samples::I24(vec![I24_MIN, I24_MAX])).is_ok());
        let err = AudioBuffer::new(8_000, 1, Samples::I24(vec![I24_MAX + 1])).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("audio: 24-bit sample out of range")
        ));
    }
}
