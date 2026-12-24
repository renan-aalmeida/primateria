//! The samples of a picture and what later blocks and filters need to know of
//! its blocks.

use super::header::{Header, Restoration, Sequence};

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

    /// Keeps the upper left part.
    pub(super) fn crop(&mut self, width: usize, height: usize) {
        for y in 0..height {
            let from = y * self.width;
            self.samples.copy_within(from..from + width, y * width);
        }
        self.samples.truncate(width * height);
        (self.width, self.height) = (width, height);
    }
}

/// The sides of a block or a transform in samples, as powers of 2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Size {
    pub(super) w: u8,
    pub(super) h: u8,
}

impl Size {
    pub(super) const UNIT: Size = Size { w: 2, h: 2 };

    pub(super) fn wide(self) -> usize {
        1 << self.w
    }

    pub(super) fn high(self) -> usize {
        1 << self.h
    }

    /// The width in units of 4 samples.
    pub(super) fn units_wide(self) -> usize {
        1 << (self.w - 2)
    }

    pub(super) fn units_high(self) -> usize {
        1 << (self.h - 2)
    }

    pub(super) fn longer(self) -> u8 {
        self.w.max(self.h)
    }

    pub(super) fn shorter(self) -> u8 {
        self.w.min(self.h)
    }

    /// Neither side longer than `log`.
    pub(super) fn at_most(self, log: u8) -> Size {
        Size {
            w: self.w.min(log),
            h: self.h.min(log),
        }
    }

    /// The transforms that one is split into.
    pub(super) fn split(self) -> Size {
        let longer = self.longer();
        let half = |side: u8| if side == longer { side - 1 } else { side };
        Size {
            w: half(self.w).max(2),
            h: half(self.h).max(2),
        }
    }

    /// The block of a plane whose sides are halved or not.
    pub(super) fn halved(self, halved: [usize; 2]) -> Size {
        Size {
            w: (self.w - halved[0] as u8).max(2),
            h: (self.h - halved[1] as u8).max(2),
        }
    }
}

/// What is known of a block after it is decoded.
#[derive(Clone, Copy, Default)]
pub(super) struct Block {
    pub(super) size: Size,
    pub(super) transform: Size,
    pub(super) mode: u8,
    pub(super) chroma_mode: u8,
    pub(super) segment: u8,
    pub(super) is_skipped: bool,
    /// It is a copy of samples that are `vector` away, in eighths: down and to
    /// the right.
    pub(super) is_copied: bool,
    pub(super) vector: [i16; 2],
    /// How many colours luma and chroma have, if they have a palette, and where
    /// it is.
    pub(super) colours: [u8; 2],
    pub(super) palette: u32,
    /// Changes of the levels of the loop filter.
    pub(super) filter_changes: [i8; 4],
}

/// How a unit is restored.
#[derive(Clone, Copy, Default)]
pub(super) enum Unit {
    #[default]
    None,
    /// The first three taps of the filters down and across.
    Wiener([[i32; 3]; 2]),
    /// The set of parameters and two weights.
    SelfGuided(usize, [i32; 2]),
}

/// A picture on its way.
pub(super) struct Frame {
    /// Their sides are those of whole superblocks.
    pub(super) planes: Vec<Plane>,
    /// The size in units of 4 samples.
    pub(super) across: usize,
    pub(super) down: usize,
    /// The first is where no other is yet.
    pub(super) blocks: Vec<Block>,
    /// Of each unit: its block, and the size of its transform.
    pub(super) block_at: Vec<u32>,
    pub(super) transform_at: Vec<Size>,
    /// Of each 64 by 64 samples: which strengths of the directional filter are
    /// used.
    pub(super) strengths: Vec<Option<u8>>,
    pub(super) strengths_across: usize,
    /// Of each plane.
    pub(super) units: [Units; 3],
}

/// The units that are restored, in rows.
#[derive(Default)]
pub(super) struct Units {
    pub(super) across: usize,
    pub(super) all: Vec<Unit>,
}

impl Frame {
    pub(super) fn new(sequence: &Sequence, header: &Header) -> Self {
        let [across, down] = header.units();
        let whole = |units: usize| units.next_multiple_of(1 << sequence.block_shift()) * 4;
        let (width, height) = (whole(across), whole(down));
        let planes = (0..sequence.planes).map(|plane| {
            let [x, y] = sequence.halved_in(plane);
            Plane::new(width >> x, height >> y, sequence.depth)
        });
        let mut units = <[Units; 3]>::default();
        for (plane, units) in units.iter_mut().enumerate().take(sequence.planes) {
            if header.restoration[plane] == Restoration::None {
                continue;
            }
            let halved = sequence.halved_in(plane);
            let shift = header.unit_shifts[plane.min(1)];
            let count = |side: usize, halved: usize| {
                ((side.div_ceil(1 << halved) + (1 << shift >> 1)) >> shift).max(1)
            };
            units.across = count(header.upscaled, halved[0]);
            units.all = vec![Unit::None; units.across * count(header.height, halved[1])];
        }
        Frame {
            planes: planes.collect(),
            across,
            down,
            blocks: vec![Block {
                size: Size::UNIT,
                ..Block::default()
            }],
            block_at: vec![0; across * down],
            transform_at: vec![Size::UNIT; across * down],
            strengths: vec![None; across.div_ceil(16) * down.div_ceil(16)],
            strengths_across: across.div_ceil(16),
            units,
        }
    }

    /// The block that holds a unit.
    pub(super) fn block(&self, row: usize, column: usize) -> &Block {
        &self.blocks[self.block_at[row * self.across + column] as usize]
    }
}
