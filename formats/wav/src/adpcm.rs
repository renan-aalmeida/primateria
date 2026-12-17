//! The two 4-bit ADPCM codecs WAV files carry: Microsoft ADPCM (tag 2, what
//! `ffmpeg -c:a adpcm_ms` writes) and IMA/DVI ADPCM (tag 0x11). Both code
//! fixed-size blocks that restart the predictor, so each block decodes on
//! its own. A short last block yields the whole samples it holds.

use primateria_core::{Error, Result};

/// The seven predictor pairs every Microsoft ADPCM file lists, scaled by 256.
pub(crate) const MS_COEFFICIENTS: [(i32, i32); 7] = [
    (256, 0),
    (512, -256),
    (0, 0),
    (192, 64),
    (240, 0),
    (460, -208),
    (392, -232),
];

const MS_ADAPTATION: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

const IMA_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

fn clamp16(value: i32) -> i16 {
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

fn le16(bytes: &[u8], at: usize) -> i32 {
    i32::from(i16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

/// Microsoft ADPCM: per block and channel a predictor index, a delta and two
/// seed samples (oldest first in the output), then one nibble per sample,
/// high nibble first, channels interleaved.
pub(crate) fn ms(
    data: &[u8],
    channels: usize,
    block_align: usize,
    coefficients: &[(i32, i32)],
) -> Result<Vec<i16>> {
    let header = 7 * channels;
    if channels == 0 || block_align < header {
        return Err(Error::Corrupt("wav: ADPCM block smaller than its header"));
    }
    let mut out = Vec::with_capacity(data.len() * 2);
    for block in data.chunks(block_align) {
        if block.len() < header {
            break;
        }
        let mut state = Vec::with_capacity(channels);
        for ch in 0..channels {
            let (c1, c2) = *coefficients
                .get(usize::from(block[ch]))
                .ok_or(Error::Corrupt("wav: ADPCM predictor index out of range"))?;
            let delta = le16(block, channels + 2 * ch);
            let sample1 = le16(block, 3 * channels + 2 * ch);
            let sample2 = le16(block, 5 * channels + 2 * ch);
            state.push([c1, c2, delta, sample1, sample2]);
        }
        out.extend(state.iter().map(|s| s[4] as i16));
        out.extend(state.iter().map(|s| s[3] as i16));
        let nibbles = block[header..].iter().flat_map(|b| [b >> 4, b & 0x0F]);
        // A block ends on whole frames; a stray nibble of a partial frame is dropped.
        let whole = (block.len() - header) * 2 / channels * channels;
        for (i, nibble) in nibbles.take(whole).enumerate() {
            let [c1, c2, delta, sample1, sample2] = &mut state[i % channels];
            let signed = i32::from(nibble) - if nibble & 8 != 0 { 16 } else { 0 };
            // i64: a file's own coefficients may be any i16, and two products overflow i32.
            let predicted =
                (i64::from(*sample1) * i64::from(*c1) + i64::from(*sample2) * i64::from(*c2)) / 256
                    + i64::from(signed * *delta);
            *sample2 = *sample1;
            *sample1 = predicted.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i32;
            // ffmpeg's cap: the next product stays inside i32.
            *delta = (MS_ADAPTATION[usize::from(nibble)] * *delta / 256).clamp(16, i32::MAX / 768);
            out.push(*sample1 as i16);
        }
    }
    Ok(out)
}

/// IMA ADPCM: per block and channel a seed sample and a step index, then
/// groups of 4 bytes (8 samples) per channel in turn, low nibble first.
/// Each step adds `(2 * magnitude + 1) * step / 8`, as ffmpeg does; the IMA
/// reference truncates three shifted terms instead and can land up to
/// `step / 8` lower.
pub(crate) fn ima(data: &[u8], channels: usize, block_align: usize) -> Result<Vec<i16>> {
    let header = 4 * channels;
    if channels == 0 || block_align < header {
        return Err(Error::Corrupt("wav: ADPCM block smaller than its header"));
    }
    let mut out = Vec::with_capacity(data.len() * 2);
    for block in data.chunks(block_align) {
        if block.len() < header {
            break;
        }
        let mut state = Vec::with_capacity(channels);
        for ch in 0..channels {
            let index = i32::from(block[4 * ch + 2]);
            if index > 88 {
                return Err(Error::Corrupt("wav: ADPCM step index out of range"));
            }
            state.push((le16(block, 4 * ch), index));
        }
        out.extend(state.iter().map(|&(sample, _)| sample as i16));
        let groups = (block.len() - header) / (4 * channels);
        let first = out.len();
        out.resize(first + groups * 8 * channels, 0);
        for group in 0..groups {
            for (ch, (sample, index)) in state.iter_mut().enumerate() {
                let at = header + (group * channels + ch) * 4;
                let nibbles = block[at..at + 4].iter().flat_map(|b| [b & 0x0F, b >> 4]);
                for (k, nibble) in nibbles.enumerate() {
                    // ffmpeg's rounding, not the reference's sum of shifted
                    // steps: up to step/8 apart, and ffmpeg is the oracle.
                    let step = IMA_STEPS[*index as usize];
                    let diff = ((2 * i32::from(nibble & 7) + 1) * step) >> 3;
                    *sample = i32::from(clamp16(if nibble & 8 != 0 {
                        *sample - diff
                    } else {
                        *sample + diff
                    }));
                    *index = (*index + IMA_INDEX[usize::from(nibble & 7)]).clamp(0, 88);
                    out[first + (group * 8 + k) * channels + ch] = *sample as i16;
                }
            }
        }
    }
    Ok(out)
}
