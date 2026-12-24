//! MP3 encoder: Layer III, mono or stereo, constant bitrate. MPEG-1 at 32,
//! 44.1 and 48 kHz, whose frames have two granules of 576 samples; MPEG-2 at
//! 16, 22.05 and 24 kHz and MPEG-2.5 at 8, 11.025 and 12 kHz, with one.
//!
//! There is no psychoacoustic model: every block is long, there are no
//! scalefactors, and one quantizer step per frame is shared by all its
//! granules and both channels, the smallest step whose Huffman code fits
//! the frame. The noise is therefore white, as loud at every frequency.
//! Channels are coded left and right (no M/S), and there is no bit
//! reservoir: each frame's data fits in the frame.
//!
//! The first frame is an `Info` frame with a LAME tag that gives the encoder
//! delay and the end padding, so gapless decoders (ffmpeg and this crate's)
//! give back exactly the input's sample count.

use primateria_core::{tags, EncodeOptions, Encoder, Error, Object, Result, Samples};

use crate::analysis::Analysis;
use crate::bits::BitWriter;
use crate::header::{BITRATES, SAMPLE_RATES};
use crate::quantize::{code, min_gain, pow34, quantize, write, Coded};

/// kbit/s when `EncodeOptions::bitrate` is `None`, for 32 kHz and up. Lower
/// rates get as many bits for each sample as 44.1 kHz does.
pub const DEFAULT_BITRATE: u16 = 192;

/// Samples from encoder input to decoder output: 481 through the polyphase
/// filterbanks, 576 through the MDCT overlap.
const PIPELINE_DELAY: usize = 481 + 576;

/// The LAME tag's encoder delay, when no silence comes first: readers add 529 for the
/// decoder.
const ENCODER_DELAY: usize = PIPELINE_DELAY - 529;

/// The tag's 9-byte encoder field. Readers (ffmpeg, this crate) only take
/// the delay and padding when it starts with `LAME`, the tag format's name.
const ENCODER_NAME: &[u8; 9] = b"LAMEPrima";

/// Bytes of the Xing fields and the LAME tag.
const INFO_LEN: usize = 16 + 36;

/// Largest `part2_3_length`, a 12-bit field.
const MAX_GRANULE_BITS: u32 = 4095;

#[derive(Debug, Default, Clone, Copy)]
pub struct Mp3Encoder;

impl Encoder for Mp3Encoder {
    /// `EncodeOptions::bitrate` in kbit/s, else `InvalidOption`. From 32 kHz up:
    /// 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256 or 320, default
    /// 192. Below: 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144 or 160,
    /// default 96 at 22.05 and 24 kHz, 64 at 16, 48 at 11.025 and 12 and 32 at 8.
    ///
    /// `ClassMismatch` for a non-audio `Object`; `WouldLoseData` for a sample
    /// rate other than 8, 11.025, 12, 16, 22.05, 24, 32, 44.1 or 48 kHz or more
    /// than two channels, which would need resampling or a downmix. Float samples beyond full scale
    /// are clipped, as decoding them would be.
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>> {
        let source = obj.audio()?;
        let buffer = &source.buffer;
        let rate = SAMPLE_RATES
            .iter()
            .position(|&r| r == buffer.sample_rate)
            .ok_or(Error::WouldLoseData(
                "mp3: sample rate other than 8, 11.025, 12, 16, 22.05, 24, 32, 44.1 or 48 kHz",
            ))?;
        let is_lsf = rate >= 3;
        let kbps = opts.bitrate().unwrap_or(match buffer.sample_rate {
            32_000.. => DEFAULT_BITRATE,
            22_050.. => 96,
            16_000.. => 64,
            11_025.. => 48,
            _ => 32,
        });
        let bitrate_index = BITRATES[usize::from(is_lsf)][2]
            .iter()
            .position(|&b| b == kbps && b != 0)
            .ok_or(Error::InvalidOption(match is_lsf {
                false => "mp3: bitrate must be 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256 or 320 kbps",
                true => "mp3: bitrate must be 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144 or 160 kbps below 32 kHz",
            }))?;
        let channels = match buffer.channels {
            0 => return Err(Error::Corrupt("audio: zero channels")),
            1 | 2 => usize::from(buffer.channels),
            _ => return Err(Error::WouldLoseData("mp3: more than 2 channels")),
        };
        let len = buffer.frames();
        let granules = if is_lsf { 1 } else { 2 };
        let per_frame = granules * 576;
        // Short frames start with silence, so that the sound starts with a frame: where
        // both ends of a sound fall in one, ffmpeg does not cut its start.
        let lead = if is_lsf { 2 * 576 - PIPELINE_DELAY } else { 0 };
        let frames = (lead + len + PIPELINE_DELAY).div_ceil(per_frame);
        let pcm = planar(&buffer.samples, channels, lead, frames * per_frame);
        let stream = Stream {
            bitrate_index: bitrate_index as u32,
            rate,
            channels,
            granules,
        };
        let (bytes, sample_rate) = (stream.bytes_per_frame(), buffer.sample_rate);

        let mut audio = Vec::new();
        let mut analysis = vec![Analysis::default(); channels];
        let mut leftover = 0;
        for frame in 0..frames {
            leftover += bytes % sample_rate;
            let padded = leftover >= sample_rate;
            if padded {
                leftover -= sample_rate;
            }
            let mut xr = [[[0.0f32; 576]; 2]; 2];
            for (gr, lines) in xr.iter_mut().take(granules).enumerate() {
                for (ch, state) in analysis.iter_mut().enumerate() {
                    let start = frame * per_frame + gr * 576;
                    state.granule(&pcm[ch][start..start + 576], &mut lines[ch]);
                }
            }
            stream.write_frame(&xr, padded, &mut audio);
        }

        let delay = lead + ENCODER_DELAY;
        let padding = frames * per_frame - len - delay;
        let delays = (delay << 12 | padding) as u32;
        let mut out = tags::to_id3v2(&source.meta.tags);
        out.extend(stream.info_frame(frames as u32, audio.len(), kbps, delays));
        out.extend_from_slice(&audio);
        Ok(out)
    }
}

#[derive(Clone, Copy)]
struct Stream {
    bitrate_index: u32,
    /// Row of `SAMPLE_RATES` and of the band tables.
    rate: usize,
    channels: usize,
    /// In a frame: 1 below 32 kHz, where the format is MPEG-2 or MPEG-2.5.
    granules: usize,
}

impl Stream {
    /// A frame's length in bytes times the sample rate.
    fn bytes_per_frame(&self) -> u32 {
        let kbps = BITRATES[usize::from(self.granules == 1)][2][self.bitrate_index as usize];
        self.granules as u32 * 576 / 8 * 1000 * u32::from(kbps)
    }

    fn frame_len(&self, padded: bool) -> usize {
        (self.bytes_per_frame() / SAMPLE_RATES[self.rate]) as usize + usize::from(padded)
    }

    fn side_info_len(&self) -> usize {
        match (self.granules, self.channels) {
            (1, 1) => 9,
            (1, _) | (_, 1) => 17,
            _ => 32,
        }
    }

    fn header(&self, w: &mut BitWriter, padded: bool) {
        w.put(0x7ff, 11); // sync
        w.put([3, 2, 0][self.rate / 3], 2); // MPEG-1, MPEG-2 or MPEG-2.5
        w.put(1, 2); // Layer III
        w.put(1, 1); // no CRC
        w.put(self.bitrate_index, 4);
        w.put(self.rate as u32 % 3, 2);
        w.put(u32::from(padded), 1);
        w.put(0, 1); // private
        w.put(if self.channels == 1 { 3 } else { 0 }, 2); // mono or stereo
        w.put(0, 2); // mode extension
        w.put(0, 4); // copyright, original, emphasis
    }

    /// Quantizes and writes one frame of `xr[granule][channel]`.
    fn write_frame(&self, xr: &[[[f32; 576]; 2]; 2], padded: bool, out: &mut Vec<u8>) {
        let len = self.frame_len(padded);
        let budget = ((len - 4 - self.side_info_len()) * 8) as u32;
        let mut xr34 = [[[0.0f32; 576]; 2]; 2];
        let mut lowest = 0;
        for (lines, powers) in xr.iter().zip(&mut xr34).take(self.granules) {
            for (line, power) in lines.iter().zip(powers).take(self.channels) {
                *power = pow34(line);
                lowest = lowest.max(min_gain(power));
            }
        }
        let mut ix = [[[0u32; 576]; 2]; 2];
        let mut coded = [[Coded::default(); 2]; 2];
        let mut code_all = |gain: u32, ix: &mut [[[u32; 576]; 2]; 2]| {
            let mut total = 0;
            let mut fits = true;
            for gr in 0..self.granules {
                for ch in 0..self.channels {
                    quantize(&xr34[gr][ch], gain, &mut ix[gr][ch]);
                    coded[gr][ch] = code(&ix[gr][ch], self.rate);
                    total += coded[gr][ch].bits;
                    fits &= coded[gr][ch].bits <= MAX_GRANULE_BITS;
                }
            }
            fits && total <= budget
        };
        // The smallest gain (finest step) that fits: bits fall as the gain
        // rises, so search, then step up past any bump.
        let (mut low, mut high) = (lowest, 255);
        while low < high {
            let mid = (low + high) / 2;
            if code_all(mid, &mut ix) {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        let mut gain = low;
        while !code_all(gain, &mut ix) {
            gain += 1;
        }

        let mut w = BitWriter::default();
        self.header(&mut w, padded);
        let is_lsf = self.granules == 1;
        // main_data_begin (no bit reservoir), private bits and scfsi, all zero.
        w.put(
            0,
            match (is_lsf, self.channels) {
                (true, channels) => 8 + channels as u32,
                (false, 1) => 9 + 5 + 4,
                (false, _) => 9 + 3 + 8,
            },
        );
        for granule in &coded[..self.granules] {
            for c in &granule[..self.channels] {
                w.put(c.bits, 12);
                w.put(c.big_values, 9);
                w.put(gain, 8);
                w.put(0, if is_lsf { 9 } else { 4 }); // scalefac_compress: no scalefactors
                w.put(0, 1); // window_switching_flag: long blocks
                for &select in &c.table_select {
                    w.put(u32::from(select), 5);
                }
                w.put(u32::from(c.region0_count), 4);
                w.put(u32::from(c.region1_count), 3);
                w.put(0, if is_lsf { 1 } else { 2 }); // preflag (MPEG-1), scalefac_scale
                w.put(u32::from(c.count1_table), 1);
            }
        }
        for gr in 0..self.granules {
            for ch in 0..self.channels {
                write(&mut w, &ix[gr][ch], &xr[gr][ch], &coded[gr][ch], self.rate);
            }
        }
        debug_assert!(w.bytes.len() <= len, "frame data overflows its frame");
        w.bytes.resize(len, 0);
        out.extend_from_slice(&w.bytes);
    }

    /// The `Info` frame before the audio: silent side information, the Xing
    /// fields (frames and bytes), then the LAME tag, whose `delays` are the encoder's
    /// in 12 bits and the padding at the end in 12 more. Where the audio's frames are too
    /// short for them, this one has a higher bitrate, as LAME's do.
    fn info_frame(mut self, frames: u32, audio_len: usize, kbps: u16, delays: u32) -> Vec<u8> {
        while self.frame_len(false) < 4 + self.side_info_len() + INFO_LEN {
            self.bitrate_index += 1;
        }
        let len = self.frame_len(false);
        let total = (len + audio_len) as u32;
        let mut w = BitWriter::default();
        self.header(&mut w, false);
        let mut f = w.bytes;
        f.resize(4 + self.side_info_len(), 0);
        f.extend_from_slice(b"Info");
        f.extend_from_slice(&3u32.to_be_bytes()); // frames and bytes present
        f.extend_from_slice(&frames.to_be_bytes());
        f.extend_from_slice(&total.to_be_bytes());
        f.extend_from_slice(ENCODER_NAME);
        f.push(0x01); // tag revision 0, constant bitrate
        f.extend_from_slice(&[0; 10]); // lowpass, peak, ReplayGain, ATH
        f.push(kbps.min(255) as u8);
        f.extend_from_slice(&delays.to_be_bytes()[1..]);
        f.extend_from_slice(&[0; 4]); // misc, MP3Gain, preset and surround
        f.extend_from_slice(&total.to_be_bytes()); // music length
        f.extend_from_slice(&[0; 2]); // music CRC, not computed
        let crc = crc16(&f);
        f.extend_from_slice(&crc.to_be_bytes());
        debug_assert_eq!(f.len(), 4 + self.side_info_len() + INFO_LEN);
        f.resize(len, 0);
        f
    }
}

/// CRC-16/ARC (polynomial 0x8005, reflected), the LAME tag's CRC.
fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in bytes {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xa001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// One `f32` vector per channel, full scale 1.0, zero-padded to `len`, after `lead`
/// zeros.
fn planar(samples: &Samples, channels: usize, lead: usize, len: usize) -> Vec<Vec<f32>> {
    let mut out = vec![vec![0.0f32; len]; channels];
    let mut put = |i: usize, value: f32| out[i % channels][lead + i / channels] = value;
    match samples {
        Samples::U8(s) => s
            .iter()
            .enumerate()
            .for_each(|(i, &v)| put(i, (f32::from(v) - 128.0) / 128.0)),
        Samples::I16(s) => s
            .iter()
            .enumerate()
            .for_each(|(i, &v)| put(i, f32::from(v) / 32768.0)),
        Samples::I24(s) => s
            .iter()
            .enumerate()
            .for_each(|(i, &v)| put(i, v as f32 / 8_388_608.0)),
        Samples::I32(s) => s
            .iter()
            .enumerate()
            .for_each(|(i, &v)| put(i, v as f32 / 2_147_483_648.0)),
        Samples::F32(s) => s
            .iter()
            .enumerate()
            .for_each(|(i, &v)| put(i, if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) })),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mp3Decoder;
    use primateria_core::{Audio, AudioBuffer, DecodeContext, Decoder, Limits};

    fn tone(sample_rate: u32, channels: u16, frames: usize) -> Object<'static> {
        let samples = (0..frames * usize::from(channels))
            .map(|i| {
                let n = usize::from(channels);
                let (t, ch) = ((i / n) as f32, (i % n) as f32);
                let x = 0.3 * (t * 0.0627 * (1.0 + ch)).sin() + 0.2 * (t * 0.31).sin();
                (x * 32767.0) as i16
            })
            .collect();
        let buffer = AudioBuffer::new(sample_rate, channels, Samples::I16(samples)).unwrap();
        Object::Audio(Audio::new(buffer))
    }

    fn encode(obj: &Object, kbps: u16) -> Result<Vec<u8>> {
        Mp3Encoder.encode(obj, &EncodeOptions::default().with_bitrate(kbps))
    }

    fn decode(bytes: &[u8]) -> AudioBuffer {
        let object = Mp3Decoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.audio().unwrap().buffer.clone()
    }

    fn pcm(buffer: &AudioBuffer) -> &[i16] {
        match &buffer.samples {
            Samples::I16(s) => s,
            other => panic!("{other:?}"),
        }
    }

    /// SNR in dB of `decoded` against `original`, shifted by `lag` samples.
    fn snr(original: &[i16], decoded: &[i16], lag: isize) -> f64 {
        let (mut signal, mut noise) = (0.0, 0.0);
        for (i, &x) in original.iter().enumerate() {
            let j = i as isize + lag;
            let y = if j >= 0 {
                decoded.get(j as usize)
            } else {
                None
            };
            let (x, y) = (f64::from(x), f64::from(y.copied().unwrap_or(0)));
            signal += x * x;
            noise += (x - y) * (x - y);
        }
        10.0 * (signal / noise).log10()
    }

    #[test]
    fn decodes_back_gapless_and_in_step() {
        let original = tone(44_100, 2, 10_000);
        let bytes = encode(&original, 192).unwrap();
        let decoded = decode(&bytes);
        let source = &original.audio().unwrap().buffer;
        assert_eq!(
            (decoded.sample_rate, decoded.channels, decoded.frames()),
            (44_100, 2, 10_000)
        );
        // Stereo samples: a lag of 2 is one frame off.
        let at = snr(pcm(source), pcm(&decoded), 0);
        assert!(at > 25.0, "SNR {at:.1} dB");
        assert!(at > snr(pcm(source), pcm(&decoded), 2) + 10.0);
        assert!(at > snr(pcm(source), pcm(&decoded), -2) + 10.0);
        assert_eq!(encode(&original, 192).unwrap(), bytes, "deterministic");
    }

    #[test]
    fn every_rate_bitrate_and_channel_count_decodes() {
        for (rate, channels, kbps) in [
            (48_000, 1, 32),
            (32_000, 1, 320),
            (32_000, 2, 64),
            (24_000, 2, 160),
            (22_050, 1, 8),
            (16_000, 2, 64),
            (12_000, 1, 48),
            (11_025, 2, 8),
            (8_000, 1, 160),
            (8_000, 2, 32),
        ] {
            let original = tone(rate, channels, 3000);
            let decoded = decode(&encode(&original, kbps).unwrap());
            assert_eq!(
                (decoded.sample_rate, decoded.channels, decoded.frames()),
                (rate, channels, 3000)
            );
        }
        for rate in [44_100, 8_000] {
            for frames in [0, 1, 95, 96, 575, 576, 577] {
                let short = tone(rate, 1, frames);
                assert_eq!(decode(&encode(&short, 128).unwrap()).frames(), frames);
            }
        }
    }

    #[test]
    fn low_rates_decode_back_in_step() {
        for rate in [8_000, 11_025, 12_000, 16_000, 22_050, 24_000] {
            for channels in [1, 2] {
                let original = tone(rate, channels, 10_000);
                let options = EncodeOptions::default();
                let decoded = decode(&Mp3Encoder.encode(&original, &options).unwrap());
                let source = &original.audio().unwrap().buffer;
                assert_eq!(decoded.frames(), 10_000);
                let lag = channels as isize;
                let at = snr(pcm(source), pcm(&decoded), 0);
                assert!(at > 20.0, "{rate} Hz, {channels} channels: SNR {at:.1} dB");
                assert!(at > snr(pcm(source), pcm(&decoded), lag) + 10.0);
                assert!(at > snr(pcm(source), pcm(&decoded), -lag) + 10.0);
            }
        }
    }

    #[test]
    fn frames_average_the_bitrate() {
        // 44.1 kHz at 128 kbit/s: 417 or 418 bytes, 417.96 on average.
        let bytes = encode(&tone(44_100, 1, 44_100), 128).unwrap();
        let frames = (44_100 + PIPELINE_DELAY).div_ceil(1152) + 1;
        let average = bytes.len() as f64 / frames as f64;
        assert!((average - 417.96).abs() < 0.1, "{average}");
    }

    #[test]
    fn refuses_what_mp3_cannot_hold() {
        assert!(matches!(
            encode(&tone(96_000, 2, 100), 128),
            Err(Error::WouldLoseData(message)) if message.starts_with("mp3: sample rate")
        ));
        // Each only on its side of 32 kHz.
        for (rate, kbps) in [(44_100, 144), (24_000, 192)] {
            assert!(matches!(
                encode(&tone(rate, 2, 100), kbps),
                Err(Error::InvalidOption(_))
            ));
        }
        assert!(matches!(
            encode(&tone(44_100, 3, 100), 128),
            Err(Error::WouldLoseData("mp3: more than 2 channels"))
        ));
        assert!(matches!(
            encode(&tone(44_100, 2, 100), 100),
            Err(Error::InvalidOption(_))
        ));
    }

    #[test]
    fn lame_tag_carries_delay_padding_and_its_crc() {
        let bytes = encode(&tone(48_000, 2, 1000), 128).unwrap();
        let tag = 4 + 32;
        assert_eq!(&bytes[tag..tag + 4], b"Info");
        let lame = tag + 16;
        assert_eq!(&bytes[lame..lame + 9], ENCODER_NAME);
        let d = &bytes[lame + 21..lame + 24];
        let delays = u32::from_be_bytes([0, d[0], d[1], d[2]]);
        let frames = (1000 + PIPELINE_DELAY).div_ceil(1152);
        assert_eq!(delays >> 12, 528);
        assert_eq!(delays & 0xfff, (frames * 1152 - 1000 - 528) as u32);
        let crc_at = lame + 34;
        let crc = u16::from_be_bytes([bytes[crc_at], bytes[crc_at + 1]]);
        assert_eq!(crc, crc16(&bytes[..crc_at]));
        assert_eq!(crc16(b"123456789"), 0xbb3d);
    }
}
