//! Divides symbols into blocks that each have a code of their own.

use super::cost::{cluster, Histogram};

/// The type and the length of each block. The types are numbered as they appear.
pub(super) struct Blocks {
    pub(super) blocks: Vec<(u8, u32)>,
    pub(super) types: usize,
}

impl Blocks {
    /// The type of each symbol.
    pub(super) fn each(&self) -> impl Iterator<Item = u8> + '_ {
        self.blocks
            .iter()
            .flat_map(|(kind, len)| std::iter::repeat_n(*kind, *len as usize))
    }
}

/// Divides symbols of an alphabet of `size`. A new block costs about `switch` bits.
pub(super) fn split(symbols: &[u16], size: usize, switch: u32) -> Blocks {
    // How many types there are at first, and how many stretches of how many symbols, far from
    // each other, each of them is made of.
    const TYPES: usize = 32;
    const STRETCHES: usize = 16;
    const SAMPLE: usize = 70;
    let types = (symbols.len() / 540 + 1).min(TYPES);
    let histogram = |symbols: &mut dyn Iterator<Item = &u16>| {
        Histogram::of(symbols.map(|symbol| usize::from(*symbol)), size)
    };
    let mut kinds = vec![0u8; symbols.len()];
    if types > 1 {
        let step = (symbols.len() - SAMPLE) / (STRETCHES * types);
        let mut histograms: Vec<Histogram> = (0..types)
            .map(|kind| {
                let starts = (kind..STRETCHES * types).step_by(types);
                histogram(&mut starts.flat_map(|at| &symbols[at * step..][..SAMPLE]))
            })
            .collect();
        for _ in 0..4 {
            assign(symbols, &histograms, size, switch << 8, &mut kinds);
            let mut uses = vec![vec![0; size]; histograms.len()];
            for (symbol, kind) in symbols.iter().zip(&kinds) {
                uses[usize::from(*kind)][usize::from(*symbol)] += 1;
            }
            uses.retain(|uses| uses.iter().any(|uses| *uses > 0));
            histograms = uses.into_iter().map(Histogram::new).collect();
        }
        assign(symbols, &histograms, size, switch << 8, &mut kinds);
        // Blocks far from each other that began as one type may be better as two.
        let mut at = 0;
        let blocks = kinds.chunk_by(|a, b| a == b).map(|block| {
            at += block.len();
            histogram(&mut symbols[at - block.len()..at].iter())
        });
        let (_, map) = cluster(blocks.collect());
        for (block, kind) in kinds.chunk_by_mut(|a, b| a == b).zip(map) {
            block.fill(kind as u8);
        }
    }
    let mut order = Vec::new();
    let mut blocks = Vec::new();
    for block in kinds.chunk_by(|a, b| a == b) {
        let kind = order.iter().position(|kind| *kind == block[0]);
        let kind = kind.unwrap_or_else(|| {
            order.push(block[0]);
            order.len() - 1
        });
        blocks.push((kind as u8, block.len() as u32));
    }
    Blocks {
        blocks,
        types: order.len().max(1),
    }
}

/// Gives each symbol the type that makes the whole cheapest, `switch` being what it costs to
/// go from one to another.
fn assign(symbols: &[u16], histograms: &[Histogram], size: usize, switch: u32, kinds: &mut [u8]) {
    let types = histograms.len();
    let mut costs = vec![0; size * types];
    for (kind, histogram) in histograms.iter().enumerate() {
        for (symbol, cost) in histogram.symbol_costs().into_iter().enumerate() {
            costs[symbol * types + kind] = cost;
        }
    }
    let mut totals = vec![0u32; types];
    // At each symbol, the types that are best come to from another one.
    let mut entered = vec![0u32; symbols.len()];
    for ((symbol, kind), entered) in symbols.iter().zip(&mut *kinds).zip(&mut entered) {
        let mut least = u32::MAX;
        for (total, cost) in totals
            .iter_mut()
            .zip(&costs[usize::from(*symbol) * types..])
        {
            *total += cost;
            least = least.min(*total);
        }
        *kind = totals.iter().position(|total| *total == least).unwrap_or(0) as u8;
        for (at, total) in totals.iter_mut().enumerate() {
            *total -= least;
            if *total >= switch {
                *total = switch;
                *entered |= 1 << at;
            }
        }
    }
    let mut current = kinds.last().copied().unwrap_or(0);
    for (kind, entered) in kinds.iter_mut().zip(entered).rev() {
        if entered >> current & 1 == 1 {
            current = *kind;
        }
        *kind = current;
    }
}
