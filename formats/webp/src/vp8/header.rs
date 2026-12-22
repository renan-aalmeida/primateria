//! Key-frame header in the first partition, RFC 6386 sections 9.3-9.11 and 19.2.

use super::bool_decoder::BoolDecoder;
use super::tables::{CoeffProbs, AC_TABLE, COEFF_PROBS, COEFF_UPDATE_PROBS, DC_TABLE};

/// Dequantisation factors, `[dc, ac]` per block type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Quant {
    pub y1: [i32; 2],
    pub y2: [i32; 2],
    pub uv: [i32; 2],
}

/// Loop-filter strength for one (segment, prediction kind); `level == 0` disables it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FilterParams {
    pub level: i32,
    pub interior: i32,
    pub hev_threshold: i32,
}

#[derive(Debug, Clone)]
pub(crate) struct FrameHeader {
    pub update_segment_map: bool,
    pub segment_probs: [u8; 3],
    pub simple_filter: bool,
    pub partitions: usize,
    pub quant: [Quant; 4],
    /// Indexed `[segment][is_4x4]`.
    pub filter: [[FilterParams; 2]; 4],
    pub coeff_probs: CoeffProbs,
    pub skip_prob: Option<u8>,
}

/// Parses everything up to the per-macroblock data. Truncation shows as `bd.eof()`.
pub(crate) fn read_frame_header(bd: &mut BoolDecoder<'_>) -> FrameHeader {
    let _color_space = bd.read_flag();
    let _clamping_type = bd.read_flag();

    let segmentation = bd.read_flag();
    let mut update_segment_map = false;
    let mut segment_probs = [255u8; 3];
    // libwebp defaults: absolute mode with zero values when no feature data is sent.
    let mut absolute = true;
    let mut segment_quant = [0i32; 4];
    let mut segment_level = [0i32; 4];
    if segmentation {
        update_segment_map = bd.read_flag();
        if bd.read_flag() {
            absolute = bd.read_flag();
            for q in &mut segment_quant {
                *q = bd.read_optional_signed(7);
            }
            for level in &mut segment_level {
                *level = bd.read_optional_signed(6);
            }
        }
        if update_segment_map {
            for prob in &mut segment_probs {
                if bd.read_flag() {
                    *prob = bd.read_literal(8) as u8;
                }
            }
        }
    }

    let simple_filter = bd.read_flag();
    let frame_level = bd.read_literal(6) as i32;
    let sharpness = bd.read_literal(3) as i32;
    let mut lf_delta = None;
    if bd.read_flag() {
        let (mut ref_delta, mut mode_delta) = (0, 0);
        if bd.read_flag() {
            // Key frames only use the intra-frame and B_PRED entries.
            let mut refs = [0i32; 4];
            let mut modes = [0i32; 4];
            for delta in refs.iter_mut().chain(modes.iter_mut()) {
                *delta = bd.read_optional_signed(6);
            }
            (ref_delta, mode_delta) = (refs[0], modes[0]);
        }
        lf_delta = Some((ref_delta, mode_delta));
    }

    let partitions = 1usize << bd.read_literal(2);

    let base_q = bd.read_literal(7) as i32;
    let quant_deltas = std::array::from_fn(|_| bd.read_optional_signed(4));

    let _refresh_entropy_probs = bd.read_flag();

    let mut coeff_probs = COEFF_PROBS;
    for (plane, update_plane) in coeff_probs.iter_mut().zip(COEFF_UPDATE_PROBS.iter()) {
        for (band, update_band) in plane.iter_mut().zip(update_plane) {
            for (ctx, update_ctx) in band.iter_mut().zip(update_band) {
                for (prob, &update) in ctx.iter_mut().zip(update_ctx) {
                    if bd.read_bool(update) {
                        *prob = bd.read_literal(8) as u8;
                    }
                }
            }
        }
    }

    let skip_prob = if bd.read_flag() {
        Some(bd.read_literal(8) as u8)
    } else {
        None
    };

    let mut quant = [Quant::default(); 4];
    let mut filter = [[FilterParams::default(); 2]; 4];
    for (segment, (quant, filter)) in quant.iter_mut().zip(filter.iter_mut()).enumerate() {
        let q = match (segmentation, absolute) {
            (false, _) => base_q,
            (true, true) => segment_quant[segment],
            (true, false) => base_q + segment_quant[segment],
        };
        *quant = quant_with(q, quant_deltas);

        if frame_level == 0 {
            continue;
        }
        // Like libvpx and image-webp: clamp after the segment, then after the deltas.
        let mut base = frame_level;
        if segmentation {
            base = if absolute {
                segment_level[segment]
            } else {
                base + segment_level[segment]
            }
            .clamp(0, 63);
        }
        for (is_4x4, params) in filter.iter_mut().enumerate() {
            let mut level = base;
            if let Some((ref_delta, mode_delta)) = lf_delta {
                level += ref_delta;
                if is_4x4 == 1 {
                    level += mode_delta;
                }
                level = level.clamp(0, 63);
            }
            *params = filter_params(level, sharpness);
        }
    }

    FrameHeader {
        update_segment_map,
        segment_probs,
        simple_filter,
        partitions,
        quant,
        filter,
        coeff_probs,
        skip_prob,
    }
}

/// The factors of quantizer index `q` without per-component deltas.
pub(super) fn quant_for(q: i32) -> Quant {
    quant_with(q, [0; 5])
}

/// `deltas` are for Y1 DC, Y2 DC, Y2 AC, UV DC and UV AC. Like libwebp: clamped once,
/// after them.
fn quant_with(q: i32, [y1_dc, y2_dc, y2_ac, uv_dc, uv_ac]: [i32; 5]) -> Quant {
    let dc = |delta: i32, max: i32| DC_TABLE[(q + delta).clamp(0, max) as usize];
    let ac = |delta: i32| AC_TABLE[(q + delta).clamp(0, 127) as usize];
    Quant {
        y1: [dc(y1_dc, 127), ac(0)],
        y2: [dc(y2_dc, 127) * 2, (ac(y2_ac) * 155 / 100).max(8)],
        uv: [dc(uv_dc, 117), ac(uv_ac)],
    }
}

/// RFC 6386 section 15.2: interior limit and high-edge-variance threshold.
fn filter_params(level: i32, sharpness: i32) -> FilterParams {
    if level == 0 {
        return FilterParams::default();
    }
    let mut interior = level;
    if sharpness > 0 {
        interior >>= if sharpness > 4 { 2 } else { 1 };
        interior = interior.min(9 - sharpness);
    }
    let hev_threshold = if level >= 40 {
        2
    } else if level >= 15 {
        1
    } else {
        0
    };
    FilterParams {
        level,
        interior: interior.max(1),
        hev_threshold,
    }
}

#[cfg(test)]
mod tests {
    use super::super::bool_decoder::BoolEncoder;
    use super::*;

    fn optional_signed(enc: &mut BoolEncoder, bits: u32, value: i32) {
        enc.write_bool(128, value != 0);
        if value != 0 {
            enc.write_literal(bits, value.unsigned_abs());
            enc.write_bool(128, value < 0);
        }
    }

    /// Header bits with segmentation, lf deltas and one token-probability update.
    fn header_bytes(base_q: u32, uv_dc_delta: i32, y2_ac_delta: i32, filter_level: u32) -> Vec<u8> {
        let mut enc = BoolEncoder::new();
        enc.write_literal(2, 0); // colour space, clamping type
        enc.write_bool(128, true); // segmentation enabled
        enc.write_bool(128, true); // update map
        enc.write_bool(128, true); // update data
        enc.write_bool(128, false); // delta mode
        for q in [0, -10, 20, 0] {
            optional_signed(&mut enc, 7, q);
        }
        for lf in [0, 5, -70, 0] {
            optional_signed(&mut enc, 6, lf.clamp(-63, 63));
        }
        for prob in [Some(10u32), None, Some(200)] {
            enc.write_bool(128, prob.is_some());
            if let Some(prob) = prob {
                enc.write_literal(8, prob);
            }
        }
        enc.write_bool(128, true); // simple filter
        enc.write_literal(6, filter_level);
        enc.write_literal(3, 2); // sharpness
        enc.write_bool(128, true); // lf adjustments
        enc.write_bool(128, true); // delta update
        for d in [3, 0, 0, 0, -2, 0, 0, 0] {
            optional_signed(&mut enc, 6, d);
        }
        enc.write_literal(2, 2); // four partitions
        enc.write_literal(7, base_q);
        for d in [0, 0, y2_ac_delta, uv_dc_delta, 0] {
            optional_signed(&mut enc, 4, d);
        }
        enc.write_bool(128, false); // refresh entropy probs
        for (i, plane) in COEFF_UPDATE_PROBS.iter().enumerate() {
            for (j, band) in plane.iter().enumerate() {
                for (k, ctx) in band.iter().enumerate() {
                    for (t, &prob) in ctx.iter().enumerate() {
                        let update = (i, j, k, t) == (1, 2, 0, 3);
                        enc.write_bool(prob, update);
                        if update {
                            enc.write_literal(8, 77);
                        }
                    }
                }
            }
        }
        enc.write_bool(128, true);
        enc.write_literal(8, 99);
        enc.finish()
    }

    #[test]
    fn parses_segmentation_filter_and_probabilities() {
        let bytes = header_bytes(60, 0, 0, 20);
        let mut bd = BoolDecoder::new(&bytes);
        let h = read_frame_header(&mut bd);
        assert!(!bd.eof());
        assert!(h.update_segment_map);
        assert_eq!(h.segment_probs, [10, 255, 200]);
        assert!(h.simple_filter);
        assert_eq!(h.partitions, 4);
        assert_eq!(h.skip_prob, Some(99));
        assert_eq!(h.coeff_probs[1][2][0][3], 77);
        assert_eq!(h.coeff_probs[1][2][0][2], COEFF_PROBS[1][2][0][2]);

        // Delta-mode segment quantisers: 60, 50, 80, 60.
        assert_eq!(h.quant[0].y1, [DC_TABLE[60], AC_TABLE[60]]);
        assert_eq!(h.quant[1].y1, [DC_TABLE[50], AC_TABLE[50]]);
        assert_eq!(h.quant[2].y2, [DC_TABLE[80] * 2, AC_TABLE[80] * 155 / 100]);
        assert_eq!(h.quant[3], h.quant[0]);

        // Level 20 + segment delta, clamped, then + ref delta 3 (+ mode delta -2 for 4x4).
        assert_eq!(h.filter[0][0].level, 23);
        assert_eq!(h.filter[0][1].level, 21);
        assert_eq!(h.filter[1][0].level, 28);
        assert_eq!(h.filter[2][0].level, 3); // 20 - 63 clamps to 0 before the deltas
        assert_eq!(h.filter[2][1].level, 1);
        // Sharpness 2 halves the interior limit and caps it at 9 - 2.
        assert_eq!(h.filter[0][0].interior, 7);
        assert_eq!(h.filter[2][1].interior, 1);
        assert_eq!(h.filter[0][0].hev_threshold, 1);
        assert_eq!(h.filter[2][0].hev_threshold, 0);
    }

    #[test]
    fn quantisers_are_clamped() {
        let bytes = header_bytes(127, 15, -15, 20);
        let mut bd = BoolDecoder::new(&bytes);
        let h = read_frame_header(&mut bd);
        assert_eq!(h.quant[2].uv[0], 132); // uv dc caps at index 117
        assert_eq!(h.quant[2].y1[1], AC_TABLE[127]);

        let bytes = header_bytes(0, 0, -15, 20);
        let mut bd = BoolDecoder::new(&bytes);
        let h = read_frame_header(&mut bd);
        assert_eq!(h.quant[0].y2[1], 8); // y2 ac floor
        assert_eq!(h.quant[1].y1[0], DC_TABLE[0]); // 0 - 10 clamps to 0
    }

    #[test]
    fn frame_level_zero_disables_the_loop_filter() {
        let bytes = header_bytes(60, 0, 0, 0);
        let mut bd = BoolDecoder::new(&bytes);
        let h = read_frame_header(&mut bd);
        assert!(h.filter.iter().flatten().all(|f| f.level == 0));
    }

    #[test]
    fn truncated_header_sets_eof() {
        let bytes = header_bytes(60, 0, 0, 20);
        let mut bd = BoolDecoder::new(&bytes[..8]);
        read_frame_header(&mut bd);
        assert!(bd.eof());
    }
}
