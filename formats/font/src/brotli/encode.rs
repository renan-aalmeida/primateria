//! The encoder: slow and thorough, as fonts are compressed once and read many times.

use super::codes::{Bits, Code};
use super::cost::{bits, cluster, Histogram};
use super::matches::{Matcher, WINDOW_BITS};
use super::parse::{parse, push, Command, Costs, Distances};
use super::split::{split, Blocks};
use super::{context, COUNT, FIRST_DISTANCES};

/// How many bytes a meta-block holds.
const CHUNK: usize = 1 << 19;
/// The context mode of literals, the signed one. Choosing the best of the four for each block
/// type saves as little.
const MODE: u8 = 3;

/// Compresses `input` to a stream that any decoder reads.
pub(crate) fn compress(input: &[u8]) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.write(1 | (WINDOW_BITS - 17) << 1, 4);
    let mut matcher = Matcher::new(input);
    let mut last = FIRST_DISTANCES;
    for start in (0..input.len()).step_by(CHUNK) {
        let end = input.len().min(start + CHUNK);
        let matches = matcher.find(start, end);
        let block = |costs: &Costs| {
            let commands = parse(input, start, end - start, &matches, costs, last);
            MetaBlock::new(input, start, end, commands)
        };
        // Once to learn what things cost, and once with that. A third time saves about one
        // byte in a thousand.
        let first = block(&first_costs(&input[start..end]));
        let block = block(&first.costs());
        let before = bits.len();
        let raw = 8 * (end - start);
        block.write(&mut bits);
        if bits.len() - before > raw {
            bits.truncate(before);
            write_len(&mut bits, end - start);
            bits.write(1, 1);
            bits.align();
            bits.bytes.extend_from_slice(&input[start..end]);
        } else {
            for command in &block.commands {
                push(&mut last, command.distance);
            }
        }
    }
    bits.write(0b11, 2);
    bits.align();
    bits.bytes
}

/// Costs to start from, when nothing is known but the bytes.
fn first_costs(chunk: &[u8]) -> Costs {
    let uses = Histogram::of(chunk.iter().map(|byte| usize::from(*byte)), 256);
    let of = uses.symbol_costs();
    let coding = Distances::default();
    // Longer and farther copies are rarer.
    let rising = |from: u32, count: usize| -> Vec<u32> {
        let cost = |at| (super::cost::log2(from + at) >> 8) as u32;
        (0..count as u32).map(cost).collect()
    };
    let distances = rising(20, coding.symbols());
    Costs {
        literals: sums(chunk.iter().map(|byte| of[usize::from(*byte)])),
        kinds: vec![(0, 0); chunk.len()],
        commands: vec![rising(11, 704)],
        distances: vec![std::array::from_fn(|_| distances.clone())],
        coding,
    }
}

/// The sum of the values before each place, and that of them all.
fn sums(values: impl Iterator<Item = u32>) -> Vec<u32> {
    let sums = values.scan(0, |sum, value| {
        *sum += value;
        Some(*sum)
    });
    std::iter::once(0).chain(sums).collect()
}

/// The commands of a chunk, and all the codes for them.
struct MetaBlock<'a> {
    data: &'a [u8],
    start: usize,
    end: usize,
    commands: Vec<Command>,
    literal_blocks: Blocks,
    command_blocks: Blocks,
    distance_blocks: Blocks,
    coding: Distances,
    literal_map: Vec<usize>,
    distance_map: Vec<usize>,
    literals: Vec<Histogram>,
    command_codes: Vec<Histogram>,
    distances: Vec<Histogram>,
}

impl<'a> MetaBlock<'a> {
    fn new(data: &'a [u8], start: usize, end: usize, commands: Vec<Command>) -> Self {
        let mut places = Vec::new();
        let mut at = start;
        for command in &commands {
            places.extend(at..at + command.insert as usize);
            at += (command.insert + command.copy) as usize;
        }
        let literals: Vec<u16> = places.iter().map(|at| data[*at].into()).collect();
        let literal_blocks = split(&literals, 256, 28);
        let symbols: Vec<u16> = commands
            .iter()
            .map(|command| command.symbol().0 as u16)
            .collect();
        let command_blocks = split(&symbols, 704, 13);
        let command_codes = histograms(
            command_blocks.types,
            704,
            command_blocks
                .each()
                .map(usize::from)
                .zip(symbols.iter().map(|symbol| usize::from(*symbol))),
        );

        let explicit: Vec<&Command> = commands
            .iter()
            .filter(|command| command.has_distance())
            .collect();
        let coding = best_coding(&explicit);
        let symbols: Vec<u16> = explicit
            .iter()
            .map(|command| coding.symbol(command.distance).0 as u16)
            .collect();
        let distance_blocks = split(&symbols, coding.symbols(), 14);
        let contexts = distance_blocks
            .each()
            .zip(&explicit)
            .map(|(kind, command)| 4 * usize::from(kind) + command.distance_context());
        let distances = histograms(
            4 * distance_blocks.types,
            coding.symbols(),
            contexts.zip(symbols.iter().map(|symbol| usize::from(*symbol))),
        );
        let (distances, distance_map) = cluster(distances);

        let symbols = literal_blocks.each().zip(&places).map(|(kind, at)| {
            let context = 64 * usize::from(kind) + literal_context(data, *at);
            (context, usize::from(data[*at]))
        });
        let (literals, literal_map) = cluster(histograms(64 * literal_blocks.types, 256, symbols));

        MetaBlock {
            data,
            start,
            end,
            commands,
            literal_blocks,
            command_blocks,
            distance_blocks,
            coding,
            literal_map,
            distance_map,
            literals,
            command_codes,
            distances,
        }
    }

    /// What this makes things cost, for another parse of the same chunk.
    fn costs(&self) -> Costs {
        let of = |histograms: &[Histogram]| -> Vec<Vec<u32>> {
            histograms.iter().map(Histogram::symbol_costs).collect()
        };
        let literals = of(&self.literals);
        let distances = of(&self.distances);
        let mut literal_kinds = self.literal_blocks.each().peekable();
        let mut command_kinds = self.command_blocks.each();
        let mut distance_kinds = self.distance_blocks.each().peekable();
        let mut kinds = Vec::with_capacity(self.end - self.start);
        let mut literal_costs = Vec::with_capacity(self.end - self.start);
        let mut literal = 0;
        let mut distance = 0;
        for command in &self.commands {
            let kind = command_kinds.next().unwrap_or(0);
            distance = distance_kinds.peek().copied().unwrap_or(distance);
            if command.has_distance() {
                distance_kinds.next();
            }
            for turn in 0..command.insert + command.copy {
                literal = literal_kinds.peek().copied().unwrap_or(literal);
                if turn < command.insert {
                    literal_kinds.next();
                }
                let at = self.start + kinds.len();
                let context = literal_context(self.data, at);
                let code = self.literal_map[64 * usize::from(literal) + context];
                literal_costs.push(literals[code][usize::from(self.data[at])]);
                kinds.push((kind, distance));
            }
        }
        Costs {
            literals: sums(literal_costs.into_iter()),
            kinds,
            commands: of(&self.command_codes),
            distances: self
                .distance_map
                .chunks_exact(4)
                .map(|map| std::array::from_fn(|at| distances[map[at]].clone()))
                .collect(),
            coding: self.coding,
        }
    }

    fn write(&self, bits: &mut Bits) {
        write_len(bits, self.end - self.start);
        bits.write(0, 1);
        let mut literal_blocks = Switch::write(bits, &self.literal_blocks);
        let mut command_blocks = Switch::write(bits, &self.command_blocks);
        let mut distance_blocks = Switch::write(bits, &self.distance_blocks);
        bits.write(self.coding.postfix, 2);
        bits.write(self.coding.direct >> self.coding.postfix, 4);
        for _ in 0..self.literal_blocks.types {
            bits.write(MODE.into(), 2);
        }
        write_map(bits, &self.literal_map, self.literals.len());
        write_map(bits, &self.distance_map, self.distances.len());
        let mut codes = |histograms: &[Histogram]| -> Vec<Code> {
            histograms
                .iter()
                .map(|histogram| Code::write(bits, &histogram.uses))
                .collect()
        };
        let literals = codes(&self.literals);
        let commands = codes(&self.command_codes);
        let distances = codes(&self.distances);

        let mut at = self.start;
        for command in &self.commands {
            let kind = command_blocks.next(bits);
            let (symbol, extra) = command.symbol();
            commands[kind].put(bits, symbol);
            for (value, count) in extra {
                bits.write(value, count);
            }
            for _ in 0..command.insert {
                let kind = literal_blocks.next(bits);
                let context = literal_context(self.data, at);
                literals[self.literal_map[64 * kind + context]].put(bits, self.data[at].into());
                at += 1;
            }
            at += command.copy as usize;
            if command.has_distance() {
                let kind = distance_blocks.next(bits);
                let (symbol, value, count) = self.coding.symbol(command.distance);
                let code = self.distance_map[4 * kind + command.distance_context()];
                distances[code].put(bits, symbol);
                bits.write(value, count);
            }
        }
    }
}

/// The histogram of each kind, from the kinds and the symbols.
fn histograms(
    kinds: usize,
    size: usize,
    symbols: impl Iterator<Item = (usize, usize)>,
) -> Vec<Histogram> {
    let mut uses = vec![vec![0; size]; kinds];
    for (kind, symbol) in symbols {
        uses[kind][symbol] += 1;
    }
    uses.into_iter().map(Histogram::new).collect()
}

fn literal_context(data: &[u8], at: usize) -> usize {
    let before = |count: usize| at.checked_sub(count).map_or(0, |at| data[at]);
    context(MODE, before(1), before(2))
}

/// The way to write the distances in which they take the least.
fn best_coding(commands: &[&Command]) -> Distances {
    let cost = |coding: &Distances| {
        let mut uses = vec![0; coding.symbols()];
        let mut extra = 0;
        for command in commands {
            let (symbol, _, count) = coding.symbol(command.distance);
            uses[symbol] += 1;
            extra += u64::from(count);
        }
        Histogram::new(uses).cost + bits(extra)
    };
    (0..4)
        .flat_map(|postfix| {
            (0..16).map(move |direct| Distances {
                postfix,
                direct: direct << postfix,
            })
        })
        .min_by_key(cost)
        .unwrap_or_default()
}

/// The start of a meta-block that is not the last.
fn write_len(bits: &mut Bits, len: usize) {
    let len = len as u32 - 1;
    let nibbles = (len.checked_ilog2().unwrap_or(0) / 4 + 1).max(4);
    bits.write(0, 1);
    bits.write(nibbles - 4, 2);
    bits.write(len, nibbles * 4);
}

/// A number of block types or of prefix codes, 1 to 256.
fn write_count(bits: &mut Bits, count: usize) {
    if count == 1 {
        return bits.write(0, 1);
    }
    let past = count as u32 - 1;
    let extra = past.ilog2();
    bits.write(1 | extra << 1, 4);
    bits.write(past - (1 << extra), extra);
}

/// Writes the switches between blocks as their symbols go by.
struct Switch {
    codes: Option<(Code, Code)>,
    /// The type of each block, its symbol and the length; the next one is last.
    blocks: Vec<(usize, usize, u32)>,
    current: usize,
    left: u32,
}

impl Switch {
    fn write(bits: &mut Bits, blocks: &Blocks) -> Self {
        write_count(bits, blocks.types);
        let (mut previous, mut current) = (1, 0);
        let mut switches: Vec<_> = blocks
            .blocks
            .iter()
            .enumerate()
            .map(|(at, (kind, len))| {
                let kind = usize::from(*kind);
                let symbol = match kind {
                    _ if at == 0 => 0,
                    _ if kind == (current + 1) % blocks.types => 1,
                    _ if kind == previous => 0,
                    _ => kind + 2,
                };
                if at > 0 {
                    previous = std::mem::replace(&mut current, kind);
                }
                (kind, symbol, *len)
            })
            .collect();
        switches.reverse();
        let mut switch = Switch {
            codes: None,
            blocks: switches,
            current: 0,
            left: u32::MAX,
        };
        if blocks.types > 1 {
            let types = switch
                .blocks
                .iter()
                .rev()
                .skip(1)
                .map(|(_, symbol, _)| *symbol);
            let types = Histogram::of(types, blocks.types + 2);
            let counts = switch.blocks.iter().map(|(.., len)| count_code(*len));
            let counts = Histogram::of(counts, 26);
            let types = Code::write(bits, &types.uses);
            let counts = Code::write(bits, &counts.uses);
            if let Some((.., len)) = switch.blocks.pop() {
                write_block_len(bits, &counts, len);
                switch.left = len;
            }
            switch.codes = Some((types, counts));
        }
        switch
    }

    /// The type of the next symbol.
    fn next(&mut self, bits: &mut Bits) -> usize {
        if self.left == 0 {
            if let (Some((types, counts)), Some((kind, symbol, len))) =
                (&self.codes, self.blocks.pop())
            {
                types.put(bits, symbol);
                write_block_len(bits, counts, len);
                (self.current, self.left) = (kind, len);
            }
        }
        self.left -= 1;
        self.current
    }
}

fn count_code(len: u32) -> usize {
    COUNT.partition_point(|(base, _)| *base <= len) - 1
}

fn write_block_len(bits: &mut Bits, code: &Code, len: u32) {
    let symbol = count_code(len);
    code.put(bits, symbol);
    bits.write(len - COUNT[symbol].0, COUNT[symbol].1);
}

/// Writes which of `codes` each context uses.
fn write_map(bits: &mut Bits, map: &[usize], codes: usize) {
    write_count(bits, codes);
    if codes == 1 {
        return;
    }
    // Each value as its place in the list of codes, the last one used first.
    let mut order: Vec<usize> = (0..codes).collect();
    let places: Vec<usize> = map
        .iter()
        .map(|code| {
            let place = order.iter().position(|other| other == code).unwrap_or(0);
            order[..=place].rotate_right(1);
            place
        })
        .collect();
    let (_, longest, symbols, uses) = (0..=16)
        .map(|longest| {
            let symbols = with_runs(&places, longest);
            let extra: u32 = symbols.iter().map(|(.., count)| count).sum();
            let symbol = |(symbol, ..): &(usize, u32, u32)| *symbol;
            let uses = Histogram::of(symbols.iter().map(symbol), codes + longest as usize);
            (
                uses.cost + super::cost::bits(extra.into()),
                longest,
                symbols,
                uses,
            )
        })
        .min_by_key(|(cost, ..)| *cost)
        .unwrap_or_else(|| unreachable!("there are 17 of them"));
    match longest {
        0 => bits.write(0, 1),
        _ => bits.write(1 | (longest - 1) << 1, 5),
    }
    let code = Code::write(bits, &uses.uses);
    for (symbol, value, count) in symbols {
        code.put(bits, symbol);
        bits.write(value, count);
    }
    bits.write(1, 1);
}

/// The values, with runs of zeros of up to twice `1 << longest` as one symbol, and the value
/// and the number of the bits after each.
fn with_runs(values: &[usize], longest: u32) -> Vec<(usize, u32, u32)> {
    let mut symbols = Vec::new();
    for run in values.chunk_by(|a, b| a == b) {
        if run[0] > 0 {
            symbols.resize(symbols.len() + run.len(), (run[0] + longest as usize, 0, 0));
            continue;
        }
        let mut left = run.len() as u32;
        while left > 0 {
            let code = left.ilog2().min(longest);
            let len = left.min((2 << code) - 1);
            symbols.push((code as usize, len - (1 << code), code));
            left -= len;
        }
    }
    symbols
}

#[cfg(test)]
mod tests {
    use super::super::decompress;
    use super::*;

    #[test]
    fn streams_are_read_back() {
        let mut random = 1u32;
        let mut noise = |count: usize, below: u32| -> Vec<u8> {
            let next = |_| {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                ((random >> 16) % below) as u8
            };
            (0..count).map(next).collect()
        };
        let words: Vec<u8> = (0..1000u32)
            .flat_map(|n| format!("{} and {}, ", n * n % 97, n % 13).into_bytes())
            .collect();
        // Parts that have nothing in common, for blocks of many types.
        let mixed = [
            noise(2000, 7),
            words.clone(),
            noise(2000, 200),
            noise(2000, 3),
        ]
        .concat();
        for (input, most) in [
            (Vec::new(), 1),
            (b"a".to_vec(), 5),
            (b"abcabcabcabcabcabcabcabc".to_vec(), 20),
            // More than a meta-block.
            (vec![0; CHUNK + 100_000], 60),
            // Not worth compressing.
            (noise(3000, 256), 3010),
            (words, 2500),
            (mixed, 6500),
        ] {
            let stream = compress(&input);
            assert!(stream.len() <= most, "{} bytes, not {most}", stream.len());
            assert!(decompress(&stream, input.len()).unwrap() == input);
        }
    }
}
