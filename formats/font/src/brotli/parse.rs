//! Chooses the copies: the cheapest way from the start of a chunk to its end.

use super::matches::{same, Matches, LONG, WINDOW_BITS};
use super::{COPY, INSERT, NEAR};

/// Some literals and then a copy, as they are in the stream.
#[derive(Clone, Copy)]
pub(super) struct Command {
    pub(super) insert: u32,
    /// 0 only at the end of a meta-block, where there may be no copy.
    pub(super) copy: u32,
    /// Below 16, one of the short distance codes; else the distance and 15.
    pub(super) distance: u32,
}

/// The number of the insert length code and of the copy length code.
fn length_codes(insert: u32, copy: u32) -> (usize, usize) {
    let of = |codes: &[(u32, u32); 24], len: u32| {
        codes.partition_point(|(base, _)| *base <= len).max(1) - 1
    };
    (of(&INSERT, insert), of(&COPY, copy))
}

fn command_symbol(insert: usize, copy: usize, last_distance: bool) -> usize {
    let cell = match (insert / 8, copy / 8) {
        (0, copy @ 0..=1) if last_distance => copy,
        (insert, copy) => [[2, 3, 6], [4, 5, 8], [7, 9, 10]][insert][copy],
    };
    cell << 6 | (insert % 8) << 3 | (copy % 8)
}

impl Command {
    /// The symbol, and the value and the number of the bits after it.
    pub(super) fn symbol(&self) -> (usize, [(u32, u32); 2]) {
        let copy_len = self.copy.max(2);
        let (insert, copy) = length_codes(self.insert, copy_len);
        let extra = [
            (self.insert - INSERT[insert].0, INSERT[insert].1),
            (copy_len - COPY[copy].0, COPY[copy].1),
        ];
        (command_symbol(insert, copy, self.distance == 0), extra)
    }

    /// Whether a distance symbol follows.
    pub(super) fn has_distance(&self) -> bool {
        self.copy > 0 && self.symbol().0 >= 128
    }

    pub(super) fn distance_context(&self) -> usize {
        self.copy.min(5) as usize - 2
    }
}

/// How distances are written: `NPOSTFIX` and `NDIRECT`.
#[derive(Clone, Copy, Default)]
pub(super) struct Distances {
    pub(super) postfix: u32,
    pub(super) direct: u32,
}

impl Distances {
    pub(super) fn symbols(self) -> usize {
        16 + self.direct as usize + (48 << self.postfix)
    }

    /// The symbol, and the value and the number of the bits after it.
    pub(super) fn symbol(self, code: u32) -> (usize, u32, u32) {
        if code < 16 + self.direct {
            return (code as usize, 0, 0);
        }
        let past = code - 16 - self.direct;
        let (low, high) = (past & ((1 << self.postfix) - 1), (past >> self.postfix) + 4);
        let extra = high.ilog2() - 1;
        let half = high >> extra & 1;
        let symbol = 16 + self.direct + ((2 * (extra - 1) + half) << self.postfix) + low;
        (symbol as usize, high - ((2 + half) << extra), extra)
    }
}

/// What things cost at each position of a chunk, in 256ths of a bit.
pub(super) struct Costs {
    /// What all the literals before a position would cost.
    pub(super) literals: Vec<u32>,
    /// Which of the lists below is used at a position.
    pub(super) kinds: Vec<(u8, u8)>,
    pub(super) commands: Vec<Vec<u32>>,
    /// For each kind, by the context.
    pub(super) distances: Vec<[Vec<u32>; 4]>,
    pub(super) coding: Distances,
}

/// The last four distances, the newest first.
pub(super) type Last = [u32; 4];

/// The distance that a short code stands for.
fn short(last: &Last, code: usize) -> Option<usize> {
    let distance = match code {
        0..=3 => last[code],
        4..=9 => last[0].checked_add_signed(NEAR[code - 4])?,
        _ => last[1].checked_add_signed(NEAR[code - 10])?,
    };
    Some(distance as usize).filter(|distance| *distance > 0)
}

pub(super) fn push(last: &mut Last, code: u32) {
    if code > 0 {
        let distance = match code {
            1..=15 => short(last, code as usize).unwrap_or(1) as u32,
            _ => code - 15,
        };
        *last = [distance, last[0], last[1], last[2]];
    }
}

/// The best command that ends at a position.
#[derive(Clone, Copy)]
struct Node {
    cost: u32,
    /// Where its literals start.
    start: u32,
    copy: u32,
    distance: u32,
    last: Last,
}

/// The cheapest commands for `len` bytes from `start` on.
pub(super) fn parse(
    data: &[u8],
    start: usize,
    len: usize,
    matches: &Matches,
    costs: &Costs,
    last: Last,
) -> Vec<Command> {
    let data = &data[..start + len];
    let mut nodes = vec![
        Node {
            cost: u32::MAX,
            start: 0,
            copy: 0,
            distance: 0,
            last,
        };
        len + 1
    ];
    nodes[0].cost = 0;
    // The positions from which literals are cheapest, and by how much.
    let mut starts: Vec<(i64, usize)> = Vec::new();
    let mut skip_to = 0;
    for at in 0..len {
        let node = nodes[at];
        if node.cost < u32::MAX {
            if at > 0 {
                let mut last = nodes[node.start as usize].last;
                push(&mut last, node.distance);
                nodes[at].last = last;
            }
            let ahead = i64::from(node.cost) - i64::from(costs.literals[at]);
            let place = starts.partition_point(|(other, _)| *other <= ahead);
            starts.insert(place, (ahead, at));
            starts.truncate(3);
        }
        if at < skip_to || len - at < 2 {
            continue;
        }
        let here = start + at;
        let reach = here.min((1 << WINDOW_BITS) - 16);
        let (command_kind, distance_kind) = costs.kinds[at];
        let commands = &costs.commands[usize::from(command_kind)];
        let distances = &costs.distances[usize::from(distance_kind)];
        let mut longest = 0;
        for (rank, (ahead, from)) in starts.iter().take(3).enumerate() {
            let before = (ahead + i64::from(costs.literals[at])) as u32;
            let insert = length_codes((at - from) as u32, 2).0;
            let before = before + (INSERT[insert].1 << 8);
            let last = nodes[*from].last;
            let mut update = |copy_len: usize, code: usize, distance: u32, own: Option<u32>| {
                let explicit = commands[command_symbol(insert, code, distance == 0)];
                let implicit = distance == 0 && insert < 8 && code < 16;
                let distance_cost = match own {
                    _ if implicit => 0,
                    Some(cost) => cost,
                    None => distances[copy_len.min(5) - 2][distance as usize],
                };
                let cost = before + explicit + (COPY[code].1 << 8) + distance_cost;
                let node = &mut nodes[at + copy_len];
                if cost < node.cost {
                    node.cost = cost;
                    node.start = *from as u32;
                    node.copy = copy_len as u32;
                    node.distance = distance;
                }
            };
            let mut best = 1;
            for code in 0..16 {
                let Some(distance) = short(&last, code).filter(|distance| *distance <= reach)
                else {
                    continue;
                };
                if best >= len - at || data[here + best] != data[here + best - distance] {
                    continue;
                }
                let found = same(data, here - distance, here, len - at);
                if found <= best {
                    continue;
                }
                let shortest = if found > LONG { found } else { best + 1 };
                let mut copy = length_codes(0, shortest as u32).1;
                for copy_len in shortest..=found {
                    copy += usize::from(
                        COPY.get(copy + 1)
                            .is_some_and(|next| next.0 as usize <= copy_len),
                    );
                    update(copy_len, copy, code as u32, None);
                }
                best = found;
                longest = longest.max(found);
            }
            if rank >= 2 {
                continue;
            }
            let mut best = 1;
            for (distance, mut found) in matches.at(at) {
                if found > LONG {
                    found = same(data, here - distance, here, len - at);
                }
                found = found.min(len - at);
                if found <= best {
                    continue;
                }
                let code = distance as u32 + 15;
                let (symbol, _, extra) = costs.coding.symbol(code);
                let shortest = if found > LONG { found } else { best + 1 };
                let mut copy = length_codes(0, shortest as u32).1;
                for copy_len in shortest..=found {
                    copy += usize::from(
                        COPY.get(copy + 1)
                            .is_some_and(|next| next.0 as usize <= copy_len),
                    );
                    let cost = distances[copy_len.min(5) - 2][symbol] + (extra << 8);
                    update(copy_len, copy, code, Some(cost));
                }
                best = found;
                longest = longest.max(found);
            }
        }
        if longest > LONG {
            skip_to = at + longest;
        }
    }

    let mut commands = Vec::new();
    let mut at = len;
    // Without a copy at the end, the rest are literals.
    let end = starts.first().map_or(0, |(_, from)| *from);
    let rest = i64::from(costs.literals[len]) + starts.first().map_or(0, |(ahead, _)| *ahead);
    if rest < i64::from(nodes[len].cost) {
        commands.push(Command {
            insert: (len - end) as u32,
            copy: 0,
            distance: 0,
        });
        at = end;
    }
    while at > 0 {
        let node = nodes[at];
        let copied = at - node.copy as usize;
        commands.push(Command {
            insert: copied as u32 - node.start,
            copy: node.copy,
            distance: node.distance,
        });
        at = node.start as usize;
    }
    commands.reverse();
    commands
}
