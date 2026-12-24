//! Blocks that are copies of what is decoded already (AV1, 5.11.26, 7.10.2 and
//! 7.11.3).

use primateria_core::{Error, Result};

use super::block::{Current, Tile};

/// How far away a copy is at least, in blocks of 64 samples.
const DELAY: usize = 4;

impl Tile<'_> {
    /// Reads how far away the original of a block is, in eighths of a sample.
    pub(super) fn read_vector(&mut self, block: &Current) -> Result<[i16; 2]> {
        let likely = self.likely_vector(block);
        let joint = self.symbols.symbol(&mut self.chances.vector.joint);
        let mut vector = likely;
        for (part, is_there) in [joint >= 2, joint % 2 == 1].into_iter().enumerate() {
            if !is_there {
                continue;
            }
            let symbols = &mut self.symbols;
            let chances = &mut self.chances.vector.parts[part];
            let is_negative = symbols.flag(&mut chances.sign);
            // Always whole samples.
            let distance = match symbols.symbol(&mut chances.class) {
                0 => i32::from(symbols.flag(&mut chances.lowest)) + 1,
                class => {
                    let bits = chances.bits[..class].iter_mut().enumerate();
                    let low = bits.fold(0, |low, (at, chances)| {
                        low | i32::from(symbols.flag(chances)) << at
                    });
                    (1 << class) + low + 1
                }
            };
            vector[part] += if is_negative { -distance } else { distance } * 8;
        }
        match self.is_valid(block, vector) {
            true => Ok(vector.map(|part| part as i16)),
            false => Err(Error::Corrupt("avif: copy of what is not decoded")),
        }
    }

    /// The vector that those of blocks around suggest.
    fn likely_vector(&self, block: &Current) -> [i32; 2] {
        let size = block.known.size;
        let mut near = Neighbours {
            tile: self,
            place: [block.row, block.column],
            sides: [size.units_high(), size.units_wide()],
            found: Vec::new(),
        };
        let Neighbours { place, sides, .. } = near;
        near.scan(1, 1);
        near.scan(0, 1);
        if size.longer() <= 6 && place[0] > 0 {
            near.add([place[0] - 1, place[1] + sides[1]], |_| 4);
        }
        let nearest = near.found.len();
        if place[0] > 0 && place[1] > 0 {
            near.add([place[0] - 1, place[1] - 1], |_| 4);
        }
        near.scan(1, 3);
        near.scan(0, 3);
        if sides[0] > 1 {
            near.scan(1, 5);
        }
        if sides[1] > 1 {
            near.scan(0, 5);
        }
        // The nearest come first, and of them those that were found more often.
        let (first, others) = near.found.split_at_mut(nearest);
        for part in [first, others] {
            part.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
        }
        let ends = [self.frame.down, self.frame.across];
        for (vector, _) in near.found.iter().take(2) {
            let limited = [0, 1].map(|at| {
                let side = sides[at] as i32 * 32;
                let before = place[at] as i32 * 32;
                let after = (ends[at] as i32 * 32) - side - before;
                i32::from(vector[at]).clamp(-before - 128 - side, after + 128 + side)
            });
            if limited != [0; 2] {
                return limited;
            }
        }
        let side = 4 << self.sequence.block_shift();
        match block.row * 4 < self.rows[0] * 4 + side {
            true => [0, -(side as i32 + 256) * 8],
            false => [-(side as i32) * 8, 0],
        }
    }

    /// Whether the original is in the tile and decoded, and not too close.
    fn is_valid(&self, block: &Current, vector: [i32; 2]) -> bool {
        let place = [block.row * 4, block.column * 4];
        let size = block.known.size;
        let sides = [size.high(), size.wide()];
        let tile = [self.rows, self.columns].map(|ends| ends.map(|end| end as i32 * 4));
        let [x, y] = self.sequence.halved;
        let halved = [y, x];
        let mut last = [0; 2];
        for at in 0..2 {
            if vector[at].abs() >= 1 << 14 {
                return false;
            }
            let start = place[at] as i32 + (vector[at] >> 3);
            let end = start + sides[at] as i32;
            // Small blocks have the chroma of their neighbours too.
            let more = block.has_chroma && sides[at] < 8 && halved[at] == 1;
            if start - i32::from(more) * 4 < tile[at][0] || end > tile[at][1] {
                return false;
            }
            last[at] = end as usize - 1;
        }
        let shift = self.sequence.block_shift() + 2;
        let [row, from_row] = [place[0] >> shift, last[0] >> shift];
        let [column, from_column] = [place[1] >> 6, last[1] >> 6];
        let across = (self.columns[1] - self.columns[0]).div_ceil(16);
        let gradient = 1 + DELAY + usize::from(self.sequence.big_blocks);
        from_row <= row
            && from_row * across + from_column + DELAY < row * across + column
            && from_column + DELAY < column + gradient * (row - from_row)
    }

    /// Copies all planes of a block.
    pub(super) fn copy(&mut self, block: &Current) {
        for plane in 0..if block.has_chroma { 3 } else { 1 } {
            let halved = self.sequence.halved_in(plane);
            let size = block.known.size.halved(halved);
            let (w, h) = (size.wide(), size.high());
            let x = (block.column >> halved[0]) * 4;
            let y = (block.row >> halved[1]) * 4;
            // In halves of a sample, which only chroma has.
            let from = |at: usize, part: usize, halved: usize| {
                let twice = at as i32 * 2 + (i32::from(block.known.vector[part]) >> 2 >> halved);
                (twice as usize / 2, twice as usize % 2)
            };
            let (from_x, half_x) = from(x, 1, halved[0]);
            let (from_y, half_y) = from(y, 0, halved[1]);
            let plane = &mut self.frame.planes[plane];
            let stride = plane.width;
            for row in 0..h {
                let from = (from_y + row) * stride + from_x;
                let to = (y + row) * stride + x;
                if half_x + half_y == 0 {
                    plane.samples.copy_within(from..from + w, to);
                    continue;
                }
                for column in 0..w {
                    let sample = |across: usize, down: usize| {
                        u32::from(plane.samples[from + column + across + down * stride])
                    };
                    let sum = sample(0, 0)
                        + sample(half_x, 0)
                        + sample(0, half_y)
                        + sample(half_x, half_y);
                    plane.samples[to + column] = ((sum + 2) >> 2) as u16;
                }
            }
        }
    }
}

/// The vectors of copied blocks around a block, and how much each counts.
struct Neighbours<'a> {
    tile: &'a Tile<'a>,
    /// The row and the column of the block, and how many it has.
    place: [usize; 2],
    sides: [usize; 2],
    found: Vec<([i16; 2], usize)>,
}

impl Neighbours<'_> {
    /// Counts the block at a place in the tile with the weight that `weight`
    /// says for its sides, which is what comes out.
    fn add(
        &mut self,
        [row, column]: [usize; 2],
        weight: impl Fn([usize; 2]) -> usize,
    ) -> Option<usize> {
        let tile = self.tile;
        let is_inside = (tile.rows[0]..tile.rows[1]).contains(&row)
            && (tile.columns[0]..tile.columns[1]).contains(&column);
        let block = is_inside.then(|| tile.frame.block(row, column))?;
        let weight = weight([block.size.units_high(), block.size.units_wide()]);
        if block.is_copied {
            match self
                .found
                .iter()
                .position(|(vector, _)| *vector == block.vector)
            {
                Some(at) => self.found[at].1 += weight,
                None if self.found.len() < 8 => self.found.push((block.vector, weight)),
                None => {}
            }
        }
        Some(weight)
    }

    /// Counts the blocks in a row above, or in a column to the left if `along`
    /// is 0.
    fn scan(&mut self, along: usize, distance: usize) {
        let (place, sides) = (self.place, self.sides);
        let ends = [self.tile.frame.down, self.tile.frame.across];
        let is_far = distance > 1;
        let odd = |side: usize| place[side] % 2;
        let (more, skipped) = match is_far {
            true => (odd(1 - along), 1 - odd(along)),
            false => (0, 0),
        };
        let Some(line) = (place[1 - along] + more).checked_sub(distance) else {
            return;
        };
        let least = match (sides[along] >= 16, is_far) {
            (true, _) => 4,
            (_, true) => 2,
            _ => 1,
        };
        let end = sides[along].min(ends[along] - place[along]).min(16);
        let mut at = 0;
        while at < end {
            let mut near = [line; 2];
            near[along] = place[along] + skipped + at;
            let weight = |known: [usize; 2]| known[along].min(sides[along]).max(least) * 2;
            match self.add(near, weight) {
                Some(weight) => at += weight / 2,
                None => break,
            }
        }
    }
}
