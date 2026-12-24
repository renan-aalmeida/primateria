//! AAC packets as the ADTS frames of an `.aac` file, which is what the AAC
//! decoder reads: MP4 and Matroska files keep the packets without a header.

use crate::error::{Error, Result};

/// Bytes of a header.
const HEADER: usize = 7;

/// What the header of every frame of a stream says.
#[derive(Debug, Clone, Copy)]
pub struct Adts {
    /// The index of the sample rate.
    rate: u64,
    channels: u64,
}

impl Adts {
    /// From an `AudioSpecificConfig` (ISO/IEC 14496-3). `UnsupportedFeature`
    /// for what an AAC-LC frame of 1024 samples cannot be.
    pub fn new(config: &[u8]) -> Result<Self> {
        let &[a, b, ..] = config else {
            return Err(Error::Corrupt("aac: settings too short"));
        };
        // 5 bits of profile, 4 of rate, 4 of channels and 1 of frame length.
        let bits = u64::from(a) << 8 | u64::from(b);
        match bits >> 11 {
            2 => {}
            5 | 29 => return Err(Error::UnsupportedFeature("aac: HE-AAC")),
            _ => return Err(Error::UnsupportedFeature("aac: profile other than LC")),
        }
        let (rate, channels) = (bits >> 7 & 15, bits >> 3 & 15);
        if rate > 12 {
            return Err(Error::UnsupportedFeature("aac: unusual sample rate"));
        }
        if bits >> 2 & 1 == 1 {
            return Err(Error::UnsupportedFeature("aac: 960-sample frames"));
        }
        if channels > 7 {
            return Err(Error::UnsupportedFeature("aac: more than 7.1 channels"));
        }
        Ok(Adts { rate, channels })
    }

    /// Appends `packet` as a frame. `Corrupt` for one of 8 KB or more, which
    /// no header can tell.
    pub fn push(&self, packet: &[u8], out: &mut Vec<u8>) -> Result<()> {
        let len = packet.len() + HEADER;
        if len >= 1 << 13 {
            return Err(Error::Corrupt("aac: packet too long"));
        }
        // Sync word, no CRC, AAC-LC, and the length; a buffer of no known
        // fullness.
        let header = 0xFFF1 << 40 | 1 << 38 | self.rate << 34 | self.channels << 30;
        let header: u64 = header | (len as u64) << 13 | 0x7FF << 2;
        out.extend_from_slice(&header.to_be_bytes()[1..]);
        out.extend_from_slice(packet);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_a_packet() {
        // AAC-LC, 44.1 kHz, stereo.
        let adts = Adts::new(&[0x12, 0x10]).unwrap();
        let mut out = Vec::new();
        adts.push(b"abc", &mut out).unwrap();
        assert_eq!(out, b"\xFF\xF1\x50\x80\x01\x5F\xFCabc");
        assert!(adts.push(&[0; 8185], &mut out).is_err());
        // HE-AAC, a rate of its own, 960 samples, and nothing.
        for config in [&[0x2B, 0x11][..], &[0x17, 0x90], &[0x12, 0x14], &[0x12]] {
            assert!(Adts::new(config).is_err(), "{config:X?}");
        }
    }
}
