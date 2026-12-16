//! The 4-byte MPEG audio frame header (ISO/IEC 11172-3 2.4.1.3, with the
//! MPEG-2 LSF and MPEG-2.5 extensions).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Version {
    Mpeg1,
    Mpeg2,
    Mpeg25,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Stereo,
    Joint,
    Dual,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub version: Version,
    /// 1, 2 or 3.
    pub layer: u8,
    /// A 16-bit CRC follows the header.
    pub crc: bool,
    /// 0 is free format.
    pub bitrate_index: u8,
    /// Index into the nine-rate tables: 44.1, 48, 32, 22.05, 24, 16, 11.025,
    /// 12 and 8 kHz.
    pub rate_index: usize,
    pub padding: bool,
    pub mode: Mode,
    pub mode_ext: u8,
    pub emphasis: u8,
}

pub(crate) const SAMPLE_RATES: [u32; 9] = [
    44_100, 48_000, 32_000, 22_050, 24_000, 16_000, 11_025, 12_000, 8_000,
];

/// kbit/s by `[lsf][layer - 1][index]`.
#[rustfmt::skip]
pub(crate) const BITRATES: [[[u16; 15]; 3]; 2] = [
    [
        [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
    ],
    [
        [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ],
];

/// The header at the start of `bytes`, if it has the sync word and no
/// reserved version, layer, bitrate or sample rate. Like ffmpeg, the decoder
/// accepts the reserved emphasis value; the probe does not.
pub(crate) fn parse(bytes: &[u8]) -> Option<Header> {
    let b: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    let h = u32::from_be_bytes(b);
    if h >> 21 != 0x7FF {
        return None;
    }
    let version = match (h >> 19) & 3 {
        0 => Version::Mpeg25,
        2 => Version::Mpeg2,
        3 => Version::Mpeg1,
        _ => return None,
    };
    let layer = match (h >> 17) & 3 {
        1 => 3,
        2 => 2,
        3 => 1,
        _ => return None,
    };
    let bitrate_index = ((h >> 12) & 15) as u8;
    let rate = ((h >> 10) & 3) as usize;
    if bitrate_index == 15 || rate == 3 {
        return None;
    }
    let rate_index = rate
        + match version {
            Version::Mpeg1 => 0,
            Version::Mpeg2 => 3,
            Version::Mpeg25 => 6,
        };
    let mode = match (h >> 6) & 3 {
        0 => Mode::Stereo,
        1 => Mode::Joint,
        2 => Mode::Dual,
        _ => Mode::Mono,
    };
    Some(Header {
        version,
        layer,
        crc: (h >> 16) & 1 == 0,
        bitrate_index,
        rate_index,
        padding: (h >> 9) & 1 == 1,
        mode,
        mode_ext: ((h >> 4) & 3) as u8,
        emphasis: (h & 3) as u8,
    })
}

impl Header {
    /// MPEG-2 or MPEG-2.5: one granule per frame, 8-bit `main_data_begin`.
    pub fn lsf(&self) -> bool {
        self.version != Version::Mpeg1
    }

    pub fn sample_rate(&self) -> u32 {
        SAMPLE_RATES[self.rate_index]
    }

    pub fn channels(&self) -> usize {
        if self.mode == Mode::Mono {
            1
        } else {
            2
        }
    }

    /// Samples per channel in one frame.
    pub fn samples(&self) -> usize {
        match (self.layer, self.lsf()) {
            (1, _) => 384,
            (3, true) => 576,
            _ => 1152,
        }
    }

    /// Bytes in the frame, header included; `None` for free format.
    pub fn frame_len(&self) -> Option<usize> {
        let kbps = BITRATES[usize::from(self.lsf())][usize::from(self.layer - 1)]
            [usize::from(self.bitrate_index)];
        if kbps == 0 {
            return None;
        }
        let bitrate = u32::from(kbps) * 1000;
        let rate = self.sample_rate();
        let pad = u32::from(self.padding);
        let len = match self.layer {
            1 => (12 * bitrate / rate + pad) * 4,
            3 if self.lsf() => 72 * bitrate / rate + pad,
            _ => 144 * bitrate / rate + pad,
        };
        Some(len as usize)
    }

    /// Layer III side information bytes.
    pub fn side_info_len(&self) -> usize {
        match (self.lsf(), self.channels()) {
            (false, 1) => 17,
            (false, _) => 32,
            (true, 1) => 9,
            (true, _) => 17,
        }
    }

    /// Same version, layer and sample rate: ffmpeg's test for the next frame
    /// of the same stream.
    pub fn same_stream(&self, other: &Header) -> bool {
        self.version == other.version
            && self.layer == other.layer
            && self.rate_index == other.rate_index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mpeg1_layer3_and_its_frame_length() {
        // 128 kbit/s, 44.1 kHz, padding, joint stereo with M/S.
        let h = parse(&[0xFF, 0xFB, 0x92, 0x64]).unwrap();
        assert_eq!(h.version, Version::Mpeg1);
        assert_eq!((h.layer, h.crc, h.padding), (3, false, true));
        assert_eq!((h.mode, h.mode_ext), (Mode::Joint, 2));
        assert_eq!(h.sample_rate(), 44_100);
        assert_eq!(h.frame_len(), Some(418));
        assert_eq!((h.samples(), h.side_info_len()), (1152, 32));
    }

    #[test]
    fn parses_lsf_and_other_layers() {
        // MPEG-2.5, 8 kbit/s, 8 kHz, mono, CRC.
        let h = parse(&[0xFF, 0xE2, 0x18, 0xC0]).unwrap();
        assert_eq!(h.version, Version::Mpeg25);
        assert!(h.crc);
        assert_eq!((h.sample_rate(), h.channels()), (8_000, 1));
        assert_eq!(h.frame_len(), Some(72));
        assert_eq!((h.samples(), h.side_info_len()), (576, 9));
        // MPEG-1 Layer II and Layer I.
        let l2 = parse(&[0xFF, 0xFD, 0x90, 0x00]).unwrap();
        assert_eq!((l2.layer, l2.frame_len()), (2, Some(522)));
        let l1 = parse(&[0xFF, 0xFF, 0x90, 0x00]).unwrap();
        assert_eq!(
            (l1.layer, l1.frame_len(), l1.samples()),
            (1, Some(312), 384)
        );
        // Free format has no length.
        assert_eq!(parse(&[0xFF, 0xFB, 0x00, 0x00]).unwrap().frame_len(), None);
    }

    #[test]
    fn rejects_reserved_fields_and_missing_sync() {
        assert!(parse(&[0xFF, 0xEB, 0x90, 0x00]).is_none(), "version 01");
        assert!(parse(&[0xFF, 0xF9, 0x90, 0x00]).is_none(), "layer 00");
        assert!(parse(&[0xFF, 0xFB, 0xF0, 0x00]).is_none(), "bitrate 15");
        assert!(parse(&[0xFF, 0xFB, 0x9C, 0x00]).is_none(), "rate 3");
        assert!(parse(&[0xFF, 0xDB, 0x90, 0x00]).is_none(), "sync");
        assert!(parse(&[0xFF, 0xFB, 0x90]).is_none(), "short");
    }
}
