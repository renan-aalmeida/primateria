//! Huffman decoding of the big-values and count1 regions ("part 3").

use std::sync::OnceLock;

use crate::bits::BitReader;
use crate::huffman_tables::{PAIR_TABLES, QUAD_CODES, QUAD_LENS, TABLE_SELECT};
use crate::sideinfo::Granule;

/// A binary decoding tree. Each node holds its two children: a positive
/// value is a node index, a negative one the leaf `-(symbol + 1)`, and 0 a
/// missing branch (no table has one; see the test).
type Tree = Vec<[i16; 2]>;

fn build(codes: &[u16], lens: &[u8]) -> Tree {
    let mut tree = vec![[0i16; 2]];
    for (symbol, (&code, &len)) in codes.iter().zip(lens).enumerate() {
        let mut node = 0;
        for depth in (0..u32::from(len)).rev() {
            let bit = ((u32::from(code) >> depth) & 1) as usize;
            if depth == 0 {
                tree[node][bit] = -(symbol as i16) - 1;
            } else {
                if tree[node][bit] <= 0 {
                    tree.push([0; 2]);
                    tree[node][bit] = (tree.len() - 1) as i16;
                }
                node = tree[node][bit] as usize;
            }
        }
    }
    tree
}

struct Trees {
    pairs: Vec<Tree>,
    quads: [Tree; 2],
}

fn trees() -> &'static Trees {
    static TREES: OnceLock<Trees> = OnceLock::new();
    TREES.get_or_init(|| Trees {
        pairs: PAIR_TABLES.iter().map(|t| build(t.codes, t.lens)).collect(),
        quads: [
            build(&QUAD_CODES[0], &QUAD_LENS[0]),
            build(&QUAD_CODES[1], &QUAD_LENS[1]),
        ],
    })
}

/// The next symbol, or `None` on a missing branch. Children always come
/// after their parent, so the walk ends within the tree's depth.
fn symbol(tree: &Tree, r: &mut BitReader<'_>) -> Option<usize> {
    let mut node = 0;
    loop {
        let next = tree.get(node)?[r.bit()];
        if next < 0 {
            return Some((-(i32::from(next) + 1)) as usize);
        }
        if next == 0 {
            return None;
        }
        node = next as usize;
    }
}

fn signed(r: &mut BitReader<'_>, magnitude: i32) -> i32 {
    if magnitude != 0 && r.bit() == 1 {
        -magnitude
    } else {
        magnitude
    }
}

/// Decodes the quantized lines of one granule from `r` up to bit `end`
/// (the end of its part 2-3 data). Lines past the decoded ones are zero.
///
/// Like ffmpeg, a count1 quadruple that runs past `end` is dropped (some
/// encoders count part2_3_length short). A missing code or a big-values
/// region that runs past `end` ends decoding there: corrupt data gives
/// zeros, never a panic.
pub(crate) fn decode(r: &mut BitReader<'_>, g: &Granule, end: usize, out: &mut [i32; 576]) {
    *out = [0; 576];
    let trees = trees();
    let big = (g.big_values * 2).min(576);
    let mut i = 0;
    for region in 0..3 {
        let region_end = if region < 2 {
            g.region_end[region].min(big)
        } else {
            big
        };
        let (table, linbits) = TABLE_SELECT[usize::from(g.table_select[region] & 31)];
        if table == 0 {
            i = i.max(region_end);
            continue;
        }
        let tree = &trees.pairs[usize::from(table) - 1];
        let width = PAIR_TABLES[usize::from(table) - 1].width;
        while i < region_end {
            let Some(sym) = symbol(tree, r) else {
                return;
            };
            let (mut x, mut y) = ((sym / width) as i32, (sym % width) as i32);
            if linbits > 0 && x == 15 {
                x += r.read(u32::from(linbits)) as i32;
            }
            let x = signed(r, x);
            if linbits > 0 && y == 15 {
                y += r.read(u32::from(linbits)) as i32;
            }
            let y = signed(r, y);
            if r.pos() > end {
                return;
            }
            out[i] = x;
            out[i + 1] = y;
            i += 2;
        }
    }
    let tree = &trees.quads[g.count1_table & 1];
    while i + 4 <= 576 && r.pos() < end {
        let Some(sym) = symbol(tree, r) else {
            return;
        };
        let mut quad = [0; 4];
        for (k, value) in quad.iter_mut().enumerate() {
            *value = signed(r, ((sym >> (3 - k)) & 1) as i32);
        }
        if r.pos() > end {
            return;
        }
        out[i..i + 4].copy_from_slice(&quad);
        i += 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every table is a complete prefix code: no code is a prefix of another
    /// (each lands on its own empty leaf) and the Kraft sum is exactly 1, so
    /// every bit string decodes. This catches any mistyped code or length.
    #[test]
    fn every_table_is_a_complete_prefix_code() {
        let tables = PAIR_TABLES.iter().map(|t| (t.codes, t.lens)).chain([
            (&QUAD_CODES[0][..], &QUAD_LENS[0][..]),
            (&QUAD_CODES[1][..], &QUAD_LENS[1][..]),
        ]);
        for (n, (codes, lens)) in tables.enumerate() {
            assert_eq!(codes.len(), lens.len(), "table {n}");
            let kraft: u64 = lens.iter().map(|&l| 1u64 << (32 - l)).sum();
            assert_eq!(kraft, 1 << 32, "table {n}: Kraft sum");
            let tree = build(codes, lens);
            for (symbol, (&code, &len)) in codes.iter().zip(lens).enumerate() {
                assert!(
                    u32::from(code) >> len == 0,
                    "table {n}: code {symbol} too long"
                );
                let bytes = (u32::from(code) << (32 - u32::from(len))).to_be_bytes();
                let mut r = BitReader::new(&bytes);
                assert_eq!(super::symbol(&tree, &mut r), Some(symbol), "table {n}");
                assert_eq!(r.pos(), usize::from(len), "table {n}: code {symbol}");
            }
            assert!(
                tree.iter().flatten().all(|&child| child != 0),
                "table {n}: gap"
            );
        }
    }

    fn granule(table: u8, big_values: usize) -> Granule {
        Granule {
            big_values,
            table_select: [table; 3],
            region_end: [576, 576],
            ..Granule::default()
        }
    }

    #[test]
    fn decodes_pairs_with_linbits_and_signs() {
        // Table 16 (linbits 1): x = 15 is code 0x000c (9 bits) for (15, 0).
        // (15, 0): 000001100, linbits 1, sign 1 -> -16; y = 0 has no sign.
        // Then count1 table A: vwxy 0000 is code '1'.
        let bits = [0b0000_0110, 0b0111_0000];
        let mut r = BitReader::new(&bits);
        let mut out = [0; 576];
        decode(&mut r, &granule(16, 1), 12, &mut out);
        assert_eq!(&out[..6], &[-16, 0, 0, 0, 0, 0]);
        assert_eq!(r.pos(), 12);
    }

    #[test]
    fn drops_a_count1_quad_that_overruns_and_stops_on_overruns() {
        // Count1 table B is 4 bits, inverted: 1110 is vwxy 0001, then its
        // sign; 1100 is vwxy 0011 and needs two signs.
        let bits = [0b1110_0110, 0b0000_0000];
        let mut out = [0; 576];
        let mut r = BitReader::new(&bits);
        decode(
            &mut r,
            &Granule {
                count1_table: 1,
                ..Granule::default()
            },
            10,
            &mut out,
        );
        assert_eq!(
            &out[..8],
            &[0, 0, 0, 1, 0, 0, 0, 0],
            "second quad needs 11 bits"
        );
        // A big-values pair past the end is dropped too, and so is the rest:
        // table 1 codes (1, 1) as 000 plus two signs.
        let mut r = BitReader::new(&[0; 8]);
        decode(&mut r, &granule(1, 4), 4, &mut out);
        assert!(out.iter().all(|&v| v == 0));
        let mut r = BitReader::new(&[0; 8]);
        decode(&mut r, &granule(1, 4), 5, &mut out);
        assert_eq!(&out[..4], &[1, 1, 0, 0]);
    }

    #[test]
    fn corrupt_input_never_reads_more_than_576_lines() {
        let noise: Vec<u8> = (0..4000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let mut out = [0; 576];
        for table in 0..32 {
            let mut r = BitReader::new(&noise);
            let g = Granule {
                big_values: 288,
                table_select: [table, table, table],
                region_end: [100, 300],
                ..Granule::default()
            };
            decode(&mut r, &g, noise.len() * 8, &mut out);
        }
    }
}
