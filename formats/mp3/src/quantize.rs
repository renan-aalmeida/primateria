//! Quantization and Huffman coding of one granule's lines ("part 3"), the
//! encoder's mirror of `requantize` and `huffman`. There are no
//! scalefactors: one step, `global_gain`, for every line, so the noise is
//! white.

use crate::bands::LONG_START;
use crate::bits::BitWriter;
use crate::huffman_tables::{PAIR_TABLES, QUAD_CODES, QUAD_LENS, TABLE_SELECT};

/// The largest quantized value: 15 plus 13 linbits.
const MAX_VALUE: f32 = (15 + 8191) as f32;

/// What the side information says about one coded granule of one channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Coded {
    /// `part2_3_length`: there is no part 2.
    pub bits: u32,
    pub big_values: u32,
    pub table_select: [u8; 3],
    pub region0_count: u8,
    pub region1_count: u8,
    pub count1_table: u8,
}

/// `(region0_count, region1_count)` by the number of long bands the big
/// values reach into, as LAME splits them.
#[rustfmt::skip]
const SUBDIVIDE: [(u8, u8); 23] = [
    (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 1), (1, 1), (1, 1), (1, 2), (2, 2), (2, 3), (2, 3),
    (3, 4), (3, 4), (3, 4), (4, 5), (4, 5), (4, 6), (5, 6), (5, 6), (5, 7), (6, 7), (6, 7),
];

/// The tables without linbits, grouped by the largest value they code.
const GROUPS: [(u32, &[u8]); 6] = [
    (1, &[1]),
    (2, &[2, 3]),
    (3, &[5, 6]),
    (5, &[7, 8, 9]),
    (7, &[10, 11, 12]),
    (15, &[13, 15]),
];

/// `|xr|^(3/4)`, once per granule: the gain search then only multiplies.
pub(crate) fn pow34(xr: &[f32; 576]) -> [f32; 576] {
    xr.map(|x| x.abs().powf(0.75))
}

/// `2^(3 (210 - global_gain) / 16)`, which turns `|xr|^(3/4)` into the
/// quantized value: the inverse of the decoder's `2^((global_gain - 210) / 4)`
/// step, raised to 3/4.
fn scale(global_gain: u32) -> f32 {
    (3.0 * (210.0 - global_gain as f32) / 16.0).exp2()
}

/// The smallest `global_gain` that keeps every line within 15 + 8191.
pub(crate) fn min_gain(xr34: &[f32; 576]) -> u32 {
    let max = xr34.iter().fold(0.0f32, |m, &x| m.max(x));
    if max == 0.0 {
        return 0;
    }
    let mut gain = (210.0 + 16.0 / 3.0 * (max / MAX_VALUE).log2())
        .floor()
        .max(0.0) as u32;
    while gain < 255 && quantize_one(max, scale(gain)) > MAX_VALUE as u32 {
        gain += 1;
    }
    gain
}

/// `nint(x - 0.0946)`, the rounding ISO/IEC 11172-3 annex C uses.
fn quantize_one(xr34: f32, scale: f32) -> u32 {
    (xr34 * scale + 0.4054) as u32
}

pub(crate) fn quantize(xr34: &[f32; 576], global_gain: u32, ix: &mut [u32; 576]) {
    let scale = scale(global_gain);
    for (q, &x) in ix.iter_mut().zip(xr34) {
        *q = quantize_one(x, scale);
    }
}

/// Lays out the regions of `ix`, picks the cheapest tables and counts the
/// bits. `rate` is the row of `LONG_START`.
pub(crate) fn code(ix: &[u32; 576], rate: usize) -> Coded {
    let mut end = 576;
    while end >= 2 && ix[end - 1] == 0 && ix[end - 2] == 0 {
        end -= 2;
    }
    let mut big = end;
    while big >= 4 && ix[big - 4..big].iter().all(|&v| v <= 1) {
        big -= 4;
    }
    let bands = LONG_START[rate][..22]
        .iter()
        .filter(|&&start| usize::from(start) < big)
        .count();
    let (region0_count, region1_count) = SUBDIVIDE[bands];
    let mut coded = Coded {
        big_values: (big / 2) as u32,
        region0_count,
        region1_count,
        ..Coded::default()
    };
    for (region, range) in regions(&coded, rate).into_iter().enumerate() {
        let (select, bits) = best_table(&ix[range]);
        coded.table_select[region] = select;
        coded.bits += bits;
    }
    let (table, bits) = best_quad_table(&ix[big..end]);
    coded.count1_table = table;
    coded.bits += bits;
    coded
}

/// The line ranges of the three big-values regions.
fn regions(coded: &Coded, rate: usize) -> [std::ops::Range<usize>; 3] {
    let big = 2 * coded.big_values as usize;
    let r0 = usize::from(coded.region0_count);
    let r1 = usize::from(coded.region1_count);
    let end0 = usize::from(LONG_START[rate][r0 + 1]).min(big);
    let end1 = usize::from(LONG_START[rate][r0 + r1 + 2]).min(big);
    [0..end0, end0..end1, end1..big]
}

/// The bits of `pairs` with table `select` (0-31).
fn pair_bits(pairs: &[u32], select: u8) -> u32 {
    let (table, linbits) = TABLE_SELECT[usize::from(select)];
    let t = &PAIR_TABLES[usize::from(table) - 1];
    let mut bits = 0;
    for pair in pairs.chunks_exact(2) {
        let (x, y) = (pair[0], pair[1]);
        bits += u32::from(t.lens[x.min(15) as usize * t.width + y.min(15) as usize]);
        bits += u32::from(x != 0) + u32::from(y != 0);
        if linbits > 0 {
            bits += u32::from(linbits) * (u32::from(x >= 15) + u32::from(y >= 15));
        }
    }
    bits
}

/// The cheapest table for `pairs` and its bits: among the smallest group of
/// tables that codes the largest value and the next one, or the two linbits
/// tables that cover it.
fn best_table(pairs: &[u32]) -> (u8, u32) {
    let max = pairs.iter().copied().max().unwrap_or(0);
    if max == 0 {
        return (0, 0);
    }
    let mut candidates = Vec::with_capacity(5);
    if let Some(group) = GROUPS.iter().position(|&(top, _)| max <= top) {
        candidates.extend_from_slice(GROUPS[group].1);
        if let Some(&(_, next)) = GROUPS.get(group + 1) {
            candidates.extend_from_slice(next);
        }
    } else {
        for first in [16u8, 24] {
            let fits = (first..first + 8).find(|&select| {
                let linbits = u32::from(TABLE_SELECT[usize::from(select)].1);
                max < 15 + (1 << linbits)
            });
            candidates.extend(fits);
        }
    }
    candidates
        .into_iter()
        .map(|select| (select, pair_bits(pairs, select)))
        .min_by_key(|&(_, bits)| bits)
        .expect("max is at most 15 + 8191, which tables 23 and 31 code")
}

fn quad_index(quad: &[u32]) -> usize {
    quad.iter().fold(0, |index, &v| (index << 1) | v as usize)
}

/// The cheaper count1 table (A or B) for `quads` and its bits.
fn best_quad_table(quads: &[u32]) -> (u8, u32) {
    let (mut a, mut b) = (0, 0);
    for quad in quads.chunks_exact(4) {
        let signs = quad.iter().filter(|&&v| v != 0).count() as u32;
        a += u32::from(QUAD_LENS[0][quad_index(quad)]) + signs;
        b += 4 + signs;
    }
    if b < a {
        (1, b)
    } else {
        (0, a)
    }
}

/// Writes the lines `ix`, with the signs of `xr`, as `code` laid them out.
pub(crate) fn write(
    w: &mut BitWriter,
    ix: &[u32; 576],
    xr: &[f32; 576],
    coded: &Coded,
    rate: usize,
) {
    let sign = |i: usize| u32::from(xr[i] < 0.0);
    for (region, range) in regions(coded, rate).into_iter().enumerate() {
        let select = coded.table_select[region];
        if select == 0 {
            continue;
        }
        let (table, linbits) = TABLE_SELECT[usize::from(select)];
        let t = &PAIR_TABLES[usize::from(table) - 1];
        for i in range.step_by(2) {
            let (x, y) = (ix[i], ix[i + 1]);
            let symbol = x.min(15) as usize * t.width + y.min(15) as usize;
            w.put(u32::from(t.codes[symbol]), u32::from(t.lens[symbol]));
            for (k, value) in [x, y].into_iter().enumerate() {
                if linbits > 0 && value >= 15 {
                    w.put(value - 15, u32::from(linbits));
                }
                if value != 0 {
                    w.put(sign(i + k), 1);
                }
            }
        }
    }
    let table = usize::from(coded.count1_table);
    let big = 2 * coded.big_values as usize;
    let end = big
        + ix[big..]
            .iter()
            .rposition(|&v| v != 0)
            .map_or(0, |last| (last / 4 + 1) * 4);
    for i in (big..end).step_by(4) {
        let quad = &ix[i..i + 4];
        let index = quad_index(quad);
        w.put(
            u32::from(QUAD_CODES[table][index]),
            u32::from(QUAD_LENS[table][index]),
        );
        for (k, &value) in quad.iter().enumerate() {
            if value != 0 {
                w.put(sign(i + k), 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitReader;
    use crate::huffman::decode;
    use crate::sideinfo::Granule;

    /// Codes `ix` and decodes it back with the decoder's Huffman reader.
    fn round_trip(ix: &[u32; 576], xr: &[f32; 576]) -> (Coded, [i32; 576]) {
        let rate = 0;
        let coded = code(ix, rate);
        let mut w = BitWriter::default();
        write(&mut w, ix, xr, &coded, rate);
        assert_eq!(
            w.len, coded.bits as usize,
            "counted bits match written bits"
        );
        let g = Granule {
            big_values: coded.big_values as usize,
            table_select: coded.table_select,
            count1_table: usize::from(coded.count1_table),
            region_end: {
                let r = regions(&coded, rate);
                [r[0].end, r[1].end]
            },
            ..Granule::default()
        };
        let mut out = [0; 576];
        decode(&mut BitReader::new(&w.bytes), &g, w.len, &mut out);
        (coded, out)
    }

    #[test]
    fn every_kind_of_line_decodes_back() {
        let mut ix = [0u32; 576];
        let mut xr = [0.0f32; 576];
        for i in 0..576 {
            // Big values of every size, then a count1 run, then zeros.
            ix[i] = match i {
                0..=9 => [8206, 15, 16, 300, 7, 0, 1, 2, 3, 40][i],
                10..=199 => (i as u32 * 7919) % 23,
                200..=399 => (i as u32 * 31) % 5,
                400..=451 => u32::from(i % 3 == 0),
                _ => 0,
            };
            xr[i] = if i % 2 == 0 { 1.0 } else { -1.0 };
        }
        let (coded, out) = round_trip(&ix, &xr);
        assert_eq!(coded.big_values, 200);
        for i in 0..576 {
            let expected = if xr[i] < 0.0 {
                -(ix[i] as i32)
            } else {
                ix[i] as i32
            };
            assert_eq!(out[i], expected, "line {i}");
        }
    }

    #[test]
    fn silence_and_count1_only_cost_what_they_should() {
        let (coded, out) = round_trip(&[0; 576], &[0.0; 576]);
        assert_eq!((coded.bits, coded.big_values, out), (0, 0, [0; 576]));
        let mut ix = [0u32; 576];
        ix[3] = 1;
        let (coded, out) = round_trip(&ix, &[1.0; 576]);
        assert_eq!((coded.big_values, out[3]), (0, 1));
    }

    #[test]
    fn quantizing_follows_the_decoder_step() {
        // At global_gain 210 the step is 1: 8^(3/4) = 4.76 rounds to 5.
        let mut xr34 = [0.0f32; 576];
        xr34[0] = 8f32.powf(0.75);
        let mut ix = [0; 576];
        quantize(&xr34, 210, &mut ix);
        assert_eq!(ix[0], 5);
        xr34[0] = 1e6f32.powf(0.75);
        let gain = min_gain(&xr34);
        quantize(&xr34, gain, &mut ix);
        assert!(ix[0] <= 8206);
        quantize(&xr34, gain - 1, &mut ix);
        assert!(ix[0] > 8206);
    }
}
