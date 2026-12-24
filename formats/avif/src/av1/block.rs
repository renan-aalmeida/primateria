//! The blocks of a tile: how they are split, what they say of themselves, and
//! their samples before the filters (AV1, 5.11).

use primateria_core::{Error, Result};

use super::frame::{Block, Frame, Size, Unit};
use super::header::{self, Header, Restoration, Sequence};
use super::intra::{self, Around, Mode};
use super::residual::{Quantizers, Scratch};
use super::symbol::{Chances, Symbols};
use super::tables::SELF_GUIDED;
use super::transform::{Kind, Kinds};

/// A tile on its way.
pub(super) struct Tile<'a> {
    pub(super) sequence: &'a Sequence,
    pub(super) header: &'a Header,
    pub(super) frame: &'a mut Frame,
    pub(super) symbols: Symbols<'a>,
    pub(super) chances: Box<Chances>,
    pub(super) scratch: Box<Scratch>,
    /// Where it is, in units of 4 samples: from and to.
    pub(super) rows: [usize; 2],
    pub(super) columns: [usize; 2],
    /// What transforms above and to the left have left for contexts, for each 4
    /// samples of each plane.
    pub(super) above: [Vec<u8>; 3],
    pub(super) left: [[u8; 48]; 3],
    /// Which units in and around the superblock are decoded, for each plane: a
    /// bit for each column in each row, from one before it on.
    decoded: [[u64; 34]; 3],
    q: i32,
    /// Whether the superblock can still change the quantizer.
    can_change: bool,
    filter_changes: [i8; 4],
    /// The last parameters of each plane that restore units.
    wiener: [[[i32; 3]; 2]; 3],
    self_guided: [[i32; 2]; 3],
    /// Colours of all palettes of luma and Cb so far.
    palettes: Vec<[[u16; 8]; 2]>,
    /// Those of the block, and which one each sample has, in rows of 64.
    colours: [[u16; 8]; 3],
    maps: Box<[[u8; 64 * 64]; 2]>,
    /// The kinds of transforms for each 4 by 4 samples of luma of a copied
    /// block, by its place in 32 rows of 32.
    pub(super) kinds: Box<[Kinds; 1024]>,
    /// Where luma ends that is decoded for the block.
    luma_ends: [usize; 2],
}

/// A block on its way.
pub(super) struct Current {
    pub(super) row: usize,
    pub(super) column: usize,
    pub(super) known: Block,
    pub(super) has_chroma: bool,
    /// Whether there are blocks above and to the left, for luma and chroma.
    has_above: [bool; 2],
    has_left: [bool; 2],
    pub(super) is_lossless: bool,
    pub(super) quantizers: Quantizers,
    /// How luma and chroma are predicted.
    modes: [Mode; 2],
    /// The mode of luma that chances of transforms depend on.
    pub(super) direction: usize,
    /// How much of luma goes into Cb and Cr.
    alphas: Option<[i32; 2]>,
}

impl<'a> Tile<'a> {
    pub(super) fn new(
        sequence: &'a Sequence,
        header: &'a Header,
        frame: &'a mut Frame,
        data: &'a [u8],
        [row, column]: [usize; 2],
    ) -> Self {
        let columns = [header.columns[column], header.columns[column + 1]];
        // Blocks and transforms can go on past the picture.
        let marks = vec![0; frame.across + 32];
        Tile {
            sequence,
            header,
            symbols: Symbols::new(data, header.adapts),
            chances: Chances::new(header.q),
            scratch: Scratch::new(),
            rows: [header.rows[row], header.rows[row + 1]],
            columns,
            above: [marks.clone(), marks.clone(), marks],
            left: [[0; 48]; 3],
            decoded: [[0; 34]; 3],
            q: header.q,
            can_change: false,
            filter_changes: [0; 4],
            wiener: [[[3, -7, 15]; 2]; 3],
            self_guided: [[-32, 31]; 3],
            palettes: Vec::new(),
            colours: [[0; 8]; 3],
            maps: Box::new([[0; 64 * 64]; 2]),
            kinds: Box::new([[Kind::Dct; 2]; 1024]),
            luma_ends: [0; 2],
            frame,
        }
    }

    pub(super) fn decode(mut self) -> Result<()> {
        let shift = self.sequence.block_shift();
        for row in (self.rows[0]..self.rows[1]).step_by(1 << shift) {
            self.left = [[0; 48]; 3];
            for column in (self.columns[0]..self.columns[1]).step_by(1 << shift) {
                self.can_change = self.header.delta_q.is_some();
                self.clear_decoded(row, column);
                self.read_units(row, column);
                self.split(row, column, shift as u8 + 2)?;
            }
            if self.symbols.is_overrun() {
                return Err(Error::Corrupt("avif: truncated tile"));
            }
        }
        Ok(())
    }

    /// At first what is above and to the left of a superblock is decoded, as far
    /// as the tile goes.
    fn clear_decoded(&mut self, row: usize, column: usize) {
        for (plane, decoded) in self.decoded.iter_mut().enumerate() {
            let [x, y] = self.sequence.halved_in(plane);
            let side = 1 << self.sequence.block_shift();
            let across = ((self.columns[1] - column) >> x).min((side >> x) + 1);
            let down = ((self.rows[1] - row) >> y).min(side >> y);
            *decoded = [0; 34];
            decoded[0] = (1 << (across + 1)) - 1;
            decoded[1..=down].fill(1);
        }
    }

    /// Reads how the units are restored that start in a superblock.
    fn read_units(&mut self, row: usize, column: usize) {
        let header = self.header;
        let side = 1 << self.sequence.block_shift();
        for plane in 0..self.sequence.planes {
            if header.restoration[plane] == Restoration::None {
                continue;
            }
            let [x, y] = self.sequence.halved_in(plane);
            let unit = 1 << header.unit_shifts[plane.min(1)];
            let units = &self.frame.units[plane];
            let (across, down) = (units.across, units.all.len() / units.across);
            let first_row = |row: usize| (row * (4 >> y)).div_ceil(unit).min(down);
            // Columns are counted after upscaling.
            let first_column = |column: usize| {
                let place = column * (4 >> x) * header.denominator;
                place.div_ceil(unit * 8).min(across)
            };
            for row in first_row(row)..first_row(row + side) {
                for column in first_column(column)..first_column(column + side) {
                    self.frame.units[plane].all[row * across + column] = self.read_unit(plane);
                }
            }
        }
    }

    fn read_unit(&mut self, plane: usize) -> Unit {
        let symbols = &mut self.symbols;
        let kind = match self.header.restoration[plane] {
            Restoration::Wiener => usize::from(symbols.flag(&mut self.chances.wiener)),
            Restoration::SelfGuided => 2 * usize::from(symbols.flag(&mut self.chances.self_guided)),
            _ => symbols.symbol(&mut self.chances.restoration),
        };
        match kind {
            0 => Unit::None,
            1 => {
                const RANGES: [(i32, i32, u32); 3] = [(-5, 10, 1), (-23, 8, 2), (-17, 46, 3)];
                let mut taps = self.wiener[plane];
                for taps in &mut taps {
                    // Chroma has two taps less.
                    let first = usize::from(plane > 0);
                    for (tap, (min, max, spread)) in taps.iter_mut().zip(RANGES).skip(first) {
                        *tap = symbols.near(min, max, spread, *tap);
                    }
                }
                self.wiener[plane] = taps;
                if plane > 0 {
                    taps.iter_mut().for_each(|taps| taps[0] = 0);
                }
                Unit::Wiener(taps)
            }
            _ => {
                let set = symbols.bits(4) as usize;
                let [radius, _, other_radius, _] = SELF_GUIDED[set];
                let weights = &mut self.self_guided[plane];
                weights[0] = match radius {
                    0 => 0,
                    _ => symbols.near(-96, 31, 4, weights[0]),
                };
                weights[1] = match other_radius {
                    0 => (128 - weights[0]).clamp(-32, 95),
                    _ => symbols.near(-32, 95, 4, weights[1]),
                };
                Unit::SelfGuided(set, *weights)
            }
        }
    }

    /// Whether there is a block of the tile above and to the left of a place.
    fn has_neighbours(&self, row: usize, column: usize) -> [bool; 2] {
        [row > self.rows[0], column > self.columns[0]]
    }

    /// Decodes a square whose side is a power of 2, in one block or several.
    fn split(&mut self, row: usize, column: usize, log: u8) -> Result<()> {
        if row >= self.frame.down || column >= self.frame.across {
            return Ok(());
        }
        let half = 1 << (log - 3);
        let quarter = half / 2;
        let whole = Size { w: log, h: log };
        let level = Size {
            h: log - 1,
            ..whole
        };
        let upright = Size {
            w: log - 1,
            ..whole
        };
        let small = whole.split();
        match self.read_partition(row, column, log) {
            0 => self.block(row, column, whole),
            1 => {
                self.block(row, column, level)?;
                self.block_inside(row + half, column, level)
            }
            2 => {
                self.block(row, column, upright)?;
                self.block_inside(row, column + half, upright)
            }
            3 => {
                for (down, across) in [(0, 0), (0, half), (half, 0), (half, half)] {
                    match log {
                        3 => self.block(row + down, column + across, small)?,
                        _ => self.split(row + down, column + across, log - 1)?,
                    }
                }
                Ok(())
            }
            4 => {
                self.block(row, column, small)?;
                self.block(row, column + half, small)?;
                self.block(row + half, column, level)
            }
            5 => {
                self.block(row, column, level)?;
                self.block(row + half, column, small)?;
                self.block(row + half, column + half, small)
            }
            6 => {
                self.block(row, column, small)?;
                self.block(row + half, column, small)?;
                self.block(row, column + half, upright)
            }
            7 => {
                self.block(row, column, upright)?;
                self.block(row, column + half, small)?;
                self.block(row + half, column + half, small)
            }
            8 => {
                let size = Size {
                    h: log - 2,
                    ..whole
                };
                (0..4).try_for_each(|at| self.block_inside(row + at * quarter, column, size))
            }
            _ => {
                let size = Size {
                    w: log - 2,
                    ..whole
                };
                (0..4).try_for_each(|at| self.block_inside(row, column + at * quarter, size))
            }
        }
    }

    fn block_inside(&mut self, row: usize, column: usize, size: Size) -> Result<()> {
        match row < self.frame.down && column < self.frame.across {
            true => self.block(row, column, size),
            false => Ok(()),
        }
    }

    /// How a square is split, as the specification counts it.
    fn read_partition(&mut self, row: usize, column: usize, log: u8) -> usize {
        let half = 1 << (log - 3);
        let has_rows = row + half < self.frame.down;
        let has_columns = column + half < self.frame.across;
        if !has_rows && !has_columns {
            return 3;
        }
        let [has_above, has_left] = self.has_neighbours(row, column);
        let is_above_split = has_above && self.frame.block(row - 1, column).size.w < log;
        let is_left_split = has_left && self.frame.block(row, column - 1).size.h < log;
        let context = usize::from(is_left_split) * 2 + usize::from(is_above_split);
        let chances = &mut self.chances.partition[usize::from(log) - 3][context];
        if has_rows && has_columns {
            let count = match log {
                3 => 4,
                7 => 8,
                _ => 10,
            };
            return self.symbols.one_of(count, chances);
        }
        // The square goes past the picture, and all that split it on that side
        // count together.
        let kinds: &[usize] = match (has_columns, log) {
            (true, 7) => &[2, 3, 4, 6, 7],
            (true, _) => &[2, 3, 4, 6, 7, 9],
            (false, 7) => &[1, 3, 4, 5, 6],
            (false, _) => &[1, 3, 4, 5, 6, 8],
        };
        let chance = |kind: &usize| chances[*kind] - chances[kind - 1];
        let sum: u16 = kinds.iter().map(chance).sum();
        let is_split = self.symbols.flag(&mut [(1 << 15) - sum, 1 << 15, 0]);
        match (is_split, has_columns) {
            (true, _) => 3,
            (false, true) => 1,
            (false, false) => 2,
        }
    }

    fn block(&mut self, row: usize, column: usize, size: Size) -> Result<()> {
        let [x, y] = self.sequence.halved;
        if self.sequence.planes > 1 && [x, y] == [1, 0] && size.h > size.w {
            return Err(Error::Corrupt("avif: a block that chroma has no size for"));
        }
        let (wide, high) = (size.units_wide(), size.units_high());
        // Of small blocks that share a block of chroma the last one has it.
        let is_early =
            high == 1 && y == 1 && row % 2 == 0 || wide == 1 && x == 1 && column % 2 == 0;
        let has_chroma = self.sequence.planes > 1 && !is_early;
        let [has_above, has_left] = self.has_neighbours(row, column);
        let row_of_chroma = row - usize::from(has_chroma && y == 1 && high == 1);
        let column_of_chroma = column - usize::from(has_chroma && x == 1 && wide == 1);
        let [above_chroma, left_chroma] = self.has_neighbours(row_of_chroma, column_of_chroma);
        let mut block = Current {
            row,
            column,
            known: Block {
                size,
                ..Block::default()
            },
            has_chroma,
            has_above: [has_above, above_chroma],
            has_left: [has_left, left_chroma],
            is_lossless: false,
            quantizers: Quantizers::default(),
            modes: [Mode::Plain(intra::DC, 0); 2],
            direction: intra::DC,
            alphas: None,
        };
        self.read_info(&mut block)?;
        self.read_colours_of_samples(&block);
        self.read_transform_size(&mut block);
        self.remember(&block);
        if block.known.is_skipped {
            for plane in 0..if has_chroma { 3 } else { 1 } {
                let [x, y] = self.sequence.halved_in(plane);
                self.above[plane][column >> x..(column + wide) >> x].fill(0);
                let first = (row >> y) % 32;
                let count = ((row + high) >> y) - (row >> y);
                self.left[plane][first..first + count].fill(0);
            }
        }
        if block.known.is_copied {
            self.copy(&block);
        }
        self.transforms(&block)
    }

    /// Keeps what later blocks need to know.
    fn remember(&mut self, block: &Current) {
        let frame = &mut *self.frame;
        let number = frame.blocks.len() as u32;
        frame.blocks.push(block.known);
        let size = block.known.size;
        let columns = block.column..(block.column + size.units_wide()).min(frame.across);
        for row in block.row..(block.row + size.units_high()).min(frame.down) {
            frame.block_at[row * frame.across..][columns.clone()].fill(number);
        }
    }

    fn read_info(&mut self, block: &mut Current) -> Result<()> {
        let header = self.header;
        if header.segment_first {
            self.read_segment(block)?;
        }
        let is_skipped = header.segment_first && {
            let segment = block.known.segment.into();
            header.feature(segment, header::SKIP).is_some()
        };
        block.known.is_skipped = is_skipped || {
            let [above, left] = self.neighbours(block);
            let context = [above, left]
                .into_iter()
                .flatten()
                .filter(|block| block.is_skipped);
            let context = context.count();
            self.symbols.flag(&mut self.chances.skip[context])
        };
        if !header.segment_first {
            self.read_segment(block)?;
        }
        block.is_lossless = header.lossless[usize::from(block.known.segment)];
        self.read_strength(block);
        self.read_changes(block);
        block.known.filter_changes = self.filter_changes;
        let q = header.q_of_segment(block.known.segment.into(), self.q);
        block.quantizers = self.quantizers(q);

        if header.copies && self.symbols.flag(&mut self.chances.copies) {
            block.known.is_copied = true;
            block.known.vector = self.read_vector(block)?;
            return Ok(());
        }
        self.read_modes(block);
        Ok(())
    }

    /// The blocks above and to the left, if they are in the tile.
    fn neighbours(&self, block: &Current) -> [Option<&Block>; 2] {
        let (row, column) = (block.row, block.column);
        [
            block.has_above[0].then(|| self.frame.block(row - 1, column)),
            block.has_left[0].then(|| self.frame.block(row, column - 1)),
        ]
    }

    fn read_segment(&mut self, block: &mut Current) -> Result<()> {
        if self.header.segments.is_none() {
            return Ok(());
        }
        let [above, left] = self.neighbours(block);
        let [above, left] =
            [above, left].map(|block| block.map(|block| usize::from(block.segment)));
        let corner = (above.and(left)).map(|_| {
            let corner = self.frame.block(block.row - 1, block.column - 1);
            usize::from(corner.segment)
        });
        let likely = match (above, left) {
            (Some(above), Some(_)) if corner == Some(above) => above,
            (_, Some(left)) => left,
            (Some(above), None) => above,
            (None, None) => 0,
        };
        let mut segment = likely;
        if !block.known.is_skipped {
            let context = match corner {
                None => 0,
                _ if corner == above && corner == left => 2,
                _ if corner == above || corner == left || above == left => 1,
                _ => 0,
            };
            let step = self.symbols.symbol(&mut self.chances.segment[context]);
            let count = self.header.last_segment + 1;
            segment = Self::segment_near(step, likely, count)
                .filter(|segment| *segment < count)
                .ok_or(Error::Corrupt("avif: no such segment"))?;
        }
        block.known.segment = segment as u8;
        Ok(())
    }

    /// The segment that is `step` in the order that starts with the likely one
    /// and goes on with those on both sides.
    fn segment_near(step: usize, likely: usize, count: usize) -> Option<usize> {
        let room = likely.min(count.checked_sub(likely + 1)?);
        if step > 2 * room {
            return match likely * 2 < count {
                true => Some(step),
                false => count.checked_sub(step + 1),
            };
        }
        match step % 2 {
            1 => Some(likely + step.div_ceil(2)),
            _ => Some(likely - step / 2),
        }
    }

    /// Which strength of the directional filter its 64 by 64 samples have: the
    /// first block that has coefficients says it.
    fn read_strength(&mut self, block: &Current) {
        let Some(cdef) = &self.header.cdef else {
            return;
        };
        if block.known.is_skipped {
            return;
        }
        let across = self.frame.strengths_across;
        let (row, column) = (block.row / 16, block.column / 16);
        if self.frame.strengths[row * across + column].is_some() {
            return;
        }
        let strength = self.symbols.bits(cdef.bits) as u8;
        let size = block.known.size;
        let columns = column..(column + size.units_wide().div_ceil(16)).min(across);
        let rows = self.frame.strengths.chunks_exact_mut(across).skip(row);
        for row in rows.take(size.units_high().div_ceil(16)) {
            row[columns.clone()].fill(Some(strength));
        }
    }

    /// Changes of the quantizer and of the loop filter, which only the first
    /// block of a superblock has.
    fn read_changes(&mut self, block: &Current) {
        let Some(shift) = self.header.delta_q.filter(|_| self.can_change) else {
            return;
        };
        self.can_change = false;
        let side = self.sequence.block_shift() as u8 + 2;
        if block.known.size == (Size { w: side, h: side }) && block.known.is_skipped {
            return;
        }
        let mut read = |chances: &mut [u16; 5], shift: u32| {
            let mut size = self.symbols.symbol(chances) as u32;
            if size == 3 {
                let bits = self.symbols.bits(3) + 1;
                size = self.symbols.bits(bits) + (1 << bits) + 1;
            }
            let is_negative = size > 0 && self.symbols.bit();
            let change = (size << shift) as i32;
            if is_negative {
                -change
            } else {
                change
            }
        };
        let change = read(&mut self.chances.delta_q, shift);
        if change != 0 {
            self.q = (self.q + change).clamp(1, 255);
        }
        if let Some((shift, is_split)) = self.header.delta_filter {
            let count = match (is_split, self.sequence.planes) {
                (false, _) => 1,
                (true, 1) => 2,
                (true, _) => 4,
            };
            for at in 0..count {
                let chances = &mut self.chances.delta_filter[at + usize::from(is_split)];
                let level = i32::from(self.filter_changes[at]) + read(chances, shift);
                self.filter_changes[at] = level.clamp(-63, 63) as i8;
            }
        }
    }

    fn read_modes(&mut self, block: &mut Current) {
        let size = block.known.size;
        let context = |block: Option<&Block>| {
            const CONTEXTS: [usize; 13] = [0, 1, 2, 3, 4, 4, 4, 4, 3, 0, 1, 2, 0];
            block.map_or(0, |block| CONTEXTS[usize::from(block.mode)])
        };
        let [above, left] = self.neighbours(block).map(context);
        // The smallest blocks have fewer angles.
        let has_turn = size.w + size.h > 5;
        let mode = self.symbols.symbol(&mut self.chances.y_mode[above][left]);
        block.known.mode = mode as u8;
        block.direction = mode;
        block.modes[0] = self.read_turn(mode, has_turn);
        let mut chroma_mode = intra::DC;
        if block.has_chroma {
            let of_chroma = size.halved(self.sequence.halved);
            let can_use_luma = match block.is_lossless {
                true => of_chroma == Size::UNIT,
                false => size.longer() <= 5,
            };
            let chances = &mut self.chances.uv_mode[usize::from(can_use_luma)][mode];
            chroma_mode = self.symbols.one_of(13 + usize::from(can_use_luma), chances);
            block.known.chroma_mode = chroma_mode as u8;
            if chroma_mode == intra::FROM_LUMA {
                block.alphas = Some(self.read_alphas());
                block.modes[1] = Mode::Plain(intra::DC, 0);
            } else {
                block.modes[1] = self.read_turn(chroma_mode, has_turn);
            }
        }
        if has_turn && size.longer() <= 6 && self.header.screen_content {
            self.read_palettes(block, mode == intra::DC, chroma_mode == intra::DC);
        }
        let can_filter = self.sequence.filter_intra && mode == intra::DC && size.longer() <= 5;
        if can_filter && block.known.colours[0] == 0 {
            let [w, h] = [size.w, size.h].map(|side| usize::from(side) - 2);
            if self.symbols.flag(&mut self.chances.filters[w][h]) {
                let filter = self.symbols.symbol(&mut self.chances.filter_mode);
                block.modes[0] = Mode::Filter(filter);
                // Of the mode that is most like it: down, across and between.
                block.direction = [0, 1, 2, 6, 0][filter];
            }
        }
    }

    /// A mode with its angle, if it has one.
    fn read_turn(&mut self, mode: usize, has_turn: bool) -> Mode {
        let has_angle = (intra::VERTICAL..=intra::LAST_ANGLE).contains(&mode);
        let turn = match has_turn && has_angle {
            true => {
                let chances = &mut self.chances.angle_delta[mode - intra::VERTICAL];
                self.symbols.symbol(chances) as i32 - 3
            }
            false => 0,
        };
        Mode::Plain(mode, turn * 3)
    }

    /// How much of luma goes into Cb and Cr, in eighths.
    fn read_alphas(&mut self) -> [i32; 2] {
        // For each 0 is none, 1 negative and 2 positive.
        let signs = self.symbols.symbol(&mut self.chances.cfl_sign) + 1;
        let signs = [signs / 3, signs % 3];
        let mut alphas = [0; 2];
        for (alpha, [sign, other]) in alphas.iter_mut().zip([signs, [signs[1], signs[0]]]) {
            if sign > 0 {
                let chances = &mut self.chances.cfl_alpha[(sign - 1) * 3 + other];
                let size = self.symbols.symbol(chances) as i32 + 1;
                *alpha = if sign == 1 { -size } else { size };
            }
        }
        alphas
    }

    fn read_palettes(&mut self, block: &mut Current, for_luma: bool, for_chroma: bool) {
        let size = block.known.size;
        let size_context = usize::from(size.w + size.h) - 6;
        if for_luma {
            let context = self.neighbours(block).into_iter().flatten();
            let context = context.filter(|block| block.colours[0] > 0).count();
            if self
                .symbols
                .flag(&mut self.chances.palette_y[size_context][context])
            {
                let chances = &mut self.chances.palette_size[0][size_context];
                let count = self.symbols.symbol(chances) + 2;
                block.known.colours[0] = count as u8;
                self.read_palette(block, 0, count);
            }
        }
        if for_chroma && block.has_chroma {
            let context = usize::from(block.known.colours[0] > 0);
            if self.symbols.flag(&mut self.chances.palette_uv[context]) {
                let chances = &mut self.chances.palette_size[1][size_context];
                let count = self.symbols.symbol(chances) + 2;
                block.known.colours[1] = count as u8;
                self.read_palette(block, 1, count);
                self.read_cr_palette(count);
            }
        }
        if block.known.colours != [0; 2] {
            block.known.palette = self.palettes.len() as u32;
            self.palettes.push([self.colours[0], self.colours[1]]);
        }
    }

    /// The colours of luma or Cb, in rising order. Some are those of blocks above
    /// and to the left.
    fn read_palette(&mut self, block: &Current, plane: usize, count: usize) {
        let mut near = [0; 16];
        let mut known = 0;
        let [above, left] = self.neighbours(block);
        // Not from another row of 64 samples.
        let above = above.filter(|_| block.row % 16 != 0);
        for block in [above, left].into_iter().flatten() {
            let colours = usize::from(block.colours[plane]);
            if colours > 0 {
                let palette = &self.palettes[block.palette as usize][plane];
                near[known..known + colours].copy_from_slice(&palette[..colours]);
                known += colours;
            }
        }
        near[..known].sort_unstable();
        let near = near[..known].chunk_by(|a, b| a == b).map(|same| same[0]);

        let depth = self.sequence.depth;
        let max = (1u32 << depth) - 1;
        let colours = &mut self.colours[plane][..count];
        let mut at = 0;
        for colour in near {
            if at == count {
                break;
            }
            if self.symbols.bit() {
                colours[at] = colour;
                at += 1;
            }
        }
        if at < count {
            colours[at] = self.symbols.bits(depth) as u16;
            at += 1;
        }
        if at < count {
            let mut bits = depth - 3 + self.symbols.bits(2);
            // No two colours of luma are the same.
            let least = u32::from(plane == 0);
            while at < count {
                let step = self.symbols.bits(bits) + least;
                let colour = (u32::from(colours[at - 1]) + step).min(max);
                colours[at] = colour as u16;
                // As many as there are values left.
                let left = (max + 1 - colour).saturating_sub(least);
                bits = bits.min(left.max(1).next_power_of_two().ilog2());
                at += 1;
            }
        }
        colours.sort_unstable();
    }

    fn read_cr_palette(&mut self, count: usize) {
        let depth = self.sequence.depth;
        let colours = &mut self.colours[2][..count];
        if !self.symbols.bit() {
            colours
                .iter_mut()
                .for_each(|colour| *colour = self.symbols.bits(depth) as u16);
            return;
        }
        let bits = depth - 4 + self.symbols.bits(2);
        let mut last = self.symbols.bits(depth) as i32;
        colours[0] = last as u16;
        for colour in &mut colours[1..] {
            let step = self.symbols.bits(bits) as i32;
            let is_negative = step > 0 && self.symbols.bit();
            // Past one end it goes on from the other.
            last = (last + if is_negative { -step } else { step }) & ((1 << depth) - 1);
            *colour = last as u16;
        }
    }

    /// Which colour of the palette each sample has, along diagonals.
    fn read_colours_of_samples(&mut self, block: &Current) {
        let size = block.known.size;
        // Where a narrow block has chroma, that began one unit before.
        let left = [
            (self.frame.across - block.column).next_multiple_of(2),
            (self.frame.down - block.row).next_multiple_of(2),
        ];
        for (plane, count) in block.known.colours.into_iter().enumerate() {
            if count == 0 {
                continue;
            }
            let count = usize::from(count);
            let halved = self.sequence.halved_in(plane);
            let whole = size.halved(halved);
            let (wide, high) = (whole.wide(), whole.high());
            // Colours are only stored for what is in the picture.
            let shown =
                |units: usize, side: usize, halved: usize| ((units * 4) >> halved).min(side);
            let columns = shown(left[0], wide, halved[0]);
            let rows = shown(left[1], high, halved[1]);
            let map = &mut self.maps[plane];
            let chances = &mut self.chances.palette_color[plane][count - 2];
            map[0] = self.symbols.below(count as u32) as u8;
            for diagonal in 1..rows + columns - 1 {
                let first = diagonal.min(columns - 1);
                let last = (diagonal + 1).saturating_sub(rows);
                for x in (last..=first).rev() {
                    let at = (diagonal - x) * 64 + x;
                    let (order, context) = likely_colours(map, at);
                    let symbol = self.symbols.one_of(count, &mut chances[context]);
                    map[at] = order[symbol];
                }
            }
            for row in map.chunks_exact_mut(64).take(rows) {
                let last = row[columns - 1];
                row[columns..wide].fill(last);
            }
            for row in rows..high {
                map.copy_within((rows - 1) * 64..(rows - 1) * 64 + wide, row * 64);
            }
        }
    }

    fn read_transform_size(&mut self, block: &mut Current) {
        let known = block.known;
        let largest = known.size.at_most(6);
        let chooses = self.header.chooses_transform && known.size != Size::UNIT;
        if chooses && known.is_copied && !known.is_skipped && !block.is_lossless {
            let rows = (0..known.size.units_high()).step_by(largest.units_high());
            for row in rows {
                for column in (0..known.size.units_wide()).step_by(largest.units_wide()) {
                    let place = [block.row + row, block.column + column];
                    self.read_transform_split(block, place, largest, 0);
                }
            }
            return;
        }
        let mut size = largest;
        if block.is_lossless {
            size = Size::UNIT;
        } else if chooses && !known.is_copied {
            let sides = [0, 1].map(|side| {
                let known = self.neighbours(block)[side];
                known.map_or(0, |known| match (known.is_copied, side) {
                    (true, 0) => known.size.w,
                    (true, _) => known.size.h,
                    (false, 0) => known.transform.w,
                    (false, _) => known.transform.h,
                })
            });
            let context = usize::from(sides[0] >= largest.w) + usize::from(sides[1] >= largest.h);
            let splits = usize::from(largest.longer()) - 2;
            let chances = &mut self.chances.depth[splits - 1][context];
            let count = if splits == 1 { 2 } else { 3 };
            for _ in 0..self.symbols.one_of(count, chances) {
                size = size.split();
            }
        }
        block.known.transform = size;
        self.set_transform_size([block.row, block.column], known.size, size);
    }

    fn set_transform_size(&mut self, [row, column]: [usize; 2], area: Size, size: Size) {
        // Only copied blocks have transforms of several sizes.
        if !self.header.copies {
            return;
        }
        let frame = &mut *self.frame;
        let columns = column..(column + area.units_wide()).min(frame.across);
        for row in row..(row + area.units_high()).min(frame.down) {
            frame.transform_at[row * frame.across..][columns.clone()].fill(size);
        }
    }

    fn read_transform_split(
        &mut self,
        block: &mut Current,
        [row, column]: [usize; 2],
        size: Size,
        depth: u32,
    ) {
        if row >= self.frame.down || column >= self.frame.across {
            return;
        }
        if size != Size::UNIT && depth < 2 {
            let across = self.frame.across;
            let above = match row > block.row {
                true => self.frame.transform_at[(row - 1) * across + column].w,
                false if !block.has_above[0] => 6,
                false => match self.frame.block(row - 1, column) {
                    known if known.is_skipped && known.is_copied => known.size.w,
                    _ => self.frame.transform_at[(row - 1) * across + column].w,
                },
            };
            let left = match column > block.column {
                true => self.frame.transform_at[row * across + column - 1].h,
                false if !block.has_left[0] => 6,
                false => match self.frame.block(row, column - 1) {
                    known if known.is_skipped && known.is_copied => known.size.h,
                    _ => self.frame.transform_at[row * across + column - 1].h,
                },
            };
            let largest = block.known.size.longer().min(6);
            let context = usize::from(size.longer() != largest) * 3
                + usize::from(6 - largest) * 6
                + usize::from(above < size.w)
                + usize::from(left < size.h);
            if self.symbols.flag(&mut self.chances.splits[context]) {
                let part = size.split();
                for down in (0..size.units_high()).step_by(part.units_high()) {
                    for right in (0..size.units_wide()).step_by(part.units_wide()) {
                        let place = [row + down, column + right];
                        self.read_transform_split(block, place, part, depth + 1);
                    }
                }
                return;
            }
        }
        self.set_transform_size([row, column], size, size);
        block.known.transform = size;
    }

    /// Predicts the block, if it is not copied, and adds its transforms: for
    /// each 64 by 64 samples first those of luma, then those of chroma.
    fn transforms(&mut self, block: &Current) -> Result<()> {
        let size = block.known.size;
        let part = size.at_most(6);
        for row in (0..size.high()).step_by(64) {
            for column in (0..size.wide()).step_by(64) {
                for plane in 0..if block.has_chroma { 3 } else { 1 } {
                    let halved = self.sequence.halved_in(plane);
                    let area = part.halved(halved);
                    let start = [
                        (block.column >> halved[0]) * 4 + (column >> halved[0]),
                        (block.row >> halved[1]) * 4 + (row >> halved[1]),
                    ];
                    if plane == 0 && block.known.is_copied && !block.is_lossless {
                        self.transform_tree(block, start, area)?;
                        continue;
                    }
                    let transform = match (block.is_lossless, plane) {
                        (true, _) => Size::UNIT,
                        (_, 0) => block.known.transform,
                        _ => size.halved(halved).at_most(5),
                    };
                    for y in (0..area.high()).step_by(transform.high()) {
                        for x in (0..area.wide()).step_by(transform.wide()) {
                            let place = [start[0] + x, start[1] + y];
                            self.transform_block(block, plane, place, transform)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The transforms of luma of a copied block, which has some of several sizes.
    fn transform_tree(&mut self, block: &Current, [x, y]: [usize; 2], area: Size) -> Result<()> {
        if x >= self.frame.across * 4 || y >= self.frame.down * 4 {
            return Ok(());
        }
        let size = self.frame.transform_at[y / 4 * self.frame.across + x / 4];
        if area.w <= size.w && area.h <= size.h {
            return self.transform_block(block, 0, [x, y], area);
        }
        let part = area.split();
        for down in (0..area.high()).step_by(part.high()) {
            for right in (0..area.wide()).step_by(part.wide()) {
                self.transform_tree(block, [x + right, y + down], part)?;
            }
        }
        Ok(())
    }

    fn transform_block(
        &mut self,
        block: &Current,
        plane: usize,
        [x, y]: [usize; 2],
        size: Size,
    ) -> Result<()> {
        let halved = self.sequence.halved_in(plane);
        let ends = [
            (self.frame.across * 4) >> halved[0],
            (self.frame.down * 4) >> halved[1],
        ];
        if x >= ends[0] || y >= ends[1] {
            return Ok(());
        }
        let is_chroma = usize::from(plane > 0);
        let mask = (1 << self.sequence.block_shift()) - 1;
        // The place in the superblock, where 1 is the first.
        let column = ((((x / 4) << halved[0]) & mask) >> halved[0]) + 1;
        let row = ((((y / 4) << halved[1]) & mask) >> halved[1]) + 1;
        let decoded = &mut self.decoded[plane];
        let (wide, high) = (size.units_wide(), size.units_high());
        let has_above_right = decoded[row - 1] >> (column + wide) & 1 == 1;
        let has_below_left = decoded[row + high] >> (column - 1) & 1 == 1;
        for row in &mut decoded[row..row + high] {
            *row |= ((1 << wide) - 1) << column;
        }

        if !block.known.is_copied {
            let origin = [
                (block.column >> halved[0]) * 4,
                (block.row >> halved[1]) * 4,
            ];
            if block.known.colours[is_chroma] > 0 {
                self.paint(plane, [x, y], origin, size);
            } else {
                let around = Around {
                    has_above: block.has_above[is_chroma] || y > origin[1],
                    has_left: block.has_left[is_chroma] || x > origin[0],
                    has_above_right,
                    has_below_left,
                    filters: self.sequence.edge_filter,
                    is_smooth: self.is_near_smooth(block, plane),
                    ends,
                };
                let mode = block.modes[is_chroma];
                intra::predict(&mut self.frame.planes[plane], [x, y], size, mode, &around);
                if let Some(alphas) = block.alphas.filter(|_| plane > 0) {
                    let (luma, chroma) = self.frame.planes.split_at_mut(1);
                    let chroma = &mut chroma[plane - 1];
                    let ends = self.luma_ends;
                    let alpha = alphas[plane - 1];
                    intra::add_luma(&luma[0], chroma, [x, y], size, halved, ends, alpha);
                }
            }
            if plane == 0 {
                self.luma_ends = [x + size.wide(), y + size.high()];
            }
        }
        if !block.known.is_skipped {
            self.residual(block, plane, [x, y], size)?;
        }
        Ok(())
    }

    /// Fills a transform with the colours of the palette.
    fn paint(&mut self, plane: usize, [x, y]: [usize; 2], origin: [usize; 2], size: Size) {
        let map = &self.maps[plane.min(1)];
        let colours = &self.colours[plane];
        for row in y..y + size.high() {
            let from = &map[(row - origin[1]) * 64 + x - origin[0]..][..size.wide()];
            let to = &mut self.frame.planes[plane].row_mut(row)[x..][..size.wide()];
            for (to, from) in to.iter_mut().zip(from) {
                *to = colours[usize::from(*from)];
            }
        }
    }

    /// Whether the block above or to the left is predicted smoothly.
    fn is_near_smooth(&self, block: &Current, plane: usize) -> bool {
        let (row, column) = (block.row, block.column);
        if plane == 0 {
            let near = self.neighbours(block);
            return near
                .into_iter()
                .flatten()
                .any(|block| intra::is_smooth(block.mode.into()));
        }
        // Of small blocks the last one has the mode of chroma.
        let [x, y] = self.sequence.halved;
        let is_smooth = |row: usize, column: usize| {
            intra::is_smooth(self.frame.block(row, column).chroma_mode.into())
        };
        let above = || is_smooth(row - 1 - (row & y), column | x);
        let left = || is_smooth(row | y, column - 1 - (column & x));
        block.has_above[1] && above() || block.has_left[1] && left()
    }
}

/// The colours in the order of how likely a sample has them, and a context, by
/// the samples to the left, above and between.
fn likely_colours(map: &[u8; 64 * 64], at: usize) -> ([u8; 8], usize) {
    let mut scores = [0u8; 8];
    let (has_left, has_above) = (at % 64 > 0, at >= 64);
    let mut count = |at: usize, score: u8| scores[usize::from(map[at])] += score;
    if has_left {
        count(at - 1, 2);
    }
    if has_left && has_above {
        count(at - 65, 1);
    }
    if has_above {
        count(at - 64, 2);
    }
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7];
    // Colours with the same score stay in order.
    order.sort_by_key(|colour| std::cmp::Reverse(scores[usize::from(*colour)]));
    let [a, b, c] = [0, 1, 2].map(|at| scores[usize::from(order[at])]);
    let context = match a + 2 * b + 2 * c {
        2 => 0,
        5 => 4,
        6 => 3,
        7 => 2,
        _ => 1,
    };
    (order, context)
}
