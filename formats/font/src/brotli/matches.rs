//! Finds what earlier bytes the next ones repeat.

/// The window is this many bytes, less 16.
pub(super) const WINDOW_BITS: u32 = 22;
/// A longer copy is taken whole, and no copy is looked for inside it.
pub(super) const LONG: usize = 325;

const HASH_BITS: u32 = 17;
const NONE: u32 = u32::MAX;
/// How much of a string the trees put in order.
const COMPARED: usize = 128;
/// How many strings a search looks at.
const DEPTH: usize = 64;
/// How far back it looks for copies of two and three bytes.
const NEAR: usize = 64;

/// The positions of the window in binary trees, one for each hash of four bytes: the newest
/// at the root, and at each node the smaller strings on one side and the greater on the other.
pub(super) struct Matcher<'a> {
    data: &'a [u8],
    roots: Vec<u32>,
    sides: Vec<[u32; 2]>,
}

/// The copies that may start at each position of a chunk, in one list.
pub(super) struct Matches {
    ends: Vec<u32>,
    /// The length above the distance.
    packed: Vec<u32>,
}

impl Matches {
    /// The distance and the length of each copy, both of them growing. A length may be cut
    /// short when it is more than `LONG`.
    pub(super) fn at(&self, at: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let start = at.checked_sub(1).map_or(0, |before| self.ends[before]);
        self.packed[start as usize..self.ends[at] as usize]
            .iter()
            .map(|packed| {
                let distance = packed & ((1 << WINDOW_BITS) - 1);
                (distance as usize, (packed >> WINDOW_BITS) as usize)
            })
    }
}

/// How many bytes are the same from `a` and from `b` on, `most` at most.
pub(super) fn same(data: &[u8], a: usize, b: usize, most: usize) -> usize {
    let (a, b) = (&data[a..a + most], &data[b..b + most]);
    let chunks = a.chunks_exact(8).zip(b.chunks_exact(8));
    for (at, (a, b)) in chunks.enumerate() {
        if a != b {
            return at * 8 + a.iter().zip(b).take_while(|(a, b)| a == b).count();
        }
    }
    let done = most / 8 * 8;
    let rest = a[done..].iter().zip(&b[done..]);
    done + rest.take_while(|(a, b)| a == b).count()
}

impl<'a> Matcher<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        let window = data.len().next_power_of_two().min(1 << WINDOW_BITS);
        Matcher {
            data,
            roots: vec![NONE; 1 << HASH_BITS],
            sides: vec![[NONE; 2]; window],
        }
    }

    /// The copies for `start..end`, which has to follow the chunk before.
    pub(super) fn find(&mut self, start: usize, end: usize) -> Matches {
        let mut matches = Matches {
            ends: Vec::with_capacity(end - start),
            packed: Vec::new(),
        };
        let mut found = Vec::new();
        let mut skip_to = start;
        for at in start..end {
            found.clear();
            if at >= skip_to {
                self.near(at, &mut found);
            }
            // Inside a long copy, only as much is compared as a tree needs.
            let most = if at < skip_to { COMPARED } else { usize::MAX };
            self.insert(at, most, &mut found);
            if at >= skip_to {
                for (distance, len) in &found {
                    let len = (*len).min(LONG + 1) as u32;
                    matches.packed.push(len << WINDOW_BITS | *distance as u32);
                }
                if let Some((_, len)) = found.last().filter(|(_, len)| *len > LONG) {
                    skip_to = at + len;
                }
            }
            matches.ends.push(matches.packed.len() as u32);
        }
        matches
    }

    fn near(&self, at: usize, found: &mut Vec<(usize, usize)>) {
        let data = self.data;
        let most = data.len() - at;
        let mut best = 1;
        for distance in 1..=NEAR.min(at) {
            if best >= 3 || best >= most {
                break;
            }
            let from = at - distance;
            if data[from..from + 2] == data[at..at + 2] && data[from + best] == data[at + best] {
                let len = same(data, from, at, most);
                if len > best {
                    best = len;
                    found.push((distance, len));
                }
            }
        }
    }

    /// Adds a position to its tree, and to `found` the copies longer than those in it, of
    /// `most` bytes at most.
    fn insert(&mut self, at: usize, most: usize, found: &mut Vec<(usize, usize)>) {
        let data = self.data;
        let Some(first) = data[at..].first_chunk::<4>() else {
            return;
        };
        let hash = u32::from_le_bytes(*first).wrapping_mul(0x1e35_a7bd) >> (32 - HASH_BITS);
        let mask = self.sides.len() - 1;
        // Too near the end, the order of the strings is not known.
        let keep = data.len() - at >= COMPARED;
        let most = most.min(data.len() - at);
        let compared = most.min(COMPARED);
        let mut next = self.roots[hash as usize];
        if keep {
            self.roots[hash as usize] = at as u32;
        }
        let mut best = found.last().map_or(1, |(_, len)| *len);
        // Where the next smaller and the next greater string go, and how much of the string
        // the last ones share.
        let mut open = [(at & mask, 0), (at & mask, 1)];
        let mut shared = [0, 0];
        for depth in 0..=DEPTH {
            let node = next as usize;
            if next == NONE || depth == DEPTH || at - node > (1 << WINDOW_BITS) - 16 {
                next = NONE;
                break;
            }
            let known = shared[0].min(shared[1]);
            let len = known + same(data, node + known, at + known, most - known);
            if len > best {
                best = len;
                found.push((at - node, len));
            }
            if len >= compared {
                if keep {
                    let sides = self.sides[node & mask];
                    for ((node, side), value) in open.into_iter().zip(sides) {
                        self.sides[node][side] = value;
                    }
                }
                return;
            }
            let side = usize::from(data[at + len] < data[node + len]);
            shared[side] = len;
            if keep {
                self.sides[open[side].0][open[side].1] = next;
            }
            open[side] = (node & mask, 1 - side);
            next = self.sides[node & mask][1 - side];
        }
        debug_assert_eq!(next, NONE);
        if keep {
            for (node, side) in open {
                self.sides[node][side] = NONE;
            }
        }
    }
}
