//! VP8 key-frame decoder and encoder (RFC 6386), the payload of a `VP8 ` chunk.

mod bool_decoder;
mod encoder;
mod header;
mod idct;
mod loop_filter;
mod predict;
mod tables;
mod yuv;

use primateria_core::{Error, Limits, Result};

pub(crate) use encoder::encode;

use bool_decoder::BoolDecoder;
use header::{read_frame_header, FrameHeader, Quant};
use loop_filter::MbFilter;
use predict::{
    predict_4x4, predict_block, B_DC_PRED, B_HD_PRED, B_HE_PRED, B_HU_PRED, B_LD_PRED, B_PRED,
    B_RD_PRED, B_TM_PRED, B_VE_PRED, B_VL_PRED, B_VR_PRED, DC_PRED, H_PRED, TM_PRED, V_PRED,
};
use tables::{BANDS, BMODE_PROBS, CAT3456, UV_MODE_PROBS, YMODE_PROBS, ZIGZAG};

const START_CODE: [u8; 3] = [0x9d, 0x01, 0x2a];

fn truncated() -> Error {
    Error::Corrupt("webp: lossy VP8 truncated partition")
}

fn bad_partition_size() -> Error {
    Error::Corrupt("webp: lossy VP8 partition exceeds chunk")
}

/// A decoded frame: macroblock-aligned Y, U and V planes, cropped on conversion.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub width: u32,
    pub height: u32,
    mb_w: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Frame {
    pub(crate) fn to_rgba(&self) -> Vec<u8> {
        yuv::to_rgba(
            [&self.y, &self.u, &self.v],
            self.mb_w * 16,
            self.mb_w * 8,
            self.width as usize,
            self.height as usize,
        )
    }
}

/// Decodes a key frame. Broken data is `Corrupt("webp: lossy VP8 ...")`.
pub(crate) fn decode(data: &[u8], limits: &Limits) -> Result<Frame> {
    let (head, rest) = data
        .split_first_chunk::<10>()
        .ok_or(Error::Corrupt("webp: lossy VP8 frame too short"))?;
    if head[3..6] != START_CODE {
        return Err(Error::Corrupt("webp: lossy VP8 bad start code"));
    }
    let tag = u32::from_le_bytes([head[0], head[1], head[2], 0]);
    if tag & 1 != 0 {
        return Err(Error::Corrupt("webp: lossy VP8 not a key frame"));
    }
    if (tag >> 1) & 7 > 3 {
        return Err(Error::Corrupt("webp: lossy VP8 bad profile"));
    }
    if (tag >> 4) & 1 == 0 {
        return Err(Error::UnsupportedFeature("webp: lossy VP8 hidden frame"));
    }
    // The top two bits of each dimension are an upscaling hint, ignored like libwebp.
    let width = u32::from(u16::from_le_bytes([head[6], head[7]]) & 0x3fff);
    let height = u32::from(u16::from_le_bytes([head[8], head[9]]) & 0x3fff);
    limits.check_dimensions(width, height)?;

    let (first, rest) = rest
        .split_at_checked((tag >> 5) as usize)
        .ok_or_else(bad_partition_size)?;
    let mut modes = BoolDecoder::new(first);
    let header = read_frame_header(&mut modes);
    if modes.eof() {
        return Err(truncated());
    }
    let mut partitions = split_partitions(rest, header.partitions)?;

    let mb_w = width.div_ceil(16) as usize;
    let mb_h = height.div_ceil(16) as usize;
    let mut frame = Frame {
        width,
        height,
        mb_w,
        y: vec![0; mb_w * mb_h * 256],
        u: vec![0; mb_w * mb_h * 64],
        v: vec![0; mb_w * mb_h * 64],
    };
    let mut top = vec![Context::default(); mb_w];
    let mut filters = Vec::with_capacity(mb_w * mb_h);
    for mby in 0..mb_h {
        let mut left = Context::default();
        let count = partitions.len();
        let tokens = &mut partitions[mby % count];
        for (mbx, top) in top.iter_mut().enumerate() {
            let mb = read_mb_header(&mut modes, &header, top, &mut left);
            let mut coeffs = [[0i32; 16]; 24];
            let nonzero = if mb.skip {
                top.nz[1..].fill(0);
                left.nz[1..].fill(0);
                if mb.luma != B_PRED {
                    top.nz[0] = 0;
                    left.nz[0] = 0;
                }
                false
            } else {
                let quant = &header.quant[mb.segment];
                read_residuals(tokens, &header, quant, &mb, top, &mut left, &mut coeffs)
            };
            if modes.eof() || tokens.eof() {
                return Err(truncated());
            }
            reconstruct(&mut frame, mbx, mby, &mb, &coeffs);
            let is_4x4 = mb.luma == B_PRED;
            filters.push(MbFilter {
                params: header.filter[mb.segment][usize::from(is_4x4)],
                inner: is_4x4 || nonzero,
            });
        }
    }
    loop_filter::filter_frame(
        &mut frame.y,
        &mut frame.u,
        &mut frame.v,
        mb_w,
        header.simple_filter,
        &filters,
    );
    Ok(frame)
}

/// Token partitions: `count - 1` little-endian 24-bit sizes, then the data; the last
/// partition takes the rest and must not be empty.
fn split_partitions(data: &[u8], count: usize) -> Result<Vec<BoolDecoder<'_>>> {
    let (sizes, mut data) = data
        .split_at_checked(3 * (count - 1))
        .ok_or_else(bad_partition_size)?;
    let mut partitions = Vec::with_capacity(count);
    for &[b0, b1, b2] in sizes.as_chunks::<3>().0 {
        let size = u32::from_le_bytes([b0, b1, b2, 0]) as usize;
        let (part, rest) = data.split_at_checked(size).ok_or_else(bad_partition_size)?;
        partitions.push(BoolDecoder::new(part));
        data = rest;
    }
    if data.is_empty() {
        return Err(truncated());
    }
    partitions.push(BoolDecoder::new(data));
    Ok(partitions)
}

/// What the macroblocks above and to the left left behind for context modelling.
#[derive(Debug, Clone, Copy, Default)]
struct Context {
    /// Non-zero flags: Y2, then 4 Y, 2 U and 2 V sub-block columns (or rows).
    nz: [u8; 9],
    /// Sub-block modes along the shared edge; B_DC_PRED outside the frame.
    bmodes: [u8; 4],
}

#[derive(Debug, Clone, Copy)]
struct MbHeader {
    segment: usize,
    skip: bool,
    luma: u8,
    bmodes: [u8; 16],
    chroma: u8,
}

/// RFC 6386 section 19.3, key frame: segment, skip flag and intra modes.
fn read_mb_header(
    bd: &mut BoolDecoder<'_>,
    header: &FrameHeader,
    top: &mut Context,
    left: &mut Context,
) -> MbHeader {
    let segment = if header.update_segment_map {
        let p = header.segment_probs;
        if bd.read_bool(p[0]) {
            2 + usize::from(bd.read_bool(p[2]))
        } else {
            usize::from(bd.read_bool(p[1]))
        }
    } else {
        0
    };
    let skip = header.skip_prob.is_some_and(|p| bd.read_bool(p));

    let p = YMODE_PROBS;
    let luma = if !bd.read_bool(p[0]) {
        B_PRED
    } else if !bd.read_bool(p[1]) {
        if bd.read_bool(p[2]) {
            V_PRED
        } else {
            DC_PRED
        }
    } else if bd.read_bool(p[3]) {
        TM_PRED
    } else {
        H_PRED
    };

    let mut bmodes = [B_DC_PRED; 16];
    if luma == B_PRED {
        for (i, mode) in bmodes.iter_mut().enumerate() {
            let (x, y) = (i % 4, i / 4);
            let probs = &BMODE_PROBS[usize::from(top.bmodes[x])][usize::from(left.bmodes[y])];
            *mode = read_bmode(bd, probs);
            top.bmodes[x] = *mode;
            left.bmodes[y] = *mode;
        }
    } else {
        let implied = implied_sub_mode(luma);
        top.bmodes = [implied; 4];
        left.bmodes = [implied; 4];
    }

    let p = UV_MODE_PROBS;
    let chroma = if !bd.read_bool(p[0]) {
        DC_PRED
    } else if !bd.read_bool(p[1]) {
        V_PRED
    } else if bd.read_bool(p[2]) {
        TM_PRED
    } else {
        H_PRED
    };

    MbHeader {
        segment,
        skip,
        luma,
        bmodes,
        chroma,
    }
}

/// The sub-block mode that the neighbours of a macroblock predicted whole assume for it.
fn implied_sub_mode(luma: u8) -> u8 {
    match luma {
        V_PRED => B_VE_PRED,
        H_PRED => B_HE_PRED,
        TM_PRED => B_TM_PRED,
        _ => B_DC_PRED,
    }
}

/// RFC 6386 section 11.2 `bmode_tree`.
fn read_bmode(bd: &mut BoolDecoder<'_>, p: &[u8; 9]) -> u8 {
    if !bd.read_bool(p[0]) {
        return B_DC_PRED;
    }
    if !bd.read_bool(p[1]) {
        return B_TM_PRED;
    }
    if !bd.read_bool(p[2]) {
        return B_VE_PRED;
    }
    if !bd.read_bool(p[3]) {
        if !bd.read_bool(p[4]) {
            return B_HE_PRED;
        }
        return if bd.read_bool(p[5]) {
            B_VR_PRED
        } else {
            B_RD_PRED
        };
    }
    if !bd.read_bool(p[6]) {
        return B_LD_PRED;
    }
    if !bd.read_bool(p[7]) {
        return B_VL_PRED;
    }
    if bd.read_bool(p[8]) {
        B_HU_PRED
    } else {
        B_HD_PRED
    }
}

/// Reads all coefficient blocks of a macroblock into `coeffs` (16 Y, 4 U, 4 V),
/// dequantised, with the Y2 block already folded into the Y DCs. Returns whether
/// any block is non-zero, which turns on the inner-edge loop filter.
fn read_residuals(
    bd: &mut BoolDecoder<'_>,
    header: &FrameHeader,
    quant: &Quant,
    mb: &MbHeader,
    top: &mut Context,
    left: &mut Context,
    coeffs: &mut [[i32; 16]; 24],
) -> bool {
    let probs = &header.coeff_probs;
    let (first, y_probs) = if mb.luma == B_PRED {
        (0, &probs[3])
    } else {
        let mut y2 = [0i32; 16];
        let ctx = top.nz[0] + left.nz[0];
        let n = read_coefficients(bd, &probs[1], ctx, quant.y2, 0, &mut y2);
        top.nz[0] = u8::from(n > 0);
        left.nz[0] = top.nz[0];
        for (block, dc) in coeffs.iter_mut().zip(idct::inverse_wht(&y2)) {
            block[0] = dc;
        }
        (1, &probs[0])
    };

    let mut nonzero = false;
    for (i, block) in coeffs[..16].iter_mut().enumerate() {
        let (x, y) = (1 + i % 4, 1 + i / 4);
        let ctx = top.nz[x] + left.nz[y];
        let n = read_coefficients(bd, y_probs, ctx, quant.y1, first, block);
        top.nz[x] = u8::from(n > first);
        left.nz[y] = top.nz[x];
        nonzero |= n > first || block[0] != 0;
    }
    for (i, block) in coeffs[16..].iter_mut().enumerate() {
        // U uses context slots 5..=6, V 7..=8.
        let base = if i < 4 { 5 } else { 7 };
        let (x, y) = (base + i % 2, base + (i % 4) / 2);
        let ctx = top.nz[x] + left.nz[y];
        let n = read_coefficients(bd, &probs[2], ctx, quant.uv, 0, block);
        top.nz[x] = u8::from(n > 0);
        left.nz[y] = top.nz[x];
        nonzero |= n > 0;
    }
    nonzero
}

/// RFC 6386 section 13: tokens of one block from position `first`, dequantised
/// with `dq = [dc, ac]` and written in raster order. Returns the index after the
/// last token read (16 when no end-of-block token was needed).
fn read_coefficients(
    bd: &mut BoolDecoder<'_>,
    probs: &[[[u8; 11]; 3]; 8],
    ctx: u8,
    dq: [i32; 2],
    first: usize,
    out: &mut [i32; 16],
) -> usize {
    let mut ctx = usize::from(ctx);
    let mut n = first;
    while n < 16 {
        let mut p = &probs[BANDS[n]][ctx];
        if !bd.read_bool(p[0]) {
            return n; // end of block
        }
        while !bd.read_bool(p[1]) {
            // DCT_0: no end-of-block check before the next token.
            n += 1;
            if n == 16 {
                return 16;
            }
            p = &probs[BANDS[n]][0];
        }
        let value = if !bd.read_bool(p[2]) {
            ctx = 1;
            1
        } else {
            ctx = 2;
            read_large_value(bd, p)
        };
        let value = if bd.read_bool(128) { -value } else { value };
        out[ZIGZAG[n]] = value * dq[usize::from(n > 0)];
        n += 1;
    }
    16
}

/// Token values 2 and up: DCT_2..DCT_4 and the extra-bit categories.
fn read_large_value(bd: &mut BoolDecoder<'_>, p: &[u8; 11]) -> i32 {
    if !bd.read_bool(p[3]) {
        if !bd.read_bool(p[4]) {
            return 2;
        }
        return 3 + i32::from(bd.read_bool(p[5]));
    }
    if !bd.read_bool(p[6]) {
        if !bd.read_bool(p[7]) {
            return 5 + i32::from(bd.read_bool(159));
        }
        return 7 + 2 * i32::from(bd.read_bool(165)) + i32::from(bd.read_bool(145));
    }
    let high = usize::from(bd.read_bool(p[8]));
    let low = usize::from(bd.read_bool(p[9 + high]));
    let cat = 2 * high + low;
    let extra = CAT3456[cat]
        .iter()
        .fold(0, |v, &prob| 2 * v + i32::from(bd.read_bool(prob)));
    3 + (8 << cat) + extra
}

/// Luma workspace: one edge column, 16 pixels and 4 top-right pixels per row,
/// under one row of top edge.
const LUMA_STRIDE: usize = 21;
const CHROMA_STRIDE: usize = 9;

/// Predicts and adds residuals for one macroblock, from unfiltered neighbours.
fn reconstruct(frame: &mut Frame, mbx: usize, mby: usize, mb: &MbHeader, coeffs: &[[i32; 16]; 24]) {
    let stride = frame.mb_w * 16;
    let mut ws = [0u8; LUMA_STRIDE * 17];
    load_luma_edges(frame, mbx, mby, &mut ws);
    if mb.luma == B_PRED {
        // Lower rows of 4x4 blocks reuse the top-right pixels from above the macroblock.
        for row in [4, 8, 12] {
            ws.copy_within(17..21, row * LUMA_STRIDE + 17);
        }
        for (i, (&mode, block)) in mb.bmodes.iter().zip(coeffs).enumerate() {
            predict_4x4(&mut ws, LUMA_STRIDE, block_pos(i), mode);
            idct::idct_add(block, &mut ws, block_pos(i), LUMA_STRIDE);
        }
    } else {
        predict_block(&mut ws, LUMA_STRIDE, 16, mb.luma, mby > 0, mbx > 0);
        for (i, block) in coeffs[..16].iter().enumerate() {
            idct::idct_add(block, &mut ws, block_pos(i), LUMA_STRIDE);
        }
    }
    store(&mut frame.y, stride, 16, mbx, mby, &ws, LUMA_STRIDE);

    let stride = frame.mb_w * 8;
    for (plane, blocks) in [
        (&mut frame.u, &coeffs[16..20]),
        (&mut frame.v, &coeffs[20..]),
    ] {
        let mut ws = [0u8; CHROMA_STRIDE * 9];
        load_edges(plane, stride, 8, mbx, mby, &mut ws, CHROMA_STRIDE);
        predict_block(&mut ws, CHROMA_STRIDE, 8, mb.chroma, mby > 0, mbx > 0);
        for (i, block) in blocks.iter().enumerate() {
            let pos = (1 + (i / 2) * 4) * CHROMA_STRIDE + 1 + (i % 2) * 4;
            idct::idct_add(block, &mut ws, pos, CHROMA_STRIDE);
        }
        store(plane, stride, 8, mbx, mby, &ws, CHROMA_STRIDE);
    }
}

/// Where the 4x4 luma block `i` starts in the workspace.
fn block_pos(i: usize) -> usize {
    (1 + (i / 4) * 4) * LUMA_STRIDE + 1 + (i % 4) * 4
}

/// `load_edges` for luma, and the 4 pixels above and right of the macroblock, for the
/// right column of 4x4 blocks.
fn load_luma_edges(frame: &Frame, mbx: usize, mby: usize, ws: &mut [u8; LUMA_STRIDE * 17]) {
    let stride = frame.mb_w * 16;
    load_edges(&frame.y, stride, 16, mbx, mby, ws, LUMA_STRIDE);
    if mby == 0 {
        ws[17..21].fill(127);
    } else {
        let above = (mby * 16 - 1) * stride + mbx * 16;
        if mbx + 1 < frame.mb_w {
            ws[17..21].copy_from_slice(&frame.y[above + 16..above + 20]);
        } else {
            ws[17..21].fill(frame.y[above + 15]);
        }
    }
}

/// Copies the row above (with the top-left corner) and the column to the left of
/// a `size`x`size` macroblock into the workspace edges: 127 above the frame, 129 left of it.
fn load_edges(
    plane: &[u8],
    stride: usize,
    size: usize,
    mbx: usize,
    mby: usize,
    ws: &mut [u8],
    ws_stride: usize,
) {
    let (x0, y0) = (mbx * size, mby * size);
    if mby == 0 {
        ws[..=size].fill(127);
    } else {
        let above = (y0 - 1) * stride + x0;
        ws[1..=size].copy_from_slice(&plane[above..above + size]);
        ws[0] = if mbx == 0 { 129 } else { plane[above - 1] };
    }
    for y in 0..size {
        ws[(y + 1) * ws_stride] = if mbx == 0 {
            129
        } else {
            plane[(y0 + y) * stride + x0 - 1]
        };
    }
}

fn store(
    plane: &mut [u8],
    stride: usize,
    size: usize,
    mbx: usize,
    mby: usize,
    ws: &[u8],
    ws_stride: usize,
) {
    for y in 0..size {
        let dst = (mby * size + y) * stride + mbx * size;
        let src = (y + 1) * ws_stride + 1;
        plane[dst..dst + size].copy_from_slice(&ws[src..src + size]);
    }
}

#[cfg(test)]
mod tests {
    use super::bool_decoder::BoolEncoder;
    use super::tables::COEFF_UPDATE_PROBS;
    use super::*;

    struct Rng(u32);

    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }
    }

    #[derive(Debug, Clone, Copy, Default)]
    struct Options {
        simple: bool,
        level: u32,
        sharpness: u32,
        partitions_log2: u32,
        segments: bool,
        lf_delta: bool,
        skip: bool,
    }

    fn optional_signed(enc: &mut BoolEncoder, bits: u32, value: i32) {
        enc.write_bool(128, value != 0);
        if value != 0 {
            enc.write_literal(bits, value.unsigned_abs());
            enc.write_bool(128, value < 0);
        }
    }

    /// A key frame with a hand-written header and random macroblock and token
    /// data: random input samples the decoder's own probability model, so every
    /// stream is valid and exercises modes, tokens and filters.
    fn synthetic_vp8(width: u16, height: u16, o: Options, seed: u32) -> Vec<u8> {
        let mut rng = Rng(seed);
        let mut enc = BoolEncoder::new();
        enc.write_literal(2, 0); // colour space, clamping type
        enc.write_bool(128, o.segments);
        if o.segments {
            enc.write_bool(128, true); // update map
            enc.write_bool(128, true); // update data
            enc.write_bool(128, false); // delta mode
            for q in [0, -20, 15, 40] {
                optional_signed(&mut enc, 7, q);
            }
            for level in [0, -30, 10, 63] {
                optional_signed(&mut enc, 6, level);
            }
            for prob in [128, 90, 200] {
                enc.write_bool(128, true);
                enc.write_literal(8, prob);
            }
        }
        enc.write_bool(128, o.simple);
        enc.write_literal(6, o.level);
        enc.write_literal(3, o.sharpness);
        enc.write_bool(128, o.lf_delta);
        if o.lf_delta {
            enc.write_bool(128, true);
            for delta in [-5, 0, 0, 0, 12, 0, 0, 0] {
                optional_signed(&mut enc, 6, delta);
            }
        }
        enc.write_literal(2, o.partitions_log2);
        enc.write_literal(7, 40); // base quantiser
        for delta in [2, -3, 4, -5, 6] {
            optional_signed(&mut enc, 4, delta);
        }
        enc.write_bool(128, false); // refresh entropy probs
                                    // Make end-of-block unlikely (p[0] = 50) so blocks carry more coefficients.
        for (i, &prob) in COEFF_UPDATE_PROBS
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .enumerate()
        {
            let update = i % 11 == 0;
            enc.write_bool(prob, update);
            if update {
                enc.write_literal(8, 50);
            }
        }
        enc.write_bool(128, o.skip);
        if o.skip {
            enc.write_literal(8, 100);
        }
        for _ in 0..8000 {
            enc.write_bool(128, rng.next() & 1 == 1);
        }
        let first = enc.finish();

        let count = 1usize << o.partitions_log2;
        let parts: Vec<Vec<u8>> = (0..count)
            .map(|_| (0..6000).map(|_| rng.next() as u8).collect())
            .collect();
        let tag = ((first.len() as u32) << 5) | (1 << 4); // key frame, version 0, shown
        let mut vp8 = tag.to_le_bytes()[..3].to_vec();
        vp8.extend_from_slice(&START_CODE);
        vp8.extend_from_slice(&width.to_le_bytes());
        vp8.extend_from_slice(&height.to_le_bytes());
        vp8.extend_from_slice(&first);
        for part in &parts[..count - 1] {
            vp8.extend_from_slice(&(part.len() as u32).to_le_bytes()[..3]);
        }
        for part in &parts {
            vp8.extend_from_slice(part);
        }
        vp8
    }

    fn riff(vp8: &[u8]) -> Vec<u8> {
        let padded = vp8.len() + (vp8.len() & 1);
        let mut file = b"RIFF".to_vec();
        file.extend_from_slice(&((12 + padded) as u32).to_le_bytes());
        file.extend_from_slice(b"WEBPVP8 ");
        file.extend_from_slice(&(vp8.len() as u32).to_le_bytes());
        file.extend_from_slice(vp8);
        file.resize(20 + padded, 0);
        file
    }

    fn assert_matches_oracle(vp8: &[u8]) {
        let ours = decode(vp8, &Limits::default()).expect("decode").to_rgba();
        let oracle = image::load_from_memory(&riff(vp8))
            .expect("oracle decode")
            .to_rgba8();
        assert_eq!(ours.len(), oracle.as_raw().len());
        let first = ours.iter().zip(oracle.as_raw()).position(|(a, b)| a != b);
        assert_eq!(first, None, "first differing byte");
    }

    #[test]
    fn simple_filter_matches_oracle() {
        for (level, sharpness, seed) in [(20, 0, 1), (40, 5, 2), (63, 7, 3)] {
            let o = Options {
                simple: true,
                level,
                sharpness,
                ..Options::default()
            };
            assert_matches_oracle(&synthetic_vp8(48, 40, o, seed));
        }
    }

    #[test]
    fn segments_deltas_and_skips_match_oracle() {
        for (simple, level, seed) in [(false, 30, 4), (true, 25, 5), (false, 0, 6)] {
            let o = Options {
                simple,
                level,
                sharpness: 2,
                segments: true,
                lf_delta: true,
                skip: true,
                ..Options::default()
            };
            assert_matches_oracle(&synthetic_vp8(33, 47, o, seed));
        }
    }

    #[test]
    fn multiple_token_partitions_match_oracle() {
        for (log2, height, seed) in [(1, 17, 7), (2, 64, 8), (3, 80, 9)] {
            let o = Options {
                level: 15,
                sharpness: 1,
                partitions_log2: log2,
                skip: true,
                ..Options::default()
            };
            assert_matches_oracle(&synthetic_vp8(40, height, o, seed));
        }
    }

    fn corrupt(vp8: &[u8]) -> &'static str {
        match decode(vp8, &Limits::default()) {
            Err(Error::Corrupt(what)) => what,
            other => panic!("expected Corrupt, got {other:?}"),
        }
    }

    fn two_partitions() -> Vec<u8> {
        let o = Options {
            partitions_log2: 1,
            ..Options::default()
        };
        synthetic_vp8(32, 32, o, 10)
    }

    /// Offset of the 3-byte partition size table.
    fn sizes_at(vp8: &[u8]) -> usize {
        10 + (u32::from_le_bytes([vp8[0], vp8[1], vp8[2], 0]) >> 5) as usize
    }

    #[test]
    fn partition_sizes_beyond_the_chunk_are_corrupt() {
        let mut vp8 = two_partitions();
        let at = sizes_at(&vp8);
        vp8[at..at + 3].copy_from_slice(&[0xff, 0xff, 0xff]);
        assert_eq!(corrupt(&vp8), "webp: lossy VP8 partition exceeds chunk");

        let mut vp8 = two_partitions();
        let tag = (0x7ffffu32 << 5) | (1 << 4);
        vp8[..3].copy_from_slice(&tag.to_le_bytes()[..3]);
        assert_eq!(corrupt(&vp8), "webp: lossy VP8 partition exceeds chunk");

        // The size table itself cut short.
        let vp8 = two_partitions();
        let at = sizes_at(&vp8);
        assert_eq!(
            corrupt(&vp8[..at + 2]),
            "webp: lossy VP8 partition exceeds chunk"
        );
    }

    #[test]
    fn truncated_partitions_are_corrupt() {
        let vp8 = two_partitions();
        let at = sizes_at(&vp8);
        // Last partition empty, then a few bytes long.
        assert_eq!(
            corrupt(&vp8[..at + 3 + 6000]),
            "webp: lossy VP8 truncated partition"
        );
        assert_eq!(
            corrupt(&vp8[..at + 3 + 6000 + 4]),
            "webp: lossy VP8 truncated partition"
        );
        // First token partition declared tiny.
        let mut vp8 = two_partitions();
        vp8[at..at + 3].copy_from_slice(&[4, 0, 0]);
        assert_eq!(corrupt(&vp8), "webp: lossy VP8 truncated partition");
        // First partition cut inside the header (which needs about 6 bytes).
        let mut vp8 = two_partitions();
        let tag = (2u32 << 5) | (1 << 4);
        vp8[..3].copy_from_slice(&tag.to_le_bytes()[..3]);
        assert_eq!(corrupt(&vp8), "webp: lossy VP8 truncated partition");
    }

    #[test]
    fn bad_frame_tags_are_rejected() {
        type Edit = fn(&mut Vec<u8>);
        let good = two_partitions();
        let with = |edit: Edit| {
            let mut vp8 = good.clone();
            edit(&mut vp8);
            decode(&vp8, &Limits::default()).unwrap_err()
        };
        let cases: [(Edit, &str); 4] = [
            (|v| v[3] = 0, "webp: lossy VP8 bad start code"),
            (|v| v[0] |= 1, "webp: lossy VP8 not a key frame"),
            (|v| v[0] |= 4 << 1, "webp: lossy VP8 bad profile"),
            (|v| v.truncate(9), "webp: lossy VP8 frame too short"),
        ];
        for (edit, message) in cases {
            assert!(
                matches!(with(edit), Error::Corrupt(m) if m == message),
                "{message}"
            );
        }
        assert!(matches!(
            with(|v| v[0] &= !(1 << 4)),
            Error::UnsupportedFeature("webp: lossy VP8 hidden frame")
        ));
    }

    #[test]
    fn zero_and_oversized_dimensions_are_rejected() {
        let mut vp8 = two_partitions();
        vp8[6..8].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(corrupt(&vp8), "dimensions: zero");

        let mut vp8 = two_partitions();
        vp8[6..10].copy_from_slice(&[0xff, 0x3f, 0xff, 0x3f]); // 16383 x 16383
        assert!(matches!(
            decode(&vp8, &Limits::default()).unwrap_err(),
            Error::LimitExceeded("pixels")
        ));
    }

    #[test]
    fn scale_bits_are_ignored() {
        let vp8 = two_partitions();
        let mut scaled = vp8.clone();
        scaled[7] |= 0xc0;
        scaled[9] |= 0x40;
        let frame = decode(&scaled, &Limits::default()).unwrap();
        assert_eq!((frame.width, frame.height), (32, 32));
        assert_eq!(
            frame.to_rgba(),
            decode(&vp8, &Limits::default()).unwrap().to_rgba()
        );
    }

    #[test]
    fn decoding_is_deterministic() {
        let o = Options {
            level: 30,
            segments: true,
            skip: true,
            ..Options::default()
        };
        let vp8 = synthetic_vp8(40, 24, o, 11);
        let a = decode(&vp8, &Limits::default()).unwrap().to_rgba();
        let b = decode(&vp8, &Limits::default()).unwrap().to_rgba();
        assert_eq!(a, b);
    }
}
