//! Prefix codes, made and written.

use super::CODE_LENGTHS;

/// Writes bits, the lowest of each byte first.
#[derive(Default)]
pub(super) struct Bits {
    pub(super) bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    /// Up to 32 bits.
    pub(super) fn write(&mut self, value: u32, count: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.bytes.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// Fills the last byte with zeros.
    pub(super) fn align(&mut self) {
        self.write(0, (8 - self.count) % 8);
    }

    /// How many bits have been written.
    pub(super) fn len(&self) -> usize {
        self.bytes.len() * 8 + self.count as usize
    }

    /// Goes back to when there were `len` bits.
    pub(super) fn truncate(&mut self, len: usize) {
        if len / 8 < self.bytes.len() {
            self.held = u64::from(self.bytes[len / 8]);
            self.bytes.truncate(len / 8);
        }
        self.count = len as u32 % 8;
        self.held &= (1 << self.count) - 1;
    }
}

/// A canonical prefix code: of each symbol, the bits, the first one lowest, and their number.
pub(super) struct Code(Vec<(u16, u8)>);

impl Code {
    /// The best code for symbols that are used this often, written to `bits`.
    pub(super) fn write(bits: &mut Bits, uses: &[u32]) -> Self {
        let mut lengths = lengths(uses, 15);
        let mut used: Vec<usize> = (0..uses.len()).filter(|at| lengths[*at] > 0).collect();
        if used.len() > 4 {
            write_lengths(bits, &lengths);
            return Self::new(&lengths);
        }
        if used.is_empty() {
            used.push(0);
        }
        bits.write(1, 2);
        bits.write(used.len() as u32 - 1, 2);
        used.sort_by_key(|at| lengths[*at]);
        for symbol in &used {
            bits.write(*symbol as u32, (uses.len() - 1).ilog2() + 1);
        }
        match used[..] {
            [only] => lengths[only] = 0,
            [.., last] if used.len() == 4 => bits.write(u32::from(lengths[last] == 3), 1),
            _ => {}
        }
        Self::new(&lengths)
    }

    fn new(lengths: &[u8]) -> Self {
        let mut next = [0u32; 17];
        for len in lengths.iter().filter(|len| **len > 0) {
            next[usize::from(*len) + 1] += 1;
        }
        for len in 1..17 {
            next[len] = (next[len] + next[len - 1]) << 1;
        }
        let code = |len: &u8| {
            if *len == 0 {
                return (0, 0);
            }
            let code = next[usize::from(*len)];
            next[usize::from(*len)] += 1;
            ((code.reverse_bits() >> (32 - len)) as u16, *len)
        };
        Code(lengths.iter().map(code).collect())
    }

    pub(super) fn put(&self, bits: &mut Bits, symbol: usize) {
        let (code, len) = self.0[symbol];
        bits.write(code.into(), len.into());
    }
}

/// The lengths of the best code of at most `longest` bits. A symbol alone gets 1.
fn lengths(uses: &[u32], longest: u8) -> Vec<u8> {
    let mut lengths = vec![0; uses.len()];
    let mut least = 1;
    loop {
        // Each node is its weight and its parent; the leaves come first, by weight.
        let mut nodes: Vec<(u64, usize)> = Vec::with_capacity(2 * uses.len());
        let mut symbols: Vec<usize> = (0..uses.len()).filter(|at| uses[*at] > 0).collect();
        symbols.sort_by_key(|at| uses[*at].max(least));
        nodes.extend(symbols.iter().map(|at| (uses[*at].max(least).into(), 0)));
        let leaves = nodes.len();
        if leaves < 2 {
            symbols.iter().for_each(|at| lengths[*at] = 1);
            return lengths;
        }
        let (mut leaf, mut inner) = (0, leaves);
        while nodes.len() < 2 * leaves - 1 {
            let parent = nodes.len();
            let mut weight = 0;
            for _ in 0..2 {
                let takes_leaf =
                    leaf < leaves && (inner == parent || nodes[leaf].0 <= nodes[inner].0);
                let lightest = if takes_leaf { &mut leaf } else { &mut inner };
                weight += nodes[*lightest].0;
                nodes[*lightest].1 = parent;
                *lightest += 1;
            }
            nodes.push((weight, 0));
        }
        let mut depths = vec![0u8; nodes.len()];
        for at in (0..nodes.len() - 1).rev() {
            depths[at] = depths[nodes[at].1].saturating_add(1);
        }
        if depths[..leaves].iter().all(|depth| *depth <= longest) {
            for (at, depth) in symbols.iter().zip(depths) {
                lengths[*at] = depth;
            }
            return lengths;
        }
        // Rare symbols counted as less rare make a shallower tree.
        least *= 2;
    }
}

/// Writes the lengths of a complex prefix code, five or more of them not 0.
fn write_lengths(bits: &mut Bits, lengths: &[u8]) {
    let end = lengths.iter().rposition(|len| *len > 0).unwrap_or(0);
    let lengths = &lengths[..=end];
    // Repeats save bits only if there are enough of them to pay for their own codes.
    let (_, own, symbols) = [(true, true), (true, false), (false, false)]
        .map(|(zeros, others)| {
            let symbols = with_repeats(lengths, zeros, others);
            let mut uses = [0; 18];
            symbols.iter().for_each(|(symbol, ..)| uses[*symbol] += 1);
            let own = self::lengths(&uses, 5);
            let cost = |(symbol, _, extra): &Length| u32::from(own[*symbol]) + extra;
            (symbols.iter().map(cost).sum::<u32>(), own, symbols)
        })
        .into_iter()
        .min_by_key(|(cost, ..)| *cost)
        .unwrap_or_default();

    let is_single = own.iter().filter(|len| **len > 0).count() == 1;
    let skip = match CODE_LENGTHS.map(|at| own[at]) {
        [0, 0, 0, ..] => 3,
        [0, 0, ..] => 2,
        _ => 0,
    };
    bits.write(skip as u32, 2);
    let end = match is_single {
        true => 17,
        false => CODE_LENGTHS
            .iter()
            .rposition(|at| own[*at] > 0)
            .unwrap_or(17),
    };
    for at in &CODE_LENGTHS[skip..=end] {
        let (code, len) = [(0, 2), (7, 4), (3, 3), (2, 2), (1, 2), (15, 4)][usize::from(own[*at])];
        bits.write(code, len);
    }
    let code = Code::new(&own);
    for (symbol, value, extra) in symbols {
        if !is_single {
            code.put(bits, symbol);
        }
        bits.write(value, extra);
    }
}

/// A symbol of the code length code, and the value and the number of the bits after it.
type Length = (usize, u32, u32);

/// The lengths with runs of `zeros`, of `others` or of both as repeats: 16 of the last length
/// that is not 0, with 2 more bits, and 17 of 0, with 3.
fn with_repeats(lengths: &[u8], zeros: bool, others: bool) -> Vec<Length> {
    let mut symbols = Vec::new();
    let mut previous = 8;
    for run in lengths.chunk_by(|a, b| a == b) {
        let (len, mut count) = (run[0], run.len());
        if len > 0 && len != previous {
            symbols.push((len.into(), 0, 0));
            previous = len;
            count -= 1;
        }
        if count < 3 || !(if len == 0 { zeros } else { others }) {
            symbols.resize(symbols.len() + count, (len.into(), 0, 0));
            continue;
        }
        // The digits of the count, each repeat having taken three away.
        let (code, extra) = if len == 0 { (17, 3) } else { (16, 2) };
        let first = symbols.len();
        count -= 3;
        loop {
            symbols.push((code, count as u32 & ((1 << extra) - 1), extra));
            count >>= extra;
            if count == 0 {
                break;
            }
            count -= 1;
        }
        symbols[first..].reverse();
    }
    symbols
}

#[cfg(test)]
mod tests {
    use super::super::decode;
    use super::*;

    #[test]
    fn codes_and_their_symbols_are_read_back() {
        let mut random = 1u32;
        let mut next = |below: u32| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (random >> 16) % below
        };
        for size in [26, 256, 300, 704] {
            for _ in 0..100 {
                let (many, high) = (next(4) + 1, 1 << next(12));
                let uses: Vec<u32> = (0..size)
                    .map(|_| u32::from(next(5) < many) * next(high))
                    .collect();
                let used: Vec<usize> = (0..size).filter(|at| uses[*at] > 0).collect();
                let mut bits = Bits::default();
                let code = Code::write(&mut bits, &uses);
                used.iter().for_each(|symbol| code.put(&mut bits, *symbol));
                bits.align();
                let mut bits = decode::Bits::new(&bits.bytes);
                let code = decode::Code::read(&mut bits, size).unwrap();
                for symbol in used {
                    assert_eq!(code.symbol(&mut bits).unwrap(), symbol);
                }
            }
        }
    }
}
