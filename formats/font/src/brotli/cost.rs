//! What symbols cost, in 65536ths of a bit. Whole numbers only: every platform has to write
//! the same bytes.

/// The base 2 logarithms of 0 to 4096, that of 0 as 0.
static LOG: [u32; 4097] = logs();

const fn logs() -> [u32; 4097] {
    let mut logs = [0; 4097];
    let mut at = 1;
    while at < logs.len() as u32 {
        let whole = at.ilog2();
        let mut rest = (at as u64) << (31 - whole);
        let mut log = whole;
        let mut bits = 0;
        while bits < 16 {
            // Squaring a number doubles its logarithm.
            rest = (rest * rest) >> 31;
            let bit = rest >> 32;
            rest >>= bit;
            log = log << 1 | bit as u32;
            bits += 1;
        }
        logs[at as usize] = log;
        at += 1;
    }
    logs
}

pub(super) fn log2(number: u32) -> u64 {
    let shift = number.max(1).ilog2().saturating_sub(11);
    let at = (number >> shift) as usize;
    let low = u64::from(LOG[at]);
    if shift == 0 {
        return low;
    }
    let past = u64::from(number & ((1 << shift) - 1));
    let step = u64::from(LOG[at + 1]) - low;
    (u64::from(shift) << 16) + low + ((step * past) >> shift)
}

pub(super) const fn bits(count: u64) -> u64 {
    count << 16
}

/// How often each symbol of an alphabet is used, and what they and their code take.
#[derive(Clone)]
pub(super) struct Histogram {
    pub(super) uses: Vec<u32>,
    pub(super) cost: u64,
}

impl Histogram {
    pub(super) fn new(uses: Vec<u32>) -> Self {
        let cost = total_cost(uses.iter().copied());
        Histogram { uses, cost }
    }

    pub(super) fn of(symbols: impl Iterator<Item = usize>, size: usize) -> Self {
        let mut uses = vec![0; size];
        symbols.for_each(|symbol| uses[symbol] += 1);
        Self::new(uses)
    }

    pub(super) fn cost_with(&self, other: &Self) -> u64 {
        total_cost(self.uses.iter().zip(&other.uses).map(|(a, b)| a + b))
    }

    pub(super) fn add(&mut self, other: &Self) {
        for (a, b) in self.uses.iter_mut().zip(&other.uses) {
            *a += b;
        }
        self.cost = total_cost(self.uses.iter().copied());
    }

    /// The cost of each symbol, in 256ths of a bit. One not used here costs more than any.
    pub(super) fn symbol_costs(&self) -> Vec<u32> {
        let total: u32 = self.uses.iter().sum();
        let whole = log2(total);
        let missing = whole + bits(2);
        let cost = |uses: &u32| {
            let cost = match uses {
                0 => missing,
                uses => (whole - log2(*uses)).max(bits(1) / 2),
            };
            (cost.min(bits(15)) >> 8) as u32
        };
        self.uses.iter().map(cost).collect()
    }
}

/// What symbols used this often take: their bits, and an estimate of those of their code.
fn total_cost(uses: impl Iterator<Item = u32> + Clone) -> u64 {
    let mut total = 0;
    let mut most = 0;
    let mut used = 0;
    for uses in uses.clone().filter(|uses| *uses > 0) {
        total += uses;
        most = most.max(uses);
        used += 1;
    }
    let all = u64::from(total);
    match used {
        0 | 1 => return bits(12),
        2 => return bits(20 + all),
        3 => return bits(28 + 2 * all - u64::from(most)),
        _ => {}
    }
    let whole = log2(total);
    let mut cost = 0;
    let mut lengths = [0u32; 18];
    let mut zeros = 0u32;
    let mut longest = 1;
    for uses in uses {
        if uses == 0 {
            zeros += 1;
            continue;
        }
        if zeros < 3 {
            lengths[0] += zeros;
        } else {
            let mut left = zeros - 2;
            while left > 0 {
                lengths[17] += 1;
                cost += bits(3);
                left >>= 3;
            }
        }
        zeros = 0;
        let own = whole - log2(uses);
        cost += u64::from(uses) * own;
        let len = ((own + bits(1) / 2) >> 16).clamp(1, 15) as usize;
        lengths[len] += 1;
        longest = longest.max(len);
    }
    let codes = log2(lengths.iter().sum());
    for uses in lengths.into_iter().filter(|uses| *uses > 0) {
        cost += u64::from(uses) * (codes - log2(uses));
    }
    cost + bits(18 + 2 * longest as u64)
}

/// How many histograms are compared with each other at first: the work grows with the square
/// of their number.
const BATCH: usize = 64;
/// The most codes, or types of blocks, that there may be.
const MOST: usize = 256;

/// Joins histograms while that saves bits, and until there are 256 at most. Gives what is
/// left, and which of them each one is in.
pub(super) fn cluster(all: Vec<Histogram>) -> (Vec<Histogram>, Vec<usize>) {
    let mut map: Vec<usize> = (0..all.len()).collect();
    let mut left = all;
    let mut most = BATCH;
    while left.len() > BATCH {
        let mut joined = Vec::new();
        let mut places = Vec::with_capacity(left.len());
        for batch in left.chunks(BATCH) {
            let (batch, own) = join(batch, most);
            places.extend(own.into_iter().map(|at| at + joined.len()));
            joined.extend(batch);
        }
        left = joined;
        map.iter_mut().for_each(|at| *at = places[*at]);
        if left.len() <= MOST {
            break;
        }
        most = BATCH / 2;
    }
    let (left, places) = join(&left, MOST);
    map.iter_mut().for_each(|at| *at = places[*at]);
    (left, map)
}

/// As `cluster`, but all at once, and until there are `most`.
fn join(all: &[Histogram], most: usize) -> (Vec<Histogram>, Vec<usize>) {
    let mut left: Vec<Option<Histogram>> = all.iter().cloned().map(Some).collect();
    let mut sizes = vec![1; all.len()];
    let mut map: Vec<usize> = (0..all.len()).collect();
    let gain = |left: &[Option<Histogram>], sizes: &[u32], a: usize, b: usize| {
        let (one, other) = (left[a].as_ref()?, left[b].as_ref()?);
        // The entries of the context map cost less too.
        let entries = |size: u32| u64::from(size) * log2(size);
        let map = entries(sizes[a] + sizes[b]) - entries(sizes[a]) - entries(sizes[b]);
        let saved = one.cost + other.cost + map / 2;
        Some((saved as i64 - one.cost_with(other) as i64, a, b))
    };
    let mut pairs: Vec<(i64, usize, usize)> = (0..all.len())
        .flat_map(|b| (0..b).map(move |a| (a, b)))
        .filter_map(|(a, b)| gain(&left, &sizes, a, b))
        .collect();
    let mut count = all.len();
    while let Some((saved, a, b)) = pairs.iter().copied().max_by_key(|(saved, ..)| *saved) {
        if saved <= 0 && count <= most {
            break;
        }
        if let (Some(other), Some(one)) = (left[b].take(), left[a].as_mut()) {
            one.add(&other);
        }
        sizes[a] += sizes[b];
        count -= 1;
        map.iter_mut().filter(|at| **at == b).for_each(|at| *at = a);
        pairs.retain(|(_, c, d)| ![*c, *d].iter().any(|at| *at == a || *at == b));
        pairs.extend(
            (0..all.len())
                .filter(|c| *c != a)
                .filter_map(|c| gain(&left, &sizes, a.min(c), a.max(c))),
        );
    }
    let mut places = vec![0; all.len()];
    let mut kept = Vec::with_capacity(count);
    for (place, histogram) in places.iter_mut().zip(left) {
        *place = kept.len();
        kept.extend(histogram);
    }
    (kept, map.into_iter().map(|at| places[at]).collect())
}
