//! The coefficients of a transform (AV1, 5.11.39 and 7.12.3).

use primateria_core::{Error, Result};

use super::block::{Current, Tile};
use super::frame::Size;
use super::symbol::{CoefficientChances, Symbols};
use super::tables::{AC_Q, BASE_CONTEXT, DC_Q, MATRICES};
use super::transform::{
    self, Between,
    Kind::{Adst, Dct, Flipped, Identity},
    Kinds,
};

/// The sets of transforms that a block chooses from, the smaller ones first.
const ONLY_DCT: &[Kinds] = &[[Dct, Dct]];
const PREDICTED: [&[Kinds]; 2] = [
    &[
        [Identity, Identity],
        [Dct, Dct],
        [Adst, Adst],
        [Adst, Dct],
        [Dct, Adst],
    ],
    &[
        [Identity, Identity],
        [Dct, Dct],
        [Dct, Identity],
        [Identity, Dct],
        [Adst, Adst],
        [Adst, Dct],
        [Dct, Adst],
    ],
];
const COPIED: [&[Kinds]; 3] = [
    &[[Identity, Identity], [Dct, Dct]],
    &[
        [Identity, Identity],
        [Dct, Identity],
        [Identity, Dct],
        [Dct, Dct],
        [Adst, Dct],
        [Dct, Adst],
        [Flipped, Dct],
        [Dct, Flipped],
        [Adst, Adst],
        [Flipped, Flipped],
        [Adst, Flipped],
        [Flipped, Adst],
    ],
    &[
        [Identity, Identity],
        [Dct, Identity],
        [Identity, Dct],
        [Adst, Identity],
        [Identity, Adst],
        [Flipped, Identity],
        [Identity, Flipped],
        [Dct, Dct],
        [Adst, Dct],
        [Dct, Adst],
        [Flipped, Dct],
        [Dct, Flipped],
        [Adst, Adst],
        [Flipped, Flipped],
        [Adst, Flipped],
        [Flipped, Adst],
    ],
];

/// The transforms that go with the modes of prediction of chroma.
const OF_MODE: [Kinds; 14] = [
    [Dct, Dct],
    [Adst, Dct],
    [Dct, Adst],
    [Dct, Dct],
    [Adst, Adst],
    [Adst, Dct],
    [Dct, Adst],
    [Dct, Adst],
    [Adst, Dct],
    [Adst, Adst],
    [Adst, Dct],
    [Dct, Adst],
    [Adst, Adst],
    [Dct, Dct],
];

fn kinds_for(size: Size, is_copied: bool, few: bool) -> &'static [Kinds] {
    match (is_copied, size.longer(), size.shorter()) {
        (_, 6, _) | (false, 5, _) => ONLY_DCT,
        (false, _, 4) => PREDICTED[0],
        (false, ..) => PREDICTED[usize::from(!few)],
        (true, 5, _) => COPIED[0],
        (true, ..) if few => COPIED[0],
        (true, _, 4) => COPIED[1],
        (true, ..) => COPIED[2],
    }
}

/// The order of coefficients of transforms that are not one-dimensional, by the
/// width and the height from 4 to 32: along diagonals, as places in rows.
static SCANS: [[[u16; 1024]; 4]; 4] = {
    let mut scans = [[[0; 1024]; 4]; 4];
    let mut size = 0;
    while size < 16 {
        let (w, h) = (4 << (size / 4), 4 << (size % 4));
        let mut count = 0;
        let mut diagonal = 0;
        while diagonal < w + h - 1 {
            // Of squares each goes the other way than the one before.
            let goes_up = w > h || w == h && diagonal % 2 == 0;
            let mut step = 0;
            while step <= diagonal {
                let y = if goes_up { diagonal - step } else { step };
                let x = diagonal - y;
                if x < w && y < h {
                    scans[size / 4][size % 4][count] = (y * w + x) as u16;
                    count += 1;
                }
                step += 1;
            }
            diagonal += 1;
        }
        size += 1;
    }
    scans
};

/// From a row of levels to the next.
const STRIDE: usize = 36;

/// What the coefficients of a transform need, kept from one to the next.
pub(super) struct Scratch {
    /// Levels as far as chances depend on them, with four columns and four rows
    /// of zeros after them, and one more.
    levels: [u8; 36 * STRIDE + 1],
    /// All zeros between two transforms.
    coefficients: [i32; 1024],
    between: Between,
}

impl Scratch {
    pub(super) fn new() -> Box<Self> {
        Box::new(Scratch {
            levels: [0; 36 * STRIDE + 1],
            coefficients: [0; 1024],
            between: [[[0; 8]; 64]; 8],
        })
    }
}

/// The quantizers of the first coefficient and the others, of each plane.
pub(super) type Quantizers = [[u32; 2]; 3];

impl Tile<'_> {
    pub(super) fn quantizers(&self, q: i32) -> Quantizers {
        let depth = (self.sequence.depth as usize - 8) / 2;
        self.header.q_offsets.map(|[dc, ac]| {
            let at = |offset: i32| (q + offset).clamp(0, 255) as usize;
            [DC_Q[depth][at(dc)].into(), AC_Q[depth][at(ac)].into()]
        })
    }

    /// Reads the coefficients of the transform at `(x, y)` of a plane and adds
    /// it to the prediction.
    pub(super) fn residual(
        &mut self,
        block: &Current,
        plane: usize,
        [x, y]: [usize; 2],
        size: Size,
    ) -> Result<()> {
        let halved = self.sequence.halved_in(plane);
        let is_chroma = usize::from(plane > 0);
        let [x4, y4] = [x / 4, y / 4];
        let ends = [self.frame.across >> halved[0], self.frame.down >> halved[1]];
        // What is past the picture does not count.
        let above = x4..(x4 + size.units_wide()).min(ends[0]);
        let left = y4 % 32..y4 % 32 + size.units_high().min(ends[1] - y4);
        let above_marks = &self.above[plane][above];
        let left_marks = &self.left[plane][left];
        let whole = block.known.size.halved(halved);
        let context = zero_context(above_marks, left_marks, is_chroma == 1, size, whole);
        let marks = above_marks.iter().chain(left_marks);
        let sign: i32 = marks
            .map(|mark| [0, -1, 1, 0][usize::from(mark >> 6)])
            .sum();
        let sign_context = match sign {
            0 => 0,
            ..0 => 1,
            _ => 2,
        };

        let size_context = usize::from((size.shorter() + size.longer() - 3) / 2);
        let chances = &mut self.chances.coefficients;
        let is_zero = self
            .symbols
            .flag(&mut chances.all_zero[size_context][context]);
        let mut mark = 0;
        if is_zero {
            if plane == 0 && block.known.is_copied {
                self.set_kinds(x4, y4, size, [Dct, Dct]);
            }
        } else {
            let kinds = match plane {
                0 => self.read_kinds(block, x4, y4, size),
                _ => self.chroma_kinds(block, x4 << halved[0], y4 << halved[1], size),
            };
            let matrix = match self.header.matrices {
                Some(levels) if !block.is_lossless && !kinds.contains(&Identity) => {
                    MATRICES.get(levels[plane]).map(|planes| &planes[is_chroma])
                }
                _ => None,
            };
            let mut reader = Reader {
                symbols: &mut self.symbols,
                chances: &mut self.chances.coefficients,
                scratch: &mut self.scratch,
                size,
                size_context,
                is_chroma,
                quantizers: block.quantizers[plane],
                matrix,
                limit: 1 << (self.sequence.depth + 7),
            };
            let (used, new_mark) = match kinds {
                [Identity, Identity] => reader.read::<BOTH>(sign_context)?,
                [Identity, _] => reader.read::<ACROSS>(sign_context)?,
                [_, Identity] => reader.read::<DOWN>(sign_context)?,
                _ => reader.read::<BOTH>(sign_context)?,
            };
            mark = new_mark;
            let Scratch {
                coefficients,
                between,
                ..
            } = &mut *self.scratch;
            let used = used + 1;
            transform::add(
                &mut self.frame.planes[plane],
                [x, y],
                size,
                (!block.is_lossless).then_some(kinds),
                coefficients,
                used,
                between,
            );
            coefficients[..used << size.w.min(5)].fill(0);
        }
        self.above[plane][x4..][..size.units_wide()].fill(mark);
        self.left[plane][y4 % 32..][..size.units_high()].fill(mark);
        Ok(())
    }

    fn read_kinds(&mut self, block: &Current, x4: usize, y4: usize, size: Size) -> Kinds {
        let header = self.header;
        let is_copied = block.known.is_copied;
        let set = kinds_for(size, is_copied, header.few_transforms);
        let mut kinds = [Dct, Dct];
        if set.len() > 1 && header.q_of_segment(block.known.segment.into(), header.q) > 0 {
            let chances = &mut self.chances.kind;
            let shorter = usize::from(size.shorter() - 2);
            let symbols = &mut self.symbols;
            kinds = set[match set.len() {
                2 => symbols.symbol(&mut chances.inter_3[shorter]),
                12 => symbols.symbol(&mut chances.inter_2),
                16 => symbols.symbol(&mut chances.inter_1[shorter]),
                5 => symbols.symbol(&mut chances.intra_2[shorter][block.direction]),
                _ => symbols.symbol(&mut chances.intra_1[shorter][block.direction]),
            }];
        }
        if is_copied {
            self.set_kinds(x4, y4, size, kinds);
        }
        kinds
    }

    /// Chroma of a copied block has the transforms of luma at the same place.
    fn set_kinds(&mut self, x4: usize, y4: usize, size: Size, kinds: Kinds) {
        for row in y4..y4 + size.units_high() {
            self.kinds[row % 32 * 32 + x4 % 32..][..size.units_wide()].fill(kinds);
        }
    }

    fn chroma_kinds(&self, block: &Current, column: usize, row: usize, size: Size) -> Kinds {
        let is_copied = block.known.is_copied;
        if block.is_lossless {
            return [Dct, Dct];
        }
        let kinds = match is_copied {
            true => self.kinds[row.max(block.row) % 32 * 32 + column.max(block.column) % 32],
            false => OF_MODE[usize::from(block.known.chroma_mode)],
        };
        match kinds_for(size, is_copied, self.header.few_transforms).contains(&kinds) {
            true => kinds,
            false => [Dct, Dct],
        }
    }
}

/// The context for whether there are any coefficients, by the marks that
/// transforms above and to the left have left, and by whether this one is as
/// large as its block.
fn zero_context(above: &[u8], left: &[u8], is_chroma: bool, size: Size, whole: Size) -> usize {
    if is_chroma {
        let is_marked = |marks: &[u8]| usize::from(marks.iter().any(|mark| *mark != 0));
        let is_part = whole.w + whole.h > size.w + size.h;
        return 7 + is_marked(above) + is_marked(left) + 3 * usize::from(is_part);
    }
    if size == whole {
        return 0;
    }
    let most = |marks: &[u8]| marks.iter().map(|mark| mark & 63).max().unwrap_or(0);
    let (above, left) = (most(above), most(left));
    match (above.min(left), above.max(left)) {
        (0, 0) => 1,
        (0, ..=3) => 2,
        (0, _) => 3,
        (_, ..=3) => 4,
        (..=3, _) => 5,
        _ => 6,
    }
}

/// Whether coefficients go on in both directions, or only one has a transform.
const BOTH: u8 = 0;
const ACROSS: u8 = 1;
const DOWN: u8 = 2;

struct Reader<'a, 'b> {
    symbols: &'a mut Symbols<'b>,
    chances: &'a mut CoefficientChances,
    scratch: &'a mut Scratch,
    size: Size,
    size_context: usize,
    is_chroma: usize,
    quantizers: [u32; 2],
    matrix: Option<&'static [u8; 1040]>,
    limit: i64,
}

impl Reader<'_, '_> {
    /// Reads the coefficients. What it gives is the last row that has one, and
    /// the mark for later contexts: the sum of all as far as 63, and the sign of
    /// the first in the upper two bits.
    fn read<const ALONG: u8>(&mut self, sign_context: usize) -> Result<(usize, u8)> {
        let stored = self.size.at_most(5);
        let (w, h) = (stored.wide(), stored.high());
        let end = self.read_end(ALONG != BOTH, stored);
        let scan = &SCANS[usize::from(stored.w) - 2][usize::from(stored.h) - 2][..w * h];
        let place = |at: usize| match ALONG {
            BOTH => usize::from(scan[at]),
            DOWN => at,
            _ => at % h * w + at / h,
        };
        let levels = &mut self.scratch.levels;
        levels[..STRIDE * (h + 4)].fill(0);

        let shape = match self.size.w.cmp(&self.size.h) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => 2,
        };
        let base = &mut self.chances.base[self.size_context][self.is_chroma];
        let more = &mut self.chances.more[self.size_context.min(3)][self.is_chroma];
        // The neighbours that come before in this order.
        let (near, nearest) = match ALONG {
            BOTH => ([1, STRIDE, STRIDE + 1, 2, 2 * STRIDE], STRIDE + 1),
            ACROSS => ([1, STRIDE, 2, 3, 4], 2),
            _ => ([1, STRIDE, 2 * STRIDE, 3 * STRIDE, 4 * STRIDE], 2 * STRIDE),
        };
        for at in (0..end).rev() {
            let place = place(at);
            let (row, column) = (place >> stored.w, place & (w - 1));
            let here = row * STRIDE + column;
            let after = &levels[here..][..4 * STRIDE + 1];
            let mut level = if at == end - 1 {
                let context = match at {
                    0 => 0,
                    _ if at <= w * h / 8 => 1,
                    _ if at <= w * h / 4 => 2,
                    _ => 3,
                };
                let chances = &mut self.chances.base_end[self.size_context][self.is_chroma];
                self.symbols.symbol(&mut chances[context]) + 1
            } else {
                let sum: u8 = near.iter().map(|next| after[*next].min(3)).sum();
                let context = usize::from(sum.div_ceil(2).min(4));
                let context = match ALONG {
                    _ if ALONG == BOTH && place == 0 => 0,
                    BOTH => context + usize::from(BASE_CONTEXT[shape][row.min(4)][column.min(4)]),
                    ACROSS => context + 26 + 5 * column.min(2),
                    _ => context + 26 + 5 * row.min(2),
                };
                self.symbols.symbol(&mut base[context])
            };
            if level > 2 {
                let sum = after[1] + after[STRIDE] + after[nearest];
                let context = usize::from(sum.div_ceil(2).min(6));
                let is_near = match ALONG {
                    BOTH => row < 2 && column < 2,
                    ACROSS => column == 0,
                    _ => row == 0,
                };
                let context = match (place, is_near) {
                    (0, _) => context,
                    (_, true) => context + 7,
                    (_, false) => context + 14,
                };
                for _ in 0..4 {
                    let step = self.symbols.symbol(&mut more[context]);
                    level += step;
                    if step < 3 {
                        break;
                    }
                }
            }
            levels[here] = level as u8;
        }

        // By how much larger transforms are scaled down.
        let shift = match self.size.w + self.size.h {
            ..=8 => 0,
            9 | 10 => 1,
            _ => 2,
        };
        let mut total = 0u32;
        let mut mark = 0;
        let mut last_row = 0;
        for at in 0..end {
            let place = place(at);
            let (row, column) = (place >> stored.w, place & (w - 1));
            let mut level = u32::from(self.scratch.levels[row * STRIDE + column]);
            if level == 0 {
                continue;
            }
            let is_negative = match at {
                0 => {
                    let chances = &mut self.chances.dc_sign[self.is_chroma][sign_context];
                    let is_negative = self.symbols.flag(chances);
                    mark = if is_negative { 1 << 6 } else { 2 << 6 };
                    is_negative
                }
                _ => self.symbols.bit(),
            };
            if level > 14 {
                level = (self.read_golomb()? + 14) & 0xf_ffff;
            }
            total = total.saturating_add(level);
            last_row = last_row.max(row);
            let mut quantizer = self.quantizers[usize::from(at > 0)];
            if let Some(matrix) = self.matrix {
                quantizer = (quantizer * weight(matrix, stored, row, column) + 16) >> 5;
            }
            let value = ((u64::from(level) * u64::from(quantizer)) & 0xff_ffff) as i64 >> shift;
            self.scratch.coefficients[place] = match is_negative {
                true => (-value).max(-self.limit),
                false => value.min(self.limit - 1),
            } as i32;
        }
        Ok((last_row, mark | total.min(63) as u8))
    }

    /// How many coefficients there are up to the last that is not 0.
    fn read_end(&mut self, is_along: bool, stored: Size) -> usize {
        let count = usize::from(stored.w + stored.h) - 4;
        let chances = &mut self.chances.end[count][self.is_chroma][usize::from(is_along)];
        let bits = self.symbols.one_of(count + 5, chances);
        if bits < 2 {
            return bits + 1;
        }
        let chances = &mut self.chances.end_extra[self.size_context][self.is_chroma][bits - 2];
        let high = u32::from(self.symbols.flag(chances));
        let rest = bits as u32 - 2;
        let extra = high << rest | self.symbols.bits(rest);
        (1 << (bits - 1)) + 1 + extra as usize
    }

    fn read_golomb(&mut self) -> Result<u32> {
        let mut bits = 0;
        while !self.symbols.bit() {
            bits += 1;
            if bits == 20 {
                return Err(Error::Corrupt("avif: coefficient too large"));
            }
        }
        Ok(1 << bits | self.symbols.bits(bits))
    }
}

/// How much a place counts, in 1/32: a sample of the largest matrix of the same
/// shape. That of a high transform is that of a wide one on its side.
fn weight(matrix: &[u8; 1040], size: Size, row: usize, column: usize) -> u32 {
    if size.h > size.w {
        let size = Size {
            w: size.h,
            h: size.w,
        };
        return weight(matrix, size, column, row);
    }
    // The middle one of those that a place stands for.
    let sample = |at: usize, side: u8, whole: u8| {
        let step = 1usize << (whole - side);
        at * step + step.div_ceil(2) - 1
    };
    let column = sample(column, size.w, 5);
    let at = if size.w == size.h {
        let row = sample(row, size.h, 5);
        let (short, long) = (row.min(column), row.max(column));
        long * (long + 1) / 2 + short
    } else {
        32 * 33 / 2 + sample(row, size.h, 4) * 32 + column
    };
    matrix[at].into()
}
