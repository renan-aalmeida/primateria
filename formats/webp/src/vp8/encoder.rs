//! VP8 key-frame encoder (RFC 6386): the payload of a `VP8 ` chunk.
//!
//! Every macroblock takes the prediction with the least `error + lambda * bits`.
//! The frame is coded twice: the first pass, less thorough, finds how likely each token
//! is, which the second one needs from its first bit.

use primateria_core::{Error, Result};

use super::bool_decoder::BoolEncoder;
use super::header::quant_for;
use super::predict::{
    predict_4x4, predict_block, B_DC_PRED, B_HD_PRED, B_HE_PRED, B_HU_PRED, B_LD_PRED, B_PRED,
    B_RD_PRED, B_TM_PRED, B_VE_PRED, B_VL_PRED, B_VR_PRED, DC_PRED, H_PRED, TM_PRED, V_PRED,
};
use super::tables::{
    CoeffProbs, BANDS, BMODE_PROBS, CAT3456, COEFF_PROBS, COEFF_UPDATE_PROBS, UV_MODE_PROBS,
    YMODE_PROBS, ZIGZAG,
};
use super::{
    block_pos, idct, implied_sub_mode, load_edges, load_luma_edges, store, yuv, Context, Frame,
    CHROMA_STRIDE, LUMA_STRIDE, START_CODE,
};

/// The size of the first partition, with the modes, has 19 bits.
const MAX_FIRST_PARTITION: usize = (1 << 19) - 1;

/// How freely macroblocks are predicted. An image too large for all the modes to
/// fit in the first partition is coded again with fewer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Modes {
    All,
    Whole,
    DcOnly,
}

/// Codes `rgba`, whose sides are 1 to 16383, as a key frame. Alpha only says how much
/// a pixel's colour matters to its neighbours'.
pub(crate) fn encode(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>> {
    let source = yuv::from_rgba(rgba, width, height);
    let base_q = quantizer(quality);
    for modes in [Modes::All, Modes::Whole, Modes::DcOnly] {
        let mut first = Pass::new(&source, base_q, modes, COEFF_PROBS);
        first.run(None);
        let probs = first.updated_probs();
        let skip_prob = first.skip_prob();

        let mut header = BoolEncoder::new();
        write_frame_header(&mut header, base_q, &probs, skip_prob);
        let mut out = Output {
            modes: header,
            tokens: BoolEncoder::new(),
            skip_prob,
        };
        Pass::new(&source, base_q, modes, probs).run(Some(&mut out));
        let (first_partition, tokens) = (out.modes.finish(), out.tokens.finish());
        if first_partition.len() > MAX_FIRST_PARTITION {
            continue;
        }
        // Key frame, profile 0, shown.
        let tag = 1 << 4 | (first_partition.len() as u32) << 5;
        let mut payload = Vec::with_capacity(10 + first_partition.len() + tokens.len());
        payload.extend_from_slice(&tag.to_le_bytes()[..3]);
        payload.extend_from_slice(&START_CODE);
        payload.extend_from_slice(&(width as u16).to_le_bytes());
        payload.extend_from_slice(&(height as u16).to_le_bytes());
        payload.extend_from_slice(&first_partition);
        payload.extend_from_slice(&tokens);
        return Ok(payload);
    }
    Err(Error::LimitExceeded("webp: lossy image too large"))
}

/// Quality 1 to 100 as a quantizer index, 127 to 0, on the scale that other WebP
/// tools use: 75 is about as good as JPEG at 75.
fn quantizer(quality: u8) -> usize {
    let quality = f64::from(quality.min(100)) / 100.0;
    let linear = if quality < 0.75 {
        quality * 2.0 / 3.0
    } else {
        2.0 * quality - 1.0
    };
    (127.0 * (1.0 - linear.cbrt())) as usize
}

struct Output {
    modes: BoolEncoder,
    tokens: BoolEncoder,
    skip_prob: u8,
}

/// Bits, in 1/256, that a decision with `prob` takes.
#[inline]
fn cost(costs: &[u32; 257], prob: u8, bit: bool) -> u32 {
    let prob = usize::from(prob);
    costs[if bit { 256 - prob } else { prob }]
}

/// The probability a decision about one level is coded with.
#[derive(Clone, Copy)]
enum Node {
    Model(usize),
    Fixed(u8),
}

/// The decisions that code `level` where a level is known to follow.
#[inline]
fn level_tokens(level: i32, mut put: impl FnMut(Node, bool)) {
    use Node::{Fixed, Model};
    let value = level.unsigned_abs();
    put(Model(1), value > 0);
    if value == 0 {
        return;
    }
    put(Model(2), value > 1);
    if value > 1 {
        put(Model(3), value > 4);
        if value <= 4 {
            put(Model(4), value > 2);
            if value > 2 {
                put(Model(5), value > 3);
            }
        } else if value <= 10 {
            put(Model(6), false);
            put(Model(7), value > 6);
            if value <= 6 {
                put(Fixed(159), value > 5);
            } else {
                put(Fixed(165), value > 8);
                put(Fixed(145), (value - 7) & 1 == 1);
            }
        } else {
            // The four last categories start at 3 + (8 << cat).
            let cat = (((value - 3) / 8).ilog2() as usize).min(3);
            put(Model(6), true);
            put(Model(8), cat > 1);
            put(Model(9 + cat / 2), cat % 2 == 1);
            let extra = value - 3 - (8 << cat);
            for (i, &prob) in CAT3456[cat].iter().rev().enumerate().rev() {
                put(Fixed(prob), (extra >> i) & 1 == 1);
            }
        }
    }
    put(Fixed(128), level < 0);
}

/// The context that `level` leaves for the next one.
fn next_ctx(level: i32) -> usize {
    level.unsigned_abs().min(2) as usize
}

/// One more than the last position with a level, or `first`.
fn end_of(levels: &[i32; 16], first: usize) -> usize {
    let last = levels.iter().rposition(|&level| level != 0);
    last.map_or(first, |last| last + 1)
}

/// The decisions that code `levels`, in zigzag order, from position `first`, each with
/// its band and context: the inverse of `read_coefficients`.
fn tokens(
    levels: &[i32; 16],
    first: usize,
    ctx: u8,
    mut put: impl FnMut(usize, usize, Node, bool),
) {
    let end = end_of(levels, first);
    let mut ctx = usize::from(ctx);
    let mut after_zero = false;
    for n in first..end {
        if !after_zero {
            put(BANDS[n], ctx, Node::Model(0), true);
        }
        level_tokens(levels[n], |node, bit| put(BANDS[n], ctx, node, bit));
        ctx = next_ctx(levels[n]);
        after_zero = ctx == 0;
    }
    if end < 16 {
        put(BANDS[end], ctx, Node::Model(0), false);
    }
}

fn put_luma_mode(mode: u8, mut put: impl FnMut(u8, bool)) {
    let p = YMODE_PROBS;
    put(p[0], mode != B_PRED);
    if mode != B_PRED {
        let second = matches!(mode, H_PRED | TM_PRED);
        put(p[1], second);
        if second {
            put(p[3], mode == TM_PRED);
        } else {
            put(p[2], mode == V_PRED);
        }
    }
}

fn put_chroma_mode(mode: u8, mut put: impl FnMut(u8, bool)) {
    let p = UV_MODE_PROBS;
    put(p[0], mode != DC_PRED);
    if mode != DC_PRED {
        put(p[1], mode != V_PRED);
        if mode != V_PRED {
            put(p[2], mode == TM_PRED);
        }
    }
}

/// The inverse of `read_bmode`: the path to each mode in `bmode_tree`.
fn put_sub_mode(mode: u8, p: &[u8; 9], mut put: impl FnMut(u8, bool)) {
    let path: &[(usize, bool)] = match mode {
        B_DC_PRED => &[(0, false)],
        B_TM_PRED => &[(0, true), (1, false)],
        B_VE_PRED => &[(0, true), (1, true), (2, false)],
        B_HE_PRED => &[(0, true), (1, true), (2, true), (3, false), (4, false)],
        B_RD_PRED => &[
            (0, true),
            (1, true),
            (2, true),
            (3, false),
            (4, true),
            (5, false),
        ],
        B_VR_PRED => &[
            (0, true),
            (1, true),
            (2, true),
            (3, false),
            (4, true),
            (5, true),
        ],
        B_LD_PRED => &[(0, true), (1, true), (2, true), (3, true), (6, false)],
        B_VL_PRED => &[
            (0, true),
            (1, true),
            (2, true),
            (3, true),
            (6, true),
            (7, false),
        ],
        B_HD_PRED => &[
            (0, true),
            (1, true),
            (2, true),
            (3, true),
            (6, true),
            (7, true),
            (8, false),
        ],
        B_HU_PRED => &[
            (0, true),
            (1, true),
            (2, true),
            (3, true),
            (6, true),
            (7, true),
            (8, true),
        ],
        _ => unreachable!("ten modes"),
    };
    for &(node, bit) in path {
        put(p[node], bit);
    }
}

fn write_frame_header(out: &mut BoolEncoder, base_q: usize, probs: &CoeffProbs, skip_prob: u8) {
    out.write_literal(2, 0); // colour space, clamping needed
    out.write_literal(1, 0); // no segments
    out.write_literal(1, 0); // normal loop filter

    // The filter strength that brings photos closest to their source.
    out.write_literal(6, base_q as u32 / 2);
    out.write_literal(3, 0); // sharpness
    out.write_literal(1, 0); // no filter adjustments
    out.write_literal(2, 0); // one token partition
    out.write_literal(7, base_q as u32);
    out.write_literal(5, 0); // the same quantizer for every kind of block
    out.write_literal(1, 0); // probabilities last for this frame only
    for_each_prob(|at| {
        let update = COEFF_UPDATE_PROBS[at.0][at.1][at.2][at.3];
        let prob = probs[at.0][at.1][at.2][at.3];
        let changed = prob != COEFF_PROBS[at.0][at.1][at.2][at.3];
        out.write_bool(update, changed);
        if changed {
            out.write_literal(8, u32::from(prob));
        }
    });
    out.write_literal(1, 1); // macroblocks say when they have no tokens
    out.write_literal(8, u32::from(skip_prob));
}

fn for_each_prob(mut each: impl FnMut((usize, usize, usize, usize))) {
    for kind in 0..4 {
        for band in 0..8 {
            for ctx in 0..3 {
                for node in 0..11 {
                    each((kind, band, ctx, node));
                }
            }
        }
    }
}

/// `prob` of `false` seen this often.
fn prob_of(falses: u32, total: u32) -> u8 {
    if total == 0 {
        return 255;
    }
    ((u64::from(falses) * 256 + u64::from(total) / 2) / u64::from(total)).clamp(1, 255) as u8
}

/// One transformed block after quantization.
#[derive(Clone, Copy, Default)]
struct Block {
    /// In zigzag order, as they are coded.
    levels: [i32; 16],
    /// What the decoder sees, in raster order.
    coeffs: [i32; 16],
    /// Squared error of `coeffs`.
    error: u64,
}

impl Block {
    /// Each coefficient at its nearest level, or a little below: smaller ones are
    /// likelier, and what is above a level is too.
    fn new(target: [i32; 16], kind: &Kind) -> Self {
        let mut block = Block::default();
        for (n, &at) in ZIGZAG.iter().enumerate().skip(kind.first) {
            let ac = usize::from(n > 0);
            let step = kind.steps[ac];
            let rounded = (target[at].abs() + step * 7 / 16) as u64;
            let magnitude = ((rounded * kind.inverses[ac]) >> 32) as i32;
            block.levels[n] = magnitude * target[at].signum();
            block.coeffs[at] = block.levels[n] * step;
            block.error += squared(target[at] - block.coeffs[at]);
        }
        block
    }

    fn is_zero(&self) -> bool {
        self.levels == [0; 16]
    }
}

/// The prediction and the coefficients of one macroblock.
#[derive(Clone)]
struct Coded {
    luma: u8,
    sub_modes: [u8; 16],
    chroma: u8,
    y2: Block,
    /// 16 Y, 4 U, 4 V.
    blocks: [Block; 24],
}

/// What a block codes.
#[derive(Clone, Copy)]
struct Kind {
    /// Its first index in the token probabilities.
    probs: usize,
    /// The quantizer steps, `[dc, ac]`.
    steps: [i32; 2],
    /// 1 / `steps` in 32-bit fixed point, as a division per coefficient is slow.
    inverses: [u64; 2],
    /// 1 when the DC goes in the Y2 block.
    first: usize,
    /// What a squared error of 1 is in 1/16 of a pixel's: Y2 is transformed twice.
    weight: u64,
}

/// Bits, in 1/256, of each level by kind, band and context: larger ones count as the
/// last. Contexts 1 and 2 include saying that the block goes on, which context 0 only
/// has to say at its start.
type LevelCosts = [[[[u32; MAX_COSTED + 1]; 3]; 8]; 4];
const MAX_COSTED: usize = 67;

struct Pass<'a> {
    source: &'a Frame,
    /// What a decoder gets, before the loop filter.
    decoded: Frame,
    modes: Modes,
    /// How many of the ten 4x4 modes, those that predict best, are coded to choose one.
    sub_modes_tried: usize,
    y_after_y2: Kind,
    y2: Kind,
    chroma: Kind,
    y_with_dc: Kind,
    /// Squared error in 1/16 that is worth 1/256 of a bit, times 256.
    lambda: u64,
    probs: CoeffProbs,
    costs: [u32; 257],
    level_costs: Box<LevelCosts>,
    /// How often each token decision was false and true.
    counts: [[[[[u32; 2]; 11]; 3]; 8]; 4],
    macroblocks: u32,
    skipped: u32,
}

impl<'a> Pass<'a> {
    fn new(source: &'a Frame, base_q: usize, modes: Modes, probs: CoeffProbs) -> Self {
        let quant = quant_for(base_q as i32);
        let step = quant.y1[1] as u64;
        let costs: [u32; 257] = std::array::from_fn(|prob| match prob {
            0 => 0,
            _ => (-(prob as f64 / 256.0).log2() * 256.0).round() as u32,
        });
        let mut level_costs: Box<LevelCosts> = Box::new([[[[0; MAX_COSTED + 1]; 3]; 8]; 4]);
        for (probs, out) in probs.iter().zip(level_costs.iter_mut()) {
            for (probs, out) in probs.iter().zip(out) {
                for (ctx, (probs, out)) in probs.iter().zip(out).enumerate() {
                    for (level, out) in out.iter_mut().enumerate() {
                        if ctx > 0 {
                            *out = cost(&costs, probs[0], true);
                        }
                        level_tokens(level as i32, |node, bit| {
                            *out += match node {
                                Node::Model(node) => cost(&costs, probs[node], bit),
                                Node::Fixed(prob) => cost(&costs, prob, bit),
                            }
                        });
                    }
                }
            }
        }
        let kind = |probs, steps: [i32; 2], first, weight| Kind {
            probs,
            steps,
            inverses: steps.map(|step| (1u64 << 32).div_ceil(step as u64)),
            first,
            weight,
        };
        Pass {
            source,
            decoded: Frame {
                y: vec![0; source.y.len()],
                u: vec![0; source.u.len()],
                v: vec![0; source.v.len()],
                ..*source
            },
            modes,
            sub_modes_tried: 1,
            y_after_y2: kind(0, quant.y1, 1, 4),
            y2: kind(1, quant.y2, 0, 1),
            chroma: kind(2, quant.uv, 0, 4),
            y_with_dc: kind(3, quant.y1, 0, 4),
            lambda: (step * step * LAMBDA).div_ceil(16),
            probs,
            costs,
            level_costs,
            counts: [[[[[0; 2]; 11]; 3]; 8]; 4],
            macroblocks: 0,
            skipped: 0,
        }
    }

    fn run(&mut self, mut out: Option<&mut Output>) {
        if out.is_some() {
            self.sub_modes_tried = 3;
        }
        let mb_w = self.source.mb_w;
        let mut above = vec![Context::default(); mb_w];
        for mby in 0..self.source.y.len() / (mb_w * 256) {
            let mut left = Context::default();
            for (mbx, top) in above.iter_mut().enumerate() {
                let coded = self.code_macroblock(mbx, mby, top, &left);
                self.finish_macroblock(&coded, top, &mut left, out.as_deref_mut());
            }
        }
    }

    fn bits(&self, levels: &[i32; 16], kind: &Kind, ctx: u8) -> u64 {
        let (probs, level_costs) = (&self.probs[kind.probs], &self.level_costs[kind.probs]);
        let end = end_of(levels, kind.first);
        let mut ctx = usize::from(ctx);
        let mut bits = 0;
        if end > kind.first && ctx == 0 {
            bits = cost(&self.costs, probs[BANDS[kind.first]][0][0], true);
        }
        for n in kind.first..end {
            let value = levels[n].unsigned_abs() as usize;
            bits += level_costs[BANDS[n]][ctx][value.min(MAX_COSTED)];
            ctx = next_ctx(levels[n]);
        }
        if end < 16 {
            bits += cost(&self.costs, probs[BANDS[end]][ctx][0], false);
        }
        u64::from(bits)
    }

    /// `error` counts squared differences of pixels in 1/16.
    fn score(&self, error: u64, bits: u64) -> u64 {
        error * 256 + self.lambda * bits
    }

    fn code_macroblock(&mut self, mbx: usize, mby: usize, top: &Context, left: &Context) -> Coded {
        let mut coded = Coded {
            luma: DC_PRED,
            sub_modes: [B_DC_PRED; 16],
            chroma: DC_PRED,
            y2: Block::default(),
            blocks: [Block::default(); 24],
        };
        self.code_luma(mbx, mby, top, left, &mut coded);
        self.code_chroma(mbx, mby, top, left, &mut coded);
        coded
    }

    fn code_luma(
        &mut self,
        mbx: usize,
        mby: usize,
        top: &Context,
        left: &Context,
        coded: &mut Coded,
    ) {
        let stride = self.source.mb_w * 16;
        let at = mby * 16 * stride + mbx * 16;
        let source: [[u8; 16]; 16] = std::array::from_fn(|i| {
            let start = at + (i / 4) * 4 * stride + (i % 4) * 4;
            std::array::from_fn(|p| self.source.y[start + (p / 4) * stride + p % 4])
        });
        let mut edges = [0u8; LUMA_STRIDE * 17];
        load_luma_edges(&self.decoded, mbx, mby, &mut edges);

        let whole: &[u8] = match self.modes {
            Modes::DcOnly => &[DC_PRED],
            _ => &[DC_PRED, V_PRED, H_PRED, TM_PRED],
        };
        let mut best = u64::MAX;
        let mut predicted = edges;
        for &mode in whole {
            let mut ws = edges;
            predict_block(&mut ws, LUMA_STRIDE, 16, mode, mby > 0, mbx > 0);
            let mut blocks = [Block::default(); 16];
            let mut dcs = [0i32; 16];
            let mut bits = 0;
            put_luma_mode(mode, |prob, bit| {
                bits += u64::from(cost(&self.costs, prob, bit));
            });
            let mut error = 0;
            for (i, block) in blocks.iter_mut().enumerate() {
                let target = forward_dct(&source[i], &ws, block_pos(i), LUMA_STRIDE);
                dcs[i] = target[0];
                *block = Block::new(target, &self.y_after_y2);
                error += self.y_after_y2.weight * block.error;
            }
            bits += self.luma_bits(&blocks, top, left);
            let y2 = Block::new(forward_wht(&dcs), &self.y2);
            bits += self.bits(&y2.levels, &self.y2, top.nz[0] + left.nz[0]);
            error += self.y2.weight * y2.error;
            let score = self.score(error, bits);
            if score < best {
                best = score;
                coded.luma = mode;
                coded.y2 = y2;
                coded.blocks[..16].copy_from_slice(&blocks);
                predicted = ws;
            }
        }

        if self.modes == Modes::All {
            if let Some(pixels) = self.code_sub_blocks(&source, edges, top, left, best, coded) {
                store(
                    &mut self.decoded.y,
                    stride,
                    16,
                    mbx,
                    mby,
                    &pixels,
                    LUMA_STRIDE,
                );
                return;
            }
        }
        let dcs = idct::inverse_wht(&coded.y2.coeffs);
        for (i, block) in coded.blocks[..16].iter_mut().enumerate() {
            block.coeffs[0] = dcs[i];
            idct::idct_add(&block.coeffs, &mut predicted, block_pos(i), LUMA_STRIDE);
        }
        store(
            &mut self.decoded.y,
            stride,
            16,
            mbx,
            mby,
            &predicted,
            LUMA_STRIDE,
        );
    }

    fn luma_bits(&self, blocks: &[Block; 16], top: &Context, left: &Context) -> u64 {
        let (mut nz_top, mut nz_left) = (top.nz, left.nz);
        let mut bits = 0;
        for (i, block) in blocks.iter().enumerate() {
            let (x, y) = (1 + i % 4, 1 + i / 4);
            bits += self.bits(&block.levels, &self.y_after_y2, nz_top[x] + nz_left[y]);
            nz_top[x] = u8::from(!block.is_zero());
            nz_left[y] = nz_top[x];
        }
        bits
    }

    /// Predicts each 4x4 block by itself. The pixels, if that beats `limit`.
    fn code_sub_blocks(
        &self,
        source: &[[u8; 16]; 16],
        mut ws: [u8; LUMA_STRIDE * 17],
        top: &Context,
        left: &Context,
        limit: u64,
        coded: &mut Coded,
    ) -> Option<[u8; LUMA_STRIDE * 17]> {
        for row in [4, 8, 12] {
            ws.copy_within(17..21, row * LUMA_STRIDE + 17);
        }
        let mut blocks = [Block::default(); 16];
        let mut sub_modes = [B_DC_PRED; 16];
        let (mut top, mut left) = (*top, *left);
        let mut bits = 0;
        put_luma_mode(B_PRED, |prob, bit| {
            bits += u64::from(cost(&self.costs, prob, bit));
        });
        let mut total = self.score(0, bits);
        for (i, source) in source.iter().enumerate() {
            let (x, y, pos) = (i % 4, i / 4, block_pos(i));
            let mode_probs = &BMODE_PROBS[usize::from(top.bmodes[x])][usize::from(left.bmodes[y])];
            // The modes that predict best, before looking at what is left to code.
            let mut candidates: [(u64, u8, u64); 10] = std::array::from_fn(|mode| {
                let mode = mode as u8;
                predict_4x4(&mut ws, LUMA_STRIDE, pos, mode);
                let mut bits = 0;
                put_sub_mode(mode, mode_probs, |prob, bit| {
                    bits += u64::from(cost(&self.costs, prob, bit));
                });
                let error = squared_error(source, &ws, pos, LUMA_STRIDE);
                (self.score(16 * error, bits), mode, bits)
            });
            candidates.select_nth_unstable(self.sub_modes_tried - 1);

            let ctx = top.nz[1 + x] + left.nz[1 + y];
            let mut best = u64::MAX;
            for &(_, mode, mode_bits) in &candidates[..self.sub_modes_tried] {
                predict_4x4(&mut ws, LUMA_STRIDE, pos, mode);
                let target = forward_dct(source, &ws, pos, LUMA_STRIDE);
                let block = Block::new(target, &self.y_with_dc);
                let bits = mode_bits + self.bits(&block.levels, &self.y_with_dc, ctx);
                let score = self.score(self.y_with_dc.weight * block.error, bits);
                if score < best {
                    best = score;
                    blocks[i] = block;
                    sub_modes[i] = mode;
                }
            }
            total += best;
            if total >= limit {
                return None;
            }
            predict_4x4(&mut ws, LUMA_STRIDE, pos, sub_modes[i]);
            idct::idct_add(&blocks[i].coeffs, &mut ws, pos, LUMA_STRIDE);
            top.nz[1 + x] = u8::from(!blocks[i].is_zero());
            left.nz[1 + y] = top.nz[1 + x];
            top.bmodes[x] = sub_modes[i];
            left.bmodes[y] = sub_modes[i];
        }
        coded.luma = B_PRED;
        coded.sub_modes = sub_modes;
        coded.y2 = Block::default();
        coded.blocks[..16].copy_from_slice(&blocks);
        Some(ws)
    }

    fn code_chroma(
        &mut self,
        mbx: usize,
        mby: usize,
        top: &Context,
        left: &Context,
        coded: &mut Coded,
    ) {
        let stride = self.source.mb_w * 8;
        let at = mby * 8 * stride + mbx * 8;
        let mut edges = [[0u8; CHROMA_STRIDE * 9]; 2];
        let planes = [&self.decoded.u, &self.decoded.v];
        for (edges, plane) in edges.iter_mut().zip(planes) {
            load_edges(plane, stride, 8, mbx, mby, edges, CHROMA_STRIDE);
        }
        let source: [[u8; 16]; 8] = std::array::from_fn(|i| {
            let plane = if i < 4 {
                &self.source.u
            } else {
                &self.source.v
            };
            let start = at + (i % 4 / 2) * 4 * stride + (i % 2) * 4;
            std::array::from_fn(|p| plane[start + (p / 4) * stride + p % 4])
        });
        let modes: &[u8] = match self.modes {
            Modes::DcOnly => &[DC_PRED],
            _ => &[DC_PRED, V_PRED, H_PRED, TM_PRED],
        };
        let mut best = u64::MAX;
        let mut predicted = edges;
        for &mode in modes {
            let mut ws = edges;
            for ws in &mut ws {
                predict_block(ws, CHROMA_STRIDE, 8, mode, mby > 0, mbx > 0);
            }
            let mut blocks = [Block::default(); 8];
            let mut bits = 0;
            put_chroma_mode(mode, |prob, bit| {
                bits += u64::from(cost(&self.costs, prob, bit));
            });
            let mut error = 0;
            let (mut nz_top, mut nz_left) = (top.nz, left.nz);
            for (i, block) in blocks.iter_mut().enumerate() {
                let (x, y) = chroma_slots(i);
                let target = forward_dct(&source[i], &ws[i / 4], chroma_pos(i), CHROMA_STRIDE);
                *block = Block::new(target, &self.chroma);
                bits += self.bits(&block.levels, &self.chroma, nz_top[x] + nz_left[y]);
                error += self.chroma.weight * block.error;
                nz_top[x] = u8::from(!block.is_zero());
                nz_left[y] = nz_top[x];
            }
            let score = self.score(error, bits);
            if score < best {
                best = score;
                coded.chroma = mode;
                coded.blocks[16..].copy_from_slice(&blocks);
                predicted = ws;
            }
        }
        for (i, block) in coded.blocks[16..].iter().enumerate() {
            idct::idct_add(
                &block.coeffs,
                &mut predicted[i / 4],
                chroma_pos(i),
                CHROMA_STRIDE,
            );
        }
        for (plane, ws) in [&mut self.decoded.u, &mut self.decoded.v]
            .into_iter()
            .zip(&predicted)
        {
            store(plane, stride, 8, mbx, mby, ws, CHROMA_STRIDE);
        }
    }

    /// Writes or counts what `coded` takes and leaves its context to its neighbours.
    fn finish_macroblock(
        &mut self,
        coded: &Coded,
        top: &mut Context,
        left: &mut Context,
        mut out: Option<&mut Output>,
    ) {
        let whole = coded.luma != B_PRED;
        let skip = coded.y2.is_zero() && coded.blocks.iter().all(Block::is_zero);
        self.skipped += u32::from(skip);
        self.macroblocks += 1;

        if let Some(out) = out.as_deref_mut() {
            out.modes.write_bool(out.skip_prob, skip);
            put_luma_mode(coded.luma, |prob, bit| out.modes.write_bool(prob, bit));
        }
        if whole {
            let implied = implied_sub_mode(coded.luma);
            top.bmodes = [implied; 4];
            left.bmodes = [implied; 4];
        } else {
            for (i, &mode) in coded.sub_modes.iter().enumerate() {
                let (x, y) = (i % 4, i / 4);
                let probs = &BMODE_PROBS[usize::from(top.bmodes[x])][usize::from(left.bmodes[y])];
                if let Some(out) = out.as_deref_mut() {
                    put_sub_mode(mode, probs, |prob, bit| out.modes.write_bool(prob, bit));
                }
                top.bmodes[x] = mode;
                left.bmodes[y] = mode;
            }
        }
        if let Some(out) = out.as_deref_mut() {
            put_chroma_mode(coded.chroma, |prob, bit| out.modes.write_bool(prob, bit));
        }

        if skip {
            let kept = (top.nz[0], left.nz[0]);
            top.nz = [0; 9];
            left.nz = [0; 9];
            if !whole {
                (top.nz[0], left.nz[0]) = kept;
            }
            return;
        }
        let kind = if whole {
            self.y_after_y2
        } else {
            self.y_with_dc
        };
        let y2 = whole.then_some((&coded.y2, self.y2, (0, 0)));
        let luma = (0..16).map(|i| (&coded.blocks[i], kind, (1 + i % 4, 1 + i / 4)));
        let chroma = (0..8).map(|i| (&coded.blocks[16 + i], self.chroma, chroma_slots(i)));
        for (block, kind, (x, y)) in y2.into_iter().chain(luma).chain(chroma) {
            let ctx = top.nz[x] + left.nz[y];
            tokens(&block.levels, kind.first, ctx, |band, ctx, node, bit| {
                let prob = match node {
                    Node::Model(node) => {
                        self.counts[kind.probs][band][ctx][node][usize::from(bit)] += 1;
                        self.probs[kind.probs][band][ctx][node]
                    }
                    Node::Fixed(prob) => prob,
                };
                if let Some(out) = out.as_deref_mut() {
                    out.tokens.write_bool(prob, bit);
                }
            });
            top.nz[x] = u8::from(!block.is_zero());
            left.nz[y] = top.nz[x];
        }
    }

    fn skip_prob(&self) -> u8 {
        prob_of(self.macroblocks - self.skipped, self.macroblocks)
    }

    /// The default probabilities, with those changed that save more than they cost.
    fn updated_probs(&self) -> CoeffProbs {
        let mut probs = COEFF_PROBS;
        for_each_prob(|(kind, band, ctx, node)| {
            let [falses, trues] = self.counts[kind][band][ctx][node];
            let old = &mut probs[kind][band][ctx][node];
            let new = prob_of(falses, falses + trues);
            let update = COEFF_UPDATE_PROBS[kind][band][ctx][node];
            let tokens = |prob| {
                u64::from(falses) * u64::from(cost(&self.costs, prob, false))
                    + u64::from(trues) * u64::from(cost(&self.costs, prob, true))
            };
            let keep = tokens(*old) + u64::from(cost(&self.costs, update, false));
            let change = tokens(new) + u64::from(cost(&self.costs, update, true)) + 8 * 256;
            if change < keep {
                *old = new;
            }
        });
        probs
    }
}

/// How much error is worth a bit, against the square of the quantizer step.
const LAMBDA: u64 = 9;

/// Where the U and V blocks 0 to 7 are in `Context::nz`.
fn chroma_slots(i: usize) -> (usize, usize) {
    let base = if i < 4 { 5 } else { 7 };
    (base + i % 2, base + i % 4 / 2)
}

fn chroma_pos(i: usize) -> usize {
    (1 + i % 4 / 2 * 4) * CHROMA_STRIDE + 1 + i % 2 * 4
}

fn squared(difference: i32) -> u64 {
    i64::from(difference).pow(2) as u64
}

fn squared_error(source: &[u8; 16], ws: &[u8], pos: usize, stride: usize) -> u64 {
    let mut sum = 0;
    for (y, row) in source.as_chunks::<4>().0.iter().enumerate() {
        for (a, b) in row.iter().zip(&ws[pos + y * stride..][..4]) {
            sum += u32::from(a.abs_diff(*b)).pow(2);
        }
    }
    u64::from(sum)
}

/// The transform `idct_add` undoes, of `source` less the prediction at `pos` in `ws`.
fn forward_dct(source: &[u8; 16], ws: &[u8], pos: usize, stride: usize) -> [i32; 16] {
    // sqrt(2) * cos(pi/8) and sqrt(2) * sin(pi/8) in 12-bit fixed point.
    const C: i32 = 5352;
    const S: i32 = 2217;
    let butterfly = |[p0, p1, p2, p3]: [i32; 4]| {
        let (a, b, c, d) = (p0 + p3, p1 + p2, p1 - p2, p0 - p3);
        [(a + b) << 12, C * d + S * c, (a - b) << 12, S * d - C * c]
    };
    let mut rows = [[0i32; 4]; 4];
    for (y, (out, source)) in rows.iter_mut().zip(source.as_chunks::<4>().0).enumerate() {
        let above = &ws[pos + y * stride..][..4];
        let residual = std::array::from_fn(|x| i32::from(source[x]) - i32::from(above[x]));
        // Three bits more than whole pixels.
        *out = butterfly(residual).map(|v| (v + (1 << 8)) >> 9);
    }
    let mut out = [0i32; 16];
    for x in 0..4 {
        let column = butterfly(rows.map(|row| row[x]));
        for (y, v) in column.into_iter().enumerate() {
            // Halved, as the inverse divides by 8 what grew by 16.
            out[y * 4 + x] = (v + (1 << 15)) >> 16;
        }
    }
    out
}

/// The transform `inverse_wht` undoes, of the 16 luma DCs.
fn forward_wht(dcs: &[i32; 16]) -> [i32; 16] {
    let butterfly = |[p0, p1, p2, p3]: [i32; 4]| {
        let (a, b, c, d) = (p0 + p3, p1 + p2, p1 - p2, p0 - p3);
        [a + b, c + d, a - b, d - c]
    };
    let mut rows = [[0i32; 4]; 4];
    for (out, row) in rows.iter_mut().zip(dcs.as_chunks::<4>().0) {
        *out = butterfly(*row);
    }
    let mut out = [0i32; 16];
    for x in 0..4 {
        for (y, v) in butterfly(rows.map(|row| row[x])).into_iter().enumerate() {
            out[y * 4 + x] = (v + i32::from(v > 0)) >> 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_transforms_undo_the_inverse_ones() {
        let source: [u8; 16] = std::array::from_fn(|i| (i * 37 % 251) as u8);
        let prediction = [90u8; 16];
        let coeffs = forward_dct(&source, &prediction, 0, 4);
        let mut back = prediction;
        idct::idct_add(&coeffs, &mut back, 0, 4);
        for (a, b) in source.iter().zip(back) {
            assert!(a.abs_diff(b) <= 1, "{source:?} {back:?}");
        }

        let dcs: [i32; 16] = std::array::from_fn(|i| (i as i32 * 731) % 2000 - 1000);
        let back = idct::inverse_wht(&forward_wht(&dcs));
        for (a, b) in dcs.iter().zip(back) {
            assert!(a.abs_diff(b) <= 1, "{dcs:?} {back:?}");
        }
    }

    #[test]
    fn quality_covers_every_quantizer() {
        assert_eq!(quantizer(100), 0);
        assert_eq!(quantizer(0), 127);
        assert!((1..=100).all(|q| quantizer(q) <= quantizer(q - 1)));
    }

    #[test]
    fn every_level_reads_back() {
        use super::super::bool_decoder::BoolDecoder;
        for value in (0..70).chain([2047, 2113, 2114]) {
            for (first, last) in [(0, 0), (0, 15), (1, 9), (3, 3)] {
                let mut levels = [0i32; 16];
                levels[first] = -value;
                levels[last] = value;
                let mut enc = BoolEncoder::new();
                tokens(&levels, first, 1, |band, ctx, node, bit| {
                    let prob = match node {
                        Node::Model(node) => COEFF_PROBS[3][band][ctx][node],
                        Node::Fixed(prob) => prob,
                    };
                    enc.write_bool(prob, bit);
                });
                let bytes = enc.finish();
                let mut out = [0i32; 16];
                let mut dec = BoolDecoder::new(&bytes);
                super::super::read_coefficients(
                    &mut dec,
                    &COEFF_PROBS[3],
                    1,
                    [1, 1],
                    first,
                    &mut out,
                );
                let zigzag: [i32; 16] = std::array::from_fn(|n| out[ZIGZAG[n]]);
                assert_eq!(zigzag, levels, "{value} at {first} and {last}");
            }
        }
    }
}
