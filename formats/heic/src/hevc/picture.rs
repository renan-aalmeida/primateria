//! The samples of a picture and what later steps need to know of its blocks.

/// One of luma, Cb and Cr.
#[derive(Clone)]
pub(crate) struct Plane {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Bits per sample.
    pub(crate) depth: u32,
    pub(crate) samples: Vec<u16>,
}

impl Plane {
    pub(crate) fn new(width: usize, height: usize, depth: u32) -> Self {
        Plane {
            width,
            height,
            depth,
            samples: vec![0; width * height],
        }
    }

    pub(crate) fn row(&self, y: usize) -> &[u16] {
        &self.samples[y * self.width..][..self.width]
    }

    pub(crate) fn row_mut(&mut self, y: usize) -> &mut [u16] {
        &mut self.samples[y * self.width..][..self.width]
    }
}

/// What the decoder of slices and the filters after it share: the samples, how
/// the coding tree blocks are laid out, and what is known of each block.
pub(super) struct Frame {
    /// Luma, and Cb and Cr if there are.
    pub(super) planes: Vec<Plane>,
    pub(super) width: usize,
    pub(super) height: usize,
    /// The size of coding tree blocks as a power of 2, and how many there are.
    pub(super) ctb: u32,
    pub(super) across: usize,
    pub(super) down: usize,
    /// The coding tree blocks in the order they are stored, as their places in
    /// rows, and the other way around.
    pub(super) order: Vec<usize>,
    pub(super) rank: Vec<usize>,
    /// Of each coding tree block, in rows: its tile, its slice if it is decoded
    /// by now, and its offsets.
    pub(super) tile: Vec<usize>,
    pub(super) slice: Vec<Option<usize>>,
    pub(super) offsets: Vec<[Offsets; 3]>,
    /// Of each 4 by 4 samples: how luma is predicted, and whether its left
    /// (1) and its upper edge (2) are filtered.
    pub(super) modes: Vec<u8>,
    pub(super) edges: Vec<u8>,
    /// Of each 8 by 8 samples: how often it was split, its QP, and whether it
    /// is exact already, so that no filter changes it.
    pub(super) depths: Vec<u8>,
    pub(super) qps: Vec<i8>,
    pub(super) exact: Vec<bool>,
}

/// What is added to the samples of one plane of a coding tree block.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Offsets {
    #[default]
    None,
    /// To the samples of four bands of 32, from this one on.
    Band(u8, [i16; 4]),
    /// To samples below or above their neighbours in one of four directions.
    Edge(u8, [i16; 4]),
}

impl Frame {
    /// The place among the coding tree blocks of a sample of luma.
    #[inline]
    pub(super) fn block(&self, x: usize, y: usize) -> usize {
        (y >> self.ctb) * self.across + (x >> self.ctb)
    }

    /// The place among the blocks of 4 by 4.
    #[inline]
    pub(super) fn small(&self, x: usize, y: usize) -> usize {
        (y / 4) * (self.width / 4) + x / 4
    }

    /// The place among the blocks of 8 by 8.
    #[inline]
    pub(super) fn cell(&self, x: usize, y: usize) -> usize {
        (y / 8) * (self.width / 8) + x / 8
    }

    /// Whether the sample at `there`, if there is one, comes before the block
    /// at `here` in the same slice and tile.
    #[inline]
    pub(super) fn is_known(&self, here: (usize, usize), there: (usize, usize)) -> bool {
        if there.0 >= self.width || there.1 >= self.height {
            return false;
        }
        let (block, other) = (self.block(here.0, here.1), self.block(there.0, there.1));
        if block == other {
            let mask = (1 << self.ctb) - 1;
            return depth_first(there.0 & mask, there.1 & mask)
                <= depth_first(here.0 & mask, here.1 & mask);
        }
        self.slice[other].is_some()
            && self.slice[other] == self.slice[block]
            && self.tile[other] == self.tile[block]
            && self.rank[other] < self.rank[block]
    }
}

/// Where a block of 4 by 4 comes in the order of a coding tree: the bits of its
/// place in turns.
#[inline]
fn depth_first(x: usize, y: usize) -> u16 {
    const APART: [u16; 16] = [0, 1, 4, 5, 16, 17, 20, 21, 64, 65, 68, 69, 80, 81, 84, 85];
    APART[(x / 4) & 15] | (APART[(y / 4) & 15] << 1)
}
