//! Codebooks (spec section 3): Huffman trees over codeword lengths and the
//! VQ lookup tables of types 1 and 2.

use primateria_core::{Error, Result};

use crate::bits::{ilog, BitReader};

/// A tree slot holding an entry number rather than a child node.
const LEAF: u32 = 1 << 31;

/// Bits looked up at once before walking the tree bit by bit.
const FAST: u32 = 8;

pub(crate) struct Codebook {
    pub dimensions: usize,
    /// Node 0 is the root; a slot is 0 (no codeword), `LEAF | entry` or the
    /// index of a child node.
    tree: Vec<[u32; 2]>,
    /// For every value of the next `FAST` bits (first read in the low bit):
    /// the slot the walk reaches and the bits it took.
    fast: Vec<(u32, u8)>,
    lookup: Option<Lookup>,
}

struct Lookup {
    minimum: f32,
    delta: f32,
    sequence: bool,
    /// Type 1: values per dimension, the lattice side. Type 2: `None`, one
    /// multiplicand per entry and dimension.
    lattice: Option<u32>,
    multiplicands: Vec<u16>,
    entries: u32,
    /// Every entry's vector, `dimensions` values each, once `expand` ran;
    /// empty when it did not fit the budget.
    vectors: Vec<f32>,
}

pub(crate) fn truncated() -> Error {
    Error::Corrupt("vorbis: truncated setup header")
}

pub(crate) fn get(r: &mut BitReader<'_>, n: u32) -> Result<u32> {
    r.read(n).ok_or_else(truncated)
}

impl Codebook {
    /// Reads one codebook. `budget` is how many more entries the setup may
    /// declare; it bounds the allocation of ordered books, whose lengths cost
    /// almost no bits: past it, `LimitExceeded("vorbis: codebook entries")`.
    ///
    /// `Corrupt("vorbis: bad codebook sync")`, `Corrupt("vorbis: empty
    /// codebook")`, `Corrupt("vorbis: bad codebook lengths")` (an
    /// over- or underfull Huffman tree), `Corrupt("vorbis: bad codebook lookup
    /// type")` and the truncated header error.
    pub(crate) fn parse(r: &mut BitReader<'_>, budget: &mut u64) -> Result<Self> {
        if get(r, 24)? != 0x56_4342 {
            return Err(Error::Corrupt("vorbis: bad codebook sync"));
        }
        let dimensions = get(r, 16)?;
        let entries = get(r, 24)?;
        if dimensions == 0 || entries == 0 {
            return Err(Error::Corrupt("vorbis: empty codebook"));
        }
        let ordered = get(r, 1)? == 1;
        // An unordered book spends at least one bit per entry.
        if !ordered && entries as usize > r.remaining() {
            return Err(truncated());
        }
        *budget = budget
            .checked_sub(u64::from(entries))
            .ok_or(Error::LimitExceeded("vorbis: codebook entries"))?;
        let mut lengths = vec![0u8; entries as usize];
        if ordered {
            const BAD: Error = Error::Corrupt("vorbis: bad codebook lengths");
            let mut length = get(r, 5)? + 1;
            let mut entry = 0;
            while entry < entries {
                if length > 32 {
                    return Err(BAD);
                }
                let count = get(r, ilog(entries - entry))?;
                let end = entry
                    .checked_add(count)
                    .filter(|&e| e <= entries)
                    .ok_or(BAD)?;
                lengths[entry as usize..end as usize].fill(length as u8);
                entry = end;
                length += 1;
            }
        } else {
            let sparse = get(r, 1)? == 1;
            for length in lengths.iter_mut() {
                if !sparse || get(r, 1)? == 1 {
                    *length = get(r, 5)? as u8 + 1;
                }
            }
        }
        let tree = build_tree(&lengths)?;
        let lookup = match get(r, 4)? {
            0 => None,
            kind @ (1 | 2) => {
                let minimum = float32_unpack(get(r, 32)?);
                let delta = float32_unpack(get(r, 32)?);
                let bits = get(r, 4)? + 1;
                let sequence = get(r, 1)? == 1;
                let (lattice, count) = if kind == 1 {
                    let side = lookup1_values(entries, dimensions);
                    (Some(side), u64::from(side))
                } else {
                    (None, u64::from(entries) * u64::from(dimensions))
                };
                if count * u64::from(bits) > r.remaining() as u64 {
                    return Err(truncated());
                }
                let multiplicands = (0..count)
                    .map(|_| get(r, bits).map(|v| v as u16))
                    .collect::<Result<_>>()?;
                Some(Lookup {
                    minimum,
                    delta,
                    sequence,
                    lattice,
                    multiplicands,
                    entries,
                    vectors: Vec::new(),
                })
            }
            _ => return Err(Error::Corrupt("vorbis: bad codebook lookup type")),
        };
        let fast = fast_table(&tree);
        Ok(Codebook {
            dimensions: dimensions as usize,
            tree,
            fast,
            lookup,
        })
    }

    pub(crate) fn has_lookup(&self) -> bool {
        self.lookup.is_some()
    }

    /// Reads one codeword and gives its entry number. `None` at the end of
    /// the packet, and for a bit pattern that is no codeword, which is
    /// treated as the end of the packet too, as libvorbis does.
    pub(crate) fn decode(&self, r: &mut BitReader<'_>) -> Option<u32> {
        let (mut slot, taken) = self.fast[r.peek(FAST) as usize];
        if usize::from(taken) > r.remaining() {
            // The walk would run out of bits first.
            r.exhaust();
            return None;
        }
        r.skip(usize::from(taken));
        loop {
            if slot & LEAF != 0 {
                return Some(slot & !LEAF);
            }
            if slot == 0 {
                r.exhaust();
                return None;
            }
            let bit = usize::from(r.bit()?);
            slot = self.tree.get(slot as usize)?[bit];
        }
    }

    /// Computes every entry's VQ vector ahead, if they fit in `floats` more
    /// values; `vector` then copies instead of computing.
    pub(crate) fn expand(&mut self, floats: &mut u64) {
        let dimensions = self.dimensions;
        let Some(lookup) = &self.lookup else {
            return;
        };
        let count = u64::from(lookup.entries) * dimensions as u64;
        let Some(left) = floats.checked_sub(count) else {
            return;
        };
        *floats = left;
        let mut vectors = vec![0.0; count as usize];
        for (entry, out) in vectors.chunks_exact_mut(dimensions).enumerate() {
            self.compute(entry as u32, out);
        }
        if let Some(lookup) = &mut self.lookup {
            lookup.vectors = vectors;
        }
    }

    /// Writes the `dimensions` values of `entry`'s VQ vector (spec 3.2.1)
    /// to `out`; zeros for a book without a lookup table.
    pub(crate) fn vector(&self, entry: u32, out: &mut [f32]) {
        if let Some(lookup) = &self.lookup {
            let start = entry as usize * self.dimensions;
            if let Some(values) = lookup.vectors.get(start..start + self.dimensions) {
                for (slot, &value) in out.iter_mut().zip(values) {
                    *slot = value;
                }
                return;
            }
        }
        self.compute(entry, out);
    }

    fn compute(&self, entry: u32, out: &mut [f32]) {
        let Some(lookup) = &self.lookup else {
            out.fill(0.0);
            return;
        };
        let mut last = 0.0;
        // Type 1 digit i is (entry / side^i) % side: peel one digit per step.
        let mut rest = entry;
        for i in 0..self.dimensions {
            let offset = match lookup.lattice {
                Some(side) => {
                    let digit = rest % side;
                    rest /= side;
                    digit as usize
                }
                None => (u64::from(entry) * self.dimensions as u64 + i as u64) as usize,
            };
            let multiplicand = lookup.multiplicands.get(offset).copied().unwrap_or(0);
            let value = f32::from(multiplicand) * lookup.delta + lookup.minimum + last;
            if lookup.sequence {
                last = value;
            }
            if let Some(slot) = out.get_mut(i) {
                *slot = value;
            }
        }
    }
}

/// Assigns codewords per spec 3.2.1: each used entry, in order, takes the
/// lowest free codeword of its length. Codewords are kept MSB-aligned in 32
/// bits; `available[l]` is the free node at depth `l`, 0 for none.
fn build_tree(lengths: &[u8]) -> Result<Vec<[u32; 2]>> {
    const BAD: Error = Error::Corrupt("vorbis: bad codebook lengths");
    let mut available = [0u32; 33];
    let mut tree = vec![[0u32; 2]];
    let mut used = 0;
    for (entry, &length) in lengths.iter().enumerate() {
        let length = usize::from(length);
        if length == 0 {
            continue;
        }
        let code = if used == 0 {
            for (depth, slot) in available.iter_mut().enumerate().take(length + 1).skip(1) {
                *slot = 1 << (32 - depth);
            }
            0
        } else {
            let mut depth = length;
            while depth > 0 && available[depth] == 0 {
                depth -= 1;
            }
            if depth == 0 {
                return Err(BAD);
            }
            let code = available[depth];
            available[depth] = 0;
            for (below, slot) in available
                .iter_mut()
                .enumerate()
                .take(length + 1)
                .skip(depth + 1)
            {
                *slot = code + (1 << (32 - below));
            }
            code
        };
        used += 1;
        let mut node = 0;
        for depth in 0..length {
            let bit = ((code >> (31 - depth)) & 1) as usize;
            let slot = tree[node][bit];
            if depth + 1 == length {
                if slot != 0 {
                    return Err(BAD);
                }
                tree[node][bit] = LEAF | entry as u32;
            } else if slot & LEAF != 0 {
                return Err(BAD);
            } else if slot == 0 {
                tree.push([0; 2]);
                tree[node][bit] = (tree.len() - 1) as u32;
                node = tree.len() - 1;
            } else {
                node = slot as usize;
            }
        }
    }
    // An underfull tree is invalid, except for a single used entry: ffmpeg
    // reads its all-zero codeword of whatever length.
    if used > 1 && available.iter().any(|&a| a != 0) {
        return Err(BAD);
    }
    Ok(tree)
}

/// Walks `tree` for each value of the next `FAST` bits, low bit first, until
/// a leaf, a missing branch or `FAST` bits.
fn fast_table(tree: &[[u32; 2]]) -> Vec<(u32, u8)> {
    (0..1u32 << FAST)
        .map(|bits| {
            let mut node = 0;
            for depth in 0..FAST {
                let slot = tree[node][((bits >> depth) & 1) as usize];
                if slot & LEAF != 0 || slot == 0 || depth + 1 == FAST {
                    return (slot, depth as u8 + 1);
                }
                node = slot as usize;
            }
            unreachable!()
        })
        .collect()
}

/// The spec's `float32_unpack`: a 21-bit mantissa, a sign and a 10-bit
/// exponent biased by 788.
pub(crate) fn float32_unpack(x: u32) -> f32 {
    let mantissa = f64::from(x & 0x1F_FFFF);
    let exponent = ((x & 0x7FE0_0000) >> 21) as i32;
    let value = mantissa * 2f64.powi(exponent - 788);
    (if x & 0x8000_0000 != 0 { -value } else { value }) as f32
}

/// The greatest `r` with `r^dimensions <= entries` (spec 9.2.3).
fn lookup1_values(entries: u32, dimensions: u32) -> u32 {
    let fits = |r: u64| {
        let mut power = 1u64;
        for _ in 0..dimensions {
            power *= r;
            if power > u64::from(entries) {
                return false;
            }
        }
        true
    };
    let mut r = f64::from(entries).powf(1.0 / f64::from(dimensions)) as u64;
    while r > 1 && !fits(r) {
        r -= 1;
    }
    while fits(r + 1) {
        r += 1;
    }
    r as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;

    fn start(dimensions: u32, entries: u32, ordered: bool) -> BitWriter {
        let mut w = BitWriter::default();
        w.put(0x56_4342, 24).put(dimensions, 16).put(entries, 24);
        w.put(u32::from(ordered), 1);
        w
    }

    fn parse(w: &BitWriter, budget: u64) -> Result<Codebook> {
        Codebook::parse(&mut BitReader::new(&w.bytes), &mut { budget })
    }

    #[test]
    fn huge_claims_fail_before_allocating() {
        // Ordered lengths for 2^24 - 1 entries cost 29 bits: the budget stops them.
        let mut w = start(1, (1 << 24) - 1, true);
        w.put(23, 5).put((1 << 24) - 1, 24).put(0, 4);
        assert!(matches!(
            parse(&w, 100_000),
            Err(Error::LimitExceeded("vorbis: codebook entries"))
        ));
        // Unordered lengths cost a bit per entry at least.
        let mut w = start(1, 1 << 20, false);
        w.put(0, 32);
        assert!(matches!(
            parse(&w, u64::MAX),
            Err(Error::Corrupt("vorbis: truncated setup header"))
        ));
        // 65535 dimensions x 2 entries of 16-bit multiplicands: not in the input.
        let mut w = start(65_535, 2, false);
        w.put(0, 1)
            .put(0, 5)
            .put(0, 5)
            .put(2, 4)
            .put(0, 32)
            .put(0, 32)
            .put(15, 4)
            .put(0, 1);
        assert!(matches!(
            parse(&w, u64::MAX),
            Err(Error::Corrupt("vorbis: truncated setup header"))
        ));
    }

    #[test]
    fn bad_lengths_are_corrupt() {
        // Ordered: a run of 7 entries in a 4-entry book.
        let mut w = start(1, 4, true);
        w.put(0, 5).put(7, 3);
        assert!(matches!(
            parse(&w, u64::MAX),
            Err(Error::Corrupt("vorbis: bad codebook lengths"))
        ));
        // Unordered: three codewords of length 1.
        let mut w = start(1, 3, false);
        w.put(0, 1).put(0, 5).put(0, 5).put(0, 5).put(0, 4);
        assert!(matches!(
            parse(&w, u64::MAX),
            Err(Error::Corrupt("vorbis: bad codebook lengths"))
        ));
        assert!(matches!(
            parse(&start(0, 3, false), u64::MAX),
            Err(Error::Corrupt("vorbis: empty codebook"))
        ));
    }

    /// The codeword of each entry, as the bit string read from the stream.
    fn codewords(lengths: &[u8]) -> Vec<String> {
        let tree = build_tree(lengths).unwrap();
        let mut out = vec![String::new(); lengths.len()];
        let mut stack = vec![(0usize, String::new())];
        while let Some((node, prefix)) = stack.pop() {
            for bit in 0..2 {
                let slot = tree[node][bit];
                let code = format!("{prefix}{bit}");
                if slot & LEAF != 0 {
                    out[(slot & !LEAF) as usize] = code;
                } else if slot != 0 {
                    stack.push((slot as usize, code));
                }
            }
        }
        out
    }

    #[test]
    fn assigns_the_spec_example_codewords() {
        // Spec 3.2.1: lengths 2 4 4 4 4 2 3 3.
        assert_eq!(
            codewords(&[2, 4, 4, 4, 4, 2, 3, 3]),
            ["00", "0100", "0101", "0110", "0111", "10", "110", "111"]
        );
        // Unused entries (length 0) get no codeword.
        assert_eq!(codewords(&[1, 0, 1]), ["0", "", "1"]);
        assert_eq!(codewords(&[0, 3]), ["", "000"]);
    }

    #[test]
    fn rejects_over_and_underfull_trees() {
        for lengths in [&[1, 1, 1][..], &[2, 1], &[1, 2], &[2, 2, 2]] {
            assert!(build_tree(lengths).is_err(), "{lengths:?}");
        }
        assert!(build_tree(&[32; 2]).is_err());
        assert!(build_tree(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 16]).is_ok());
    }

    fn book_of(lengths: &[u8]) -> Codebook {
        let tree = build_tree(lengths).unwrap();
        Codebook {
            dimensions: 1,
            fast: fast_table(&tree),
            tree,
            lookup: None,
        }
    }

    #[test]
    fn decodes_codewords_msb_first() {
        let book = book_of(&[2, 4, 4, 4, 4, 2, 3, 3]);
        // "110" then "0101" then "10", packed LSB first: 1,1,0, 0,1,0,1, 1,0.
        let mut r = BitReader::new(&[0b1101_0011, 0b0000_0000]);
        assert_eq!(book.decode(&mut r), Some(6));
        assert_eq!(book.decode(&mut r), Some(2));
        assert_eq!(book.decode(&mut r), Some(5));
        // A one-entry book reads its zero codeword; a one there is no code.
        let single = book_of(&[0, 2]);
        let mut r = BitReader::new(&[0b0000_1000]);
        assert_eq!(single.decode(&mut r), Some(1));
        assert_eq!(single.decode(&mut r), None);
        assert_eq!(r.read(1), None, "an invalid codeword ends the packet");
        // "110", "00", "00", then one bit: too few for any codeword.
        let mut r = BitReader::new(&[0b0000_0011]);
        let book = book_of(&[2, 4, 4, 4, 4, 2, 3, 3]);
        assert_eq!(book.decode(&mut r), Some(6));
        assert_eq!(book.decode(&mut r), Some(0));
        assert_eq!(book.decode(&mut r), Some(0));
        assert_eq!(book.decode(&mut r), None);
        assert_eq!(r.remaining(), 0, "running out ends the packet");
        // A codeword longer than the lookup finishes bit by bit.
        let mut lengths: Vec<u8> = (1..=15).collect();
        lengths.push(15);
        let mut r = BitReader::new(&[0xFF, 0x3F]);
        assert_eq!(book_of(&lengths).decode(&mut r), Some(14));
        assert_eq!(r.remaining(), 1);
    }

    #[test]
    fn unpacks_floats_and_lattices() {
        assert_eq!(float32_unpack(768 << 21 | 1 << 20), 1.0);
        assert_eq!(float32_unpack(0x8000_0000 | 768 << 21 | 3 << 18), -0.75);
        assert_eq!(float32_unpack(0), 0.0);
        assert_eq!(lookup1_values(81, 4), 3);
        assert_eq!(lookup1_values(80, 4), 2);
        assert_eq!(lookup1_values(1089, 2), 33);
        assert_eq!(lookup1_values(5, 1), 5);
        assert_eq!(lookup1_values(1, 65535), 1);
        assert_eq!(lookup1_values(1 << 24, 3), 256);
    }

    #[test]
    fn vector_lookups_follow_both_types() {
        let lattice = Codebook {
            dimensions: 2,
            tree: Vec::new(),
            fast: Vec::new(),
            lookup: Some(Lookup {
                minimum: -1.0,
                delta: 0.5,
                sequence: false,
                lattice: Some(3),
                multiplicands: vec![0, 2, 4],
                entries: 9,
                vectors: Vec::new(),
            }),
        };
        let mut got = [0.0; 2];
        // Entry 5 = 2 + 1 * 3: values from multiplicands 2 (index 5 % 3) and
        // 1 (index 5 / 3 % 3).
        lattice.vector(5, &mut got);
        assert_eq!(got, [1.0, 0.0]);
        let listed = Codebook {
            dimensions: 2,
            tree: Vec::new(),
            fast: Vec::new(),
            lookup: Some(Lookup {
                minimum: 0.0,
                delta: 1.0,
                sequence: true,
                lattice: None,
                multiplicands: vec![1, 2, 3, 4],
                entries: 2,
                vectors: Vec::new(),
            }),
        };
        let mut got = [0.0; 2];
        listed.vector(1, &mut got);
        assert_eq!(got, [3.0, 7.0], "sequence_p adds the previous value");

        // Expanded ahead, both give the same vectors; past the budget,
        // nothing is expanded and nothing is spent.
        let mut lattice = lattice;
        let mut floats = 17;
        lattice.expand(&mut floats);
        assert_eq!(floats, 17, "9 entries x 2 do not fit in 17");
        assert!(lattice.lookup.as_ref().unwrap().vectors.is_empty());
        let mut floats = 18;
        lattice.expand(&mut floats);
        assert_eq!(floats, 0);
        lattice.vector(5, &mut got);
        assert_eq!(got, [1.0, 0.0]);
        let mut listed = listed;
        listed.expand(&mut { 4 });
        listed.vector(1, &mut got);
        assert_eq!(got, [3.0, 7.0]);
    }
}
