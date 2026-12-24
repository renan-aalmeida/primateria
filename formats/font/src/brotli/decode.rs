//! The decoder: every feature of RFC 7932.

use primateria_core::{Error, Result};

use super::{context, dictionary, CODE_LENGTHS, COPY, COUNT, FIRST_DISTANCES, INSERT, NEAR};

const CUT: Error = Error::Corrupt("brotli: truncated data");
const BAD_CODE: Error = Error::Corrupt("brotli: bad prefix code");
const BAD_SIZE: Error = Error::Corrupt("brotli: not the size expected");

/// Decompresses a stream that holds exactly `size` bytes. What follows the stream is ignored.
///
/// `size` may come from the file: memory grows with what is decoded, not with it.
pub(crate) fn decompress(input: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut bits = Bits::new(input);
    let window = (1 << window_bits(&mut bits)?) - 16;
    let mut out = Vec::new();
    let mut distances = FIRST_DISTANCES;
    loop {
        let is_last = bits.flag()?;
        if is_last && bits.flag()? {
            break;
        }
        let nibbles = 4 + bits.read(2)?;
        if nibbles == 7 {
            skip_metadata(&mut bits)?;
        } else {
            let len = bits.read(nibbles * 4)?;
            if nibbles > 4 && len >> ((nibbles - 1) * 4) == 0 {
                return Err(Error::Corrupt("brotli: bad length"));
            }
            let end = out.len() + len as usize + 1;
            if end > size {
                return Err(BAD_SIZE);
            }
            if !is_last && bits.flag()? {
                bits.align()?;
                out.extend_from_slice(bits.bytes(end - out.len())?);
            } else {
                MetaBlock::read(&mut bits, window)?.decode(
                    &mut bits,
                    &mut out,
                    end,
                    &mut distances,
                )?;
            }
        }
        if is_last {
            break;
        }
    }
    bits.align()?;
    match out.len() == size {
        true => Ok(out),
        false => Err(BAD_SIZE),
    }
}

fn window_bits(bits: &mut Bits) -> Result<u32> {
    if !bits.flag()? {
        return Ok(16);
    }
    Ok(match bits.read(3)? {
        0 => match bits.read(3)? {
            0 => 17,
            // A window of up to 1 GB, which is not in the RFC.
            1 => return Err(Error::Corrupt("brotli: bad window size")),
            n => 8 + n,
        },
        n => 17 + n,
    })
}

fn skip_metadata(bits: &mut Bits) -> Result<()> {
    const BAD: Error = Error::Corrupt("brotli: bad metadata");
    if bits.flag()? {
        return Err(BAD);
    }
    let bytes = bits.read(2)?;
    let len = match bytes {
        0 => 0,
        _ => bits.read(bytes * 8)? + 1,
    };
    if bytes > 1 && (len - 1) >> ((bytes - 1) * 8) == 0 {
        return Err(BAD);
    }
    bits.align()?;
    bits.bytes(len as usize).map(|_| ())
}

/// The header of a compressed meta-block.
struct MetaBlock {
    window: usize,
    /// Of literals, of insert and copy lengths, and of distances.
    blocks: [Blocks; 3],
    postfix: u32,
    direct: u32,
    modes: Vec<u8>,
    literal_map: Vec<u8>,
    distance_map: Vec<u8>,
    literals: Vec<Code>,
    commands: Vec<Code>,
    distances: Vec<Code>,
}

impl MetaBlock {
    fn read(bits: &mut Bits, window: usize) -> Result<Self> {
        let blocks = [
            Blocks::read(bits)?,
            Blocks::read(bits)?,
            Blocks::read(bits)?,
        ];
        let postfix = bits.read(2)?;
        let direct = bits.read(4)? << postfix;
        let modes = (0..blocks[0].types)
            .map(|_| Ok(bits.read(2)? as u8))
            .collect::<Result<_>>()?;
        let (literal_trees, literal_map) = context_map(bits, 64 * blocks[0].types)?;
        let (distance_trees, distance_map) = context_map(bits, 4 * blocks[2].types)?;
        let mut codes = |count, symbols| {
            (0..count)
                .map(|_| Code::read(bits, symbols))
                .collect::<Result<_>>()
        };
        Ok(MetaBlock {
            window,
            postfix,
            direct,
            modes,
            literal_map,
            distance_map,
            literals: codes(literal_trees, 256)?,
            commands: codes(blocks[1].types, 704)?,
            distances: codes(distance_trees, 16 + direct as usize + (48 << postfix))?,
            blocks,
        })
    }

    /// Decodes until `out` is `end` bytes long.
    fn decode(
        mut self,
        bits: &mut Bits,
        out: &mut Vec<u8>,
        end: usize,
        last: &mut [u32; 4],
    ) -> Result<()> {
        while out.len() < end {
            let kind = self.blocks[1].next(bits)?;
            let command = self.commands[kind].symbol(bits)?;
            // Cells of 64 codes: the ranges of the insert and of the copy length code.
            let (insert, copy) = [
                (0, 0),
                (0, 8),
                (0, 0),
                (0, 8),
                (8, 0),
                (8, 8),
                (0, 16),
                (16, 0),
                (8, 16),
                (16, 8),
                (16, 16),
            ][command >> 6];
            let insert = bits.number(INSERT[insert + (command >> 3 & 7)])? as usize;
            let copy = bits.number(COPY[copy + (command & 7)])? as usize;
            if insert > end - out.len() {
                return Err(BAD_SIZE);
            }
            for _ in 0..insert {
                let kind = self.blocks[0].next(bits)?;
                let (before, last) = match out[..] {
                    [.., before, last] => (before, last),
                    [last] => (0, last),
                    [] => (0, 0),
                };
                let context = context(self.modes[kind], last, before);
                let code = self.literal_map[64 * kind + context];
                out.push(self.literals[usize::from(code)].symbol(bits)? as u8);
            }
            if out.len() == end {
                break;
            }
            let code = match command {
                0..=127 => 0,
                _ => {
                    let kind = self.blocks[2].next(bits)?;
                    let code = self.distance_map[4 * kind + copy.min(5) - 2];
                    self.distances[usize::from(code)].symbol(bits)? as u32
                }
            };
            let distance = self.distance(bits, code, last)?;
            let reach = self.window.min(out.len());
            let start = out.len();
            if distance as usize > reach {
                dictionary::push(out, copy, distance - reach as u32 - 1)
                    .ok_or(Error::Corrupt("brotli: bad distance"))?;
            } else {
                if code != 0 {
                    *last = [distance, last[0], last[1], last[2]];
                }
                if copy > end - start {
                    return Err(BAD_SIZE);
                }
                // The bytes it copies may be some that it writes.
                let from = start - distance as usize;
                while out.len() < start + copy {
                    let to = out.len().min(from + start + copy - out.len());
                    out.extend_from_within(from..to);
                }
            }
            if out.len() > end {
                return Err(BAD_SIZE);
            }
        }
        Ok(())
    }

    fn distance(&self, bits: &mut Bits, code: u32, last: &[u32; 4]) -> Result<u32> {
        let near = |last: u32, change: u32| {
            last.checked_add_signed(NEAR[change as usize])
                .filter(|distance| *distance > 0)
                .ok_or(Error::Corrupt("brotli: bad distance"))
        };
        match code {
            0..=3 => Ok(last[code as usize]),
            4..=9 => near(last[0], code - 4),
            10..=15 => near(last[1], code - 10),
            _ if code - 16 < self.direct => Ok(code - 15),
            _ => {
                let code = code - 16 - self.direct;
                let (high, low) = (code >> self.postfix, code & ((1 << self.postfix) - 1));
                let extra = 1 + (high >> 1);
                let offset = ((2 + (high & 1)) << extra) - 4 + bits.read(extra)?;
                Ok((offset << self.postfix) + low + self.direct + 1)
            }
        }
    }
}

/// The blocks of one category, which switch between `types` ways of coding it.
struct Blocks {
    types: usize,
    codes: Option<(Code, Code)>,
    left: u32,
    current: usize,
    previous: usize,
}

impl Blocks {
    fn read(bits: &mut Bits) -> Result<Self> {
        let types = bits.count()?;
        let mut blocks = Blocks {
            types,
            codes: None,
            left: u32::MAX,
            current: 0,
            previous: 1,
        };
        if types > 1 {
            let codes = (Code::read(bits, types + 2)?, Code::read(bits, 26)?);
            blocks.left = codes.1.count(bits)?;
            blocks.codes = Some(codes);
        }
        Ok(blocks)
    }

    /// The type of the next symbol.
    fn next(&mut self, bits: &mut Bits) -> Result<usize> {
        if self.left == 0 {
            // Without codes there is one block, longer than any meta-block.
            let (types, counts) = self.codes.as_ref().ok_or(BAD_SIZE)?;
            let next = match types.symbol(bits)? {
                0 => self.previous,
                1 => (self.current + 1) % self.types,
                n => n - 2,
            };
            self.previous = std::mem::replace(&mut self.current, next);
            self.left = counts.count(bits)?;
        }
        self.left -= 1;
        Ok(self.current)
    }
}

/// The number of prefix codes, and which of them each context uses.
fn context_map(bits: &mut Bits, len: usize) -> Result<(usize, Vec<u8>)> {
    let trees = bits.count()?;
    if trees == 1 {
        return Ok((1, vec![0; len]));
    }
    let longest = match bits.flag()? {
        true => 1 + bits.read(4)? as usize,
        false => 0,
    };
    let code = Code::read(bits, trees + longest)?;
    let mut map = Vec::with_capacity(len);
    while map.len() < len {
        match code.symbol(bits)? {
            0 => map.push(0),
            n if n > longest => map.push((n - longest) as u8),
            n => {
                let run = (1 << n) + bits.read(n as u32)? as usize;
                if run > len - map.len() {
                    return Err(Error::Corrupt("brotli: bad context map"));
                }
                map.resize(map.len() + run, 0);
            }
        }
    }
    if bits.flag()? {
        // Each value is a place in the list of trees, the last one used first.
        let mut order: Vec<u8> = (0..=255).collect();
        for value in &mut map {
            let place = usize::from(*value);
            *value = order[place];
            order[..=place].rotate_right(1);
        }
    }
    Ok((trees, map))
}

/// A canonical prefix code. `fast` has the symbols by the first bits of their code, as many
/// as `root`, and the length of it; longer ones are found by how many codes each length has.
pub(super) struct Code {
    root: u32,
    fast: Vec<(u16, u8)>,
    counts: [u16; 16],
    symbols: Vec<u16>,
}

/// In `Code::fast`, a code longer than `Code::root`.
const LONG: u8 = 255;

impl Code {
    /// Of an alphabet of `size` symbols.
    pub(super) fn read(bits: &mut Bits, size: usize) -> Result<Self> {
        let mut lengths = [0; 704];
        let lengths = &mut lengths[..size];
        match bits.read(2)? {
            1 => {
                let count = bits.read(2)? as usize + 1;
                let mut symbols = [0; 4];
                for at in 0..count {
                    symbols[at] = bits.read((size - 1).ilog2() + 1)? as usize;
                    if symbols[at] >= size || symbols[..at].contains(&symbols[at]) {
                        return Err(BAD_CODE);
                    }
                }
                let of = match count {
                    1 => return Ok(Self::single(symbols[0])),
                    2 => [1, 1, 0, 0],
                    3 => [1, 2, 2, 0],
                    _ if bits.flag()? => [1, 2, 3, 3],
                    _ => [2; 4],
                };
                for (symbol, len) in symbols.into_iter().zip(of).take(count) {
                    lengths[symbol] = len;
                }
            }
            skip => read_lengths(bits, skip as usize, lengths)?,
        }
        Self::new(lengths, 15)
    }

    fn single(symbol: usize) -> Self {
        Code {
            root: 0,
            fast: vec![(symbol as u16, 0)],
            counts: [0; 16],
            symbols: Vec::new(),
        }
    }

    /// The code of these lengths, `longest` at most, which has to leave no bits unused.
    fn new(lengths: &[u8], longest: usize) -> Result<Self> {
        let mut counts = [0; 16];
        for len in lengths {
            counts[usize::from(*len)] += 1;
        }
        counts[0] = 0;
        let mut starts = [0; 17];
        let mut used = 0;
        for len in 1..=longest {
            starts[len + 1] = starts[len] + usize::from(counts[len]);
            used += usize::from(counts[len]) << (longest - len);
        }
        if used != 1 << longest {
            return Err(BAD_CODE);
        }
        let mut symbols = vec![0; starts[longest + 1]];
        let mut next = starts;
        for (symbol, len) in lengths.iter().enumerate().filter(|(_, len)| **len > 0) {
            symbols[next[usize::from(*len)]] = symbol as u16;
            next[usize::from(*len)] += 1;
        }
        let root = (1..8).find(|len| counts[len + 1..].iter().all(|count| *count == 0));
        let root = root.unwrap_or(8);
        let mut fast = vec![(0, LONG); 1 << root];
        let mut code = 0;
        for len in 1..=root {
            for symbol in &symbols[starts[len]..starts[len + 1]] {
                // The first bit of a code is its highest one.
                let first = (code as u32).reverse_bits() >> (32 - len);
                for entry in fast[first as usize..].iter_mut().step_by(1 << len) {
                    *entry = (*symbol, len as u8);
                }
                code += 1;
            }
            code <<= 1;
        }
        Ok(Code {
            root: root as u32,
            fast,
            counts,
            symbols,
        })
    }

    pub(super) fn symbol(&self, bits: &mut Bits) -> Result<usize> {
        bits.fill();
        let next = bits.held as u32;
        let (symbol, len) = self.fast[(next & ((1 << self.root) - 1)) as usize];
        if len != LONG {
            bits.skip(len.into())?;
            return Ok(symbol.into());
        }
        let (mut code, mut first, mut start) = (0, 0, 0);
        for len in 1..16 {
            code = code << 1 | (next >> (len - 1) & 1) as usize;
            let count = usize::from(self.counts[len]);
            if code < first + count {
                bits.skip(len as u32)?;
                return Ok(self.symbols[start + code - first].into());
            }
            start += count;
            first = (first + count) << 1;
        }
        Err(BAD_CODE)
    }

    /// The length of a block, when this is a code of those.
    fn count(&self, bits: &mut Bits) -> Result<u32> {
        let symbol = self.symbol(bits)?;
        bits.number(COUNT[symbol])
    }
}

/// The code lengths of a complex prefix code, which are compressed with a code of their own.
fn read_lengths(bits: &mut Bits, skip: usize, lengths: &mut [u8]) -> Result<()> {
    let mut own = [0; 18];
    let mut left = 32;
    for at in &CODE_LENGTHS[skip..] {
        // The codes of 0 to 5: 00, 0111, 011, 10, 01 and 1111, the first bit on the right.
        let len = match bits.read(2)? {
            0 => 0,
            1 => 4,
            2 => 3,
            _ if !bits.flag()? => 2,
            _ if !bits.flag()? => 1,
            _ => 5,
        };
        own[*at] = len;
        if len > 0 {
            left -= 32 >> len;
        }
        if left <= 0 {
            break;
        }
    }
    let mut used = (0..18).filter(|len| own[*len] > 0);
    let code = match (used.next(), used.next()) {
        (Some(only), None) => Code::single(only),
        _ => Code::new(&own, 5)?,
    };

    let mut at = 0;
    let mut left = 1 << 15;
    let mut previous = 8;
    let (mut repeated, mut repeat) = (0, 0);
    while at < lengths.len() && left > 0 {
        let symbol = code.symbol(bits)?;
        if symbol < 16 {
            lengths[at] = symbol as u8;
            at += 1;
            repeat = 0;
            if symbol > 0 {
                previous = symbol as u8;
                left -= 1 << 15 >> symbol;
            }
            continue;
        }
        // A repeat right after one of the same kind makes that one longer.
        let extra = symbol as u32 - 14;
        let value = if symbol == 16 { previous } else { 0 };
        if repeat == 0 || repeated != symbol {
            (repeated, repeat) = (symbol, 0);
        }
        let before = repeat;
        if repeat > 0 {
            repeat = (repeat - 2) << extra;
        }
        repeat += bits.read(extra)? as usize + 3;
        let more = repeat - before;
        let run = lengths.get_mut(at..at + more).ok_or(BAD_CODE)?;
        run.fill(value);
        at += more;
        if value > 0 {
            left -= (more as i32) << (15 - value);
        }
    }
    Ok(())
}

/// Reads bits, the lowest of each byte first.
pub(super) struct Bits<'a> {
    input: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub(super) fn new(input: &'a [u8]) -> Self {
        Bits {
            input,
            at: 0,
            held: 0,
            count: 0,
        }
    }

    /// Holds at least 32 bits, unless the input has no more; bits past its end are zeros.
    fn fill(&mut self) {
        if self.count >= 32 {
            return;
        }
        if let Some(next) = self.input[self.at..].first_chunk::<4>() {
            self.held |= u64::from(u32::from_le_bytes(*next)) << self.count;
            self.count += 32;
            self.at += 4;
            return;
        }
        for byte in &self.input[self.at..] {
            self.held |= u64::from(*byte) << self.count;
            self.count += 8;
        }
        self.at = self.input.len();
    }

    fn skip(&mut self, count: u32) -> Result<()> {
        self.count = self.count.checked_sub(count).ok_or(CUT)?;
        self.held >>= count;
        Ok(())
    }

    /// Up to 24 bits.
    fn read(&mut self, count: u32) -> Result<u32> {
        self.fill();
        let value = self.held as u32 & ((1 << count) - 1);
        self.skip(count)?;
        Ok(value)
    }

    fn flag(&mut self) -> Result<bool> {
        Ok(self.read(1)? == 1)
    }

    /// `base` and a number of `extra` bits.
    fn number(&mut self, (base, extra): (u32, u32)) -> Result<u32> {
        Ok(base + self.read(extra)?)
    }

    /// A number of block types or of prefix codes, 1 to 256.
    fn count(&mut self) -> Result<usize> {
        if !self.flag()? {
            return Ok(1);
        }
        let extra = self.read(3)?;
        Ok((1 << extra) + self.read(extra)? as usize + 1)
    }

    /// Goes to the next whole byte. The bits skipped have to be zeros.
    fn align(&mut self) -> Result<()> {
        match self.read(self.count % 8)? {
            0 => Ok(()),
            _ => Err(Error::Corrupt("brotli: bad padding")),
        }
    }

    /// The next `len` bytes, when all before them has been read to a whole byte.
    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let from = self.at - self.count as usize / 8;
        let bytes = self.input[from..].get(..len).ok_or(CUT)?;
        self.at = from + len;
        (self.held, self.count) = (0, 0);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::super::codes;
    use super::*;

    /// By Google's encoder, with words of the static dictionary in many forms.
    const TEXT: &str = "The Department of the Interior, according to INFORMATION from the \
        Government, is not available. However, the university was established during the \
        nineteenth century.";
    const STREAM: [u8; 67] = [
        0x1b, 0xa5, 0x00, 0xe0, 0x1d, 0xa9, 0x9d, 0xfe, 0xb0, 0x5c, 0xd4, 0x54, 0x68, 0x69, 0x6e,
        0xb2, 0xec, 0x6d, 0x2e, 0x41, 0x5c, 0xe8, 0xa0, 0x19, 0x07, 0x6e, 0x75, 0x37, 0x94, 0xe9,
        0xd7, 0x88, 0xe6, 0x36, 0xf6, 0xa6, 0xa8, 0x28, 0x44, 0xab, 0x3e, 0x32, 0x6c, 0xeb, 0x73,
        0xd2, 0x64, 0x11, 0x77, 0x0a, 0x5b, 0x3b, 0x17, 0x40, 0xbb, 0xdd, 0xf0, 0x4a, 0x01, 0x20,
        0xa3, 0x05, 0x91, 0x6e, 0x1e, 0xc4, 0x26,
    ];

    #[test]
    fn a_stream_with_dictionary_words() {
        let text = decompress(&STREAM, TEXT.len()).unwrap();
        assert_eq!(String::from_utf8(text).unwrap(), TEXT);
        // Any other size is an error, and so is a stream without its end.
        assert!(decompress(&STREAM, TEXT.len() - 1).is_err());
        assert!(decompress(&STREAM, TEXT.len() + 1).is_err());
        for len in 0..STREAM.len() {
            assert!(decompress(&STREAM[..len], TEXT.len()).is_err());
        }
    }

    #[test]
    fn metadata_and_plain_bytes() {
        let stream = |padding: u32| {
            let mut bits = codes::Bits::default();
            // A window of 16 bits, and metadata of three bytes.
            for (value, count) in [(0, 1), (0, 1), (3, 2), (0, 1), (1, 2), (2, 8)] {
                bits.write(value, count);
            }
            bits.write(padding, 1);
            bits.align();
            bits.bytes.extend(b"abc");
            // Four bytes as they are, and the end.
            for (value, count) in [(0, 1), (0, 2), (3, 16), (1, 1)] {
                bits.write(value, count);
            }
            bits.align();
            bits.bytes.extend(b"font");
            bits.write(3, 2);
            bits.align();
            bits.bytes
        };
        assert_eq!(decompress(&stream(0), 4).unwrap(), b"font");
        assert!(decompress(&stream(1), 4).is_err());
    }
}
