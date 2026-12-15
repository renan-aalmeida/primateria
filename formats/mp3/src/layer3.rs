//! One Layer III frame through every stage, with the bit reservoir and the
//! filterbank state that carry over between frames.

use crate::antialias::antialias;
use crate::bits::BitReader;
use crate::header::{Header, Mode};
use crate::huffman;
use crate::imdct::Imdct;
use crate::reorder::reorder;
use crate::requantize::requantize;
use crate::scalefactors::{read_lsf, read_mpeg1, Scalefactors};
use crate::sideinfo::{self, Granule};
use crate::stereo;
use crate::synth::Synth;

/// `main_data_begin` reaches back at most 511 bytes (9 bits).
const RESERVOIR: usize = 511;

#[derive(Debug, Clone, Default)]
pub(crate) struct Layer3 {
    /// Main data of the frames decoded so far, newest last.
    reservoir: Vec<u8>,
    imdct: [Imdct; 2],
    synth: [Synth; 2],
}

impl Layer3 {
    /// Decodes `frame` (header first, possibly cut short by the end of the
    /// input) into `pcm`, `header.samples()` interleaved frames at full
    /// scale 1.0.
    ///
    /// Returns `false` when the frame cannot be decoded: its side
    /// information is invalid or truncated, or it reaches back further
    /// than the reservoir holds (the first frames of a cut stream). Its
    /// spectrum is then silent, while the filterbanks still run so the
    /// following frames join smoothly; ffmpeg drops such frames instead.
    pub fn decode(&mut self, frame: &[u8], header: &Header, pcm: &mut [f32]) -> bool {
        let channels = header.channels();
        let lsf = header.lsf();
        let rate = header.rate_index;
        let side_start = 4 + if header.crc { 2 } else { 0 };
        let side_end = side_start + header.side_info_len();
        let main = frame.get(side_end..).unwrap_or(&[]);
        let side = frame
            .get(side_start..side_end)
            .and_then(|bytes| sideinfo::parse(bytes, header))
            .filter(|side| side.main_data_begin <= self.reservoir.len());
        let mut data = Vec::new();
        if let Some(side) = &side {
            data.extend_from_slice(&self.reservoir[self.reservoir.len() - side.main_data_begin..]);
            data.extend_from_slice(main);
        }
        self.reservoir.extend_from_slice(main);
        let excess = self.reservoir.len().saturating_sub(RESERVOIR);
        self.reservoir.drain(..excess);

        let mut r = BitReader::new(&data);
        let mut next_bit = 0;
        let mut first_granule = [Scalefactors::default(); 2];
        let intensity_lsf = lsf && header.mode == Mode::Joint && header.mode_ext & 1 != 0;
        for gr in 0..if lsf { 1 } else { 2 } {
            let mut xr = [[0.0f32; 576]; 2];
            let mut granules = [Granule::default(); 2];
            if let Some(side) = &side {
                let mut sfs = [Scalefactors::default(); 2];
                for ch in 0..channels {
                    let mut g = side.granules[gr][ch];
                    r.seek(next_bit);
                    let end = (next_bit + g.part2_3_length).min(data.len() * 8);
                    let sf = if lsf {
                        read_lsf(&mut r, &mut g, intensity_lsf && ch == 1)
                    } else {
                        let scfsi = if gr == 1 { side.scfsi[ch] } else { 0 };
                        read_mpeg1(&mut r, &g, scfsi, &first_granule[ch])
                    };
                    let mut quantized = [0i32; 576];
                    huffman::decode(&mut r, &g, end, &mut quantized);
                    requantize(&quantized, &g, &sf, rate, lsf, &mut xr[ch]);
                    first_granule[ch] = sf;
                    sfs[ch] = sf;
                    granules[ch] = g;
                    next_bit += g.part2_3_length;
                }
                if channels == 2 && header.mode == Mode::Joint {
                    let [left, right] = &mut xr;
                    stereo::joint(
                        left,
                        right,
                        header.mode_ext,
                        &granules[1],
                        &sfs[1],
                        rate,
                        lsf,
                    );
                }
            }
            for ch in 0..channels {
                let g = &granules[ch];
                reorder(&mut xr[ch], g, rate);
                antialias(&mut xr[ch], g);
                let mut slots = [[0.0f32; 32]; 18];
                self.imdct[ch].run(&xr[ch], g, &mut slots);
                for (t, slot) in slots.iter().enumerate() {
                    let mut out = [0.0f32; 32];
                    self.synth[ch].run(slot, &mut out);
                    for (j, &sample) in out.iter().enumerate() {
                        if let Some(dst) = pcm.get_mut(((gr * 18 + t) * 32 + j) * channels + ch) {
                            *dst = sample;
                        }
                    }
                }
            }
        }
        side.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::parse;

    #[test]
    fn silent_frames_and_garbage_decode_without_panicking() {
        let header = parse(&[0xFF, 0xFB, 0x90, 0x64]).unwrap();
        let mut layer3 = Layer3::default();
        let mut pcm = vec![1.0f32; 2304];
        let mut frame = vec![0xFF, 0xFB, 0x90, 0x64];
        frame.resize(417, 0);
        assert!(layer3.decode(&frame, &header, &mut pcm));
        assert!(pcm.iter().all(|&s| s == 0.0));
        // Reaching back 510 bytes when the reservoir holds 381: concealed.
        frame[4] = 0xFF;
        assert!(!layer3.decode(&frame, &header, &mut pcm));
        // Cut short inside the side information.
        assert!(!layer3.decode(&frame[..20], &header, &mut pcm));
        let noise: Vec<u8> = (0..417u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8)
            .collect();
        let mut noisy = frame[..4].to_vec();
        noisy.extend_from_slice(&noise[4..]);
        for _ in 0..4 {
            layer3.decode(&noisy, &header, &mut pcm);
            assert!(pcm.iter().all(|s| s.is_finite()));
        }
    }

    /// The second frame of a fixture (the first after its Info frame, with
    /// `main_data_begin` 0), and the same frame with a CRC word inserted:
    /// both decode to the same samples.
    #[test]
    fn crc_protected_frames_skip_the_crc_word() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/mp3-cbr128-js-44k.mp3"
        );
        let data = std::fs::read(path).expect("fixture");
        let plain = &data[417..834];
        assert_eq!(plain[..3], [0xFF, 0xFB, 0x90]);
        assert_eq!((plain[4], plain[5] >> 7), (0, 0), "main_data_begin 0");
        let mut crc = plain.to_vec();
        crc[1] &= !1;
        crc.splice(4..4, [0x12, 0x34]);
        let mut pcm = [vec![0.0f32; 2304], vec![0.0f32; 2304]];
        for (frame, out) in [plain, &crc[..]].into_iter().zip(&mut pcm) {
            let header = parse(frame).expect("header");
            assert!(Layer3::default().decode(frame, &header, out));
        }
        assert!(pcm[0].iter().any(|&s| s != 0.0));
        assert_eq!(pcm[0], pcm[1]);
    }
}
