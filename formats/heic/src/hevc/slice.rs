//! Slices: their headers, and the coding trees within them (H.265, 7.3.6 and
//! 7.3.8).

use primateria_core::{Error, Result};

use super::bits::Bits;
use super::cabac::{self, Cabac, Contexts};
use super::intra::{self, Around, Prediction};
use super::params::{reference_set, Deblocking, Pps, Sps};
use super::picture::{Frame, Offsets};

/// What holds for the blocks of a slice.
pub(super) struct Slice {
    qp: i32,
    /// Added to the QP of Cb and of Cr on top of the picture's.
    chroma_qp: [i32; 2],
    /// Whether luma and chroma have offsets.
    offsets: [bool; 2],
    pub(super) deblocking: Deblocking,
    /// Whether the filters mix samples with those of the slices before.
    pub(super) filter_across: bool,
}

/// The first fields of a slice header, which come before anything that depends
/// on the parameter sets.
pub(super) struct Start {
    pub(super) is_first: bool,
    pub(super) pps: u32,
}

fn read_start(bits: &mut Bits, kind: u8) -> Result<Start> {
    let is_first = bits.flag()?;
    if kind >= 16 {
        bits.skip(1);
    }
    Ok(Start {
        is_first,
        pps: bits.ue_to(63)?,
    })
}

pub(super) fn start(data: &[u8], kind: u8) -> Result<Start> {
    read_start(&mut Bits::new(data), kind)
}

pub(super) struct Header {
    /// The first coding tree block, by its place in rows.
    pub(super) block: usize,
    /// `None` for a part that goes on with the slice before.
    pub(super) slice: Option<Slice>,
    /// Where the coding trees start.
    pub(super) data: usize,
}

impl Header {
    pub(super) fn read(data: &[u8], kind: u8, sps: &Sps, pps: &Pps, blocks: usize) -> Result<Self> {
        let mut bits = Bits::new(data);
        let start = read_start(&mut bits, kind)?;
        let mut depends = false;
        let mut block = 0;
        if !start.is_first {
            depends = pps.dependent_slices && bits.flag()?;
            block = bits.bits(blocks.next_power_of_two().ilog2())? as usize;
        }
        let slice = match depends {
            true => None,
            false => Some(Slice::read(&mut bits, kind, sps, pps)?),
        };
        if pps.tiles.is_some() || pps.wavefront {
            // Where the pieces start, which is also where the one before ends.
            let count = bits.ue_to(blocks as u32)?;
            if count > 0 {
                let size = 1 + bits.ue_to(31)?;
                bits.skip(count as usize * size as usize);
            }
        }
        if pps.header_extension {
            let bytes = bits.ue_to(256)?;
            bits.skip(8 * bytes as usize);
        }
        let start = bits.aligned()?;
        Ok(Header {
            block,
            slice,
            data: start.min(data.len()),
        })
    }
}

impl Slice {
    fn read(bits: &mut Bits, kind: u8, sps: &Sps, pps: &Pps) -> Result<Self> {
        bits.skip(pps.extra_bits as usize);
        if bits.ue()? != 2 {
            return Err(Error::UnsupportedFeature("heic: predicted pictures"));
        }
        if pps.output_flag {
            bits.skip(1);
        }
        if !matches!(kind, 19 | 20) {
            bits.skip(sps.poc_bits as usize);
            let sets = &sps.reference_sets;
            if !bits.flag()? {
                reference_set(bits, sets, true)?;
            } else if sets.len() > 1 {
                bits.skip(sets.len().next_power_of_two().ilog2() as usize);
            }
            if let Some(known) = sps.long_term {
                if known > 0 && bits.ue()? > 0 || bits.ue()? > 0 {
                    return Err(Error::UnsupportedFeature("heic: long-term references"));
                }
            }
            if sps.temporal_mvp {
                bits.skip(1);
            }
        }
        let mut offsets = [false; 2];
        if sps.sao {
            offsets[0] = bits.flag()?;
            offsets[1] = sps.chroma && bits.flag()?;
        }
        let qp = pps.qp + bits.se(-101, 101)?;
        if !(-6 * (sps.luma_depth as i32 - 8)..=51).contains(&qp) {
            return Err(Error::Corrupt("heic: QP out of range"));
        }
        let mut chroma_qp = pps.chroma_qp;
        if pps.slice_chroma_qp {
            for qp in &mut chroma_qp {
                *qp += bits.se(-12, 12)?;
            }
        }
        let mut deblocking = pps.deblocking;
        if pps.deblocking_override && bits.flag()? {
            deblocking = Deblocking::read(bits)?;
        }
        let mut filter_across = pps.filter_across_slices;
        if filter_across && (offsets != [false; 2] || !deblocking.off) {
            filter_across = bits.flag()?;
        }
        Ok(Slice {
            qp,
            chroma_qp,
            offsets,
            deblocking,
            filter_across,
        })
    }
}

/// The QP of chroma for one counted as for luma.
pub(super) fn chroma_qp(qp: i32) -> i32 {
    const FROM_30: [i32; 13] = [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37];
    match qp {
        ..30 => qp,
        30..43 => FROM_30[(qp - 30) as usize],
        _ => qp - 6,
    }
}

/// What one slice, or part of one, leaves for the next.
#[derive(Default)]
pub(super) struct Progress {
    /// How many coding tree blocks are decoded.
    pub(super) next: usize,
    /// The contexts at the end of the part before.
    end: Option<Contexts>,
    /// Those after the second block of the row above, for rows that can be
    /// decoded at the same time.
    above: Option<Contexts>,
    /// The QP of the last block.
    qp: i32,
}

/// Decodes the coding trees of a slice, the last of `slices`, or of a part that
/// `depends` on what came before.
pub(super) fn decode(
    frame: &mut Frame,
    (sps, pps): (&Sps, &Pps),
    slices: &[Slice],
    progress: &mut Progress,
    data: &[u8],
    depends: bool,
) -> Result<()> {
    let index = slices.len() - 1;
    let slice = &slices[index];
    let mut contexts = Contexts::new(slice.qp);
    if depends {
        contexts = progress.end.take().unwrap_or(contexts);
    } else {
        progress.qp = slice.qp;
    }
    let mut trees = Trees {
        cabac: Cabac::new(data, 0, contexts),
        frame,
        sps,
        pps,
        slice,
        coefficients: Box::new([0; 1024]),
        edges: [false; 2],
        last_qp: progress.qp,
        qp: progress.qp,
        qp_delta: None,
        lossless: false,
    };
    let mut is_start = true;
    loop {
        let at = progress.next;
        let Some(&block) = trees.frame.order.get(at) else {
            return Err(Error::Corrupt("heic: slice past the end of the picture"));
        };
        let frame = &mut *trees.frame;
        frame.slice[block] = Some(index);
        let across = frame.across;
        let tile = frame.tile[block];
        let starts_tile = at == 0 || frame.tile[frame.order[at - 1]] != tile;
        if starts_tile || pps.wavefront && block % across == 0 {
            if !is_start {
                let start = trees.cabac.byte_after();
                trees.cabac.restart(start);
            }
            // A row goes on from the second block of the one above, if that is
            // of the same slice.
            let follows = pps.wavefront
                && across > 1
                && block >= across
                && frame.slice[block + 1 - across] == Some(index);
            let above = progress.above.clone().filter(|_| follows);
            trees.cabac.contexts = above.unwrap_or_else(|| Contexts::new(slice.qp));
            trees.last_qp = slice.qp;
        }
        is_start = false;

        trees.tree_block(block)?;
        if trees.cabac.is_past_end() {
            return Err(Error::Corrupt("heic: truncated slice"));
        }
        progress.next += 1;
        if pps.wavefront && block % across == 1 {
            progress.above = Some(trees.cabac.contexts.clone());
        }
        if trees.cabac.ends() {
            break;
        }
        // The end of a tile, or of a row that starts over, is marked.
        let frame = &trees.frame;
        if let Some(&next) = frame.order.get(progress.next) {
            let next_tile = frame.tile[next] != tile;
            if (next_tile || pps.wavefront && next % across == 0) && !trees.cabac.ends() {
                return Err(Error::Corrupt("heic: missing end of a tile or row"));
            }
        }
    }
    progress.qp = trees.last_qp;
    progress.end = pps.dependent_slices.then_some(trees.cabac.contexts);
    Ok(())
}

/// The coding trees of a slice.
pub(super) struct Trees<'a> {
    pub(super) cabac: Cabac<'a>,
    pub(super) frame: &'a mut Frame,
    sps: &'a Sps,
    pub(super) pps: &'a Pps,
    slice: &'a Slice,
    /// Those of the block at hand, in rows as long as it is; otherwise zero.
    pub(super) coefficients: Box<[i32; 1024]>,
    /// Whether the left and the upper edge of the coding tree block are
    /// filtered.
    edges: [bool; 2],
    /// The QP of the last coding block, and that of the one at hand.
    last_qp: i32,
    qp: i32,
    /// What is added to the predicted QP, once it is known for the area.
    qp_delta: Option<i32>,
    /// Whether the coding block at hand keeps every sample exact.
    pub(super) lossless: bool,
}

/// A coding block while its transform tree is read.
struct Coding {
    /// Whether it is predicted in four parts.
    in_parts: bool,
    /// The direction of chroma, after what it copies from luma.
    chroma_mode: u8,
}

/// A block of a transform tree.
#[derive(Clone, Copy)]
struct Node {
    x: usize,
    y: usize,
    log2: u32,
    depth: usize,
    /// Whether it has coefficients of Cb and of Cr, or its parent has when it
    /// is too small to have chroma of its own.
    chroma: [bool; 2],
}

impl<'a> Trees<'a> {
    fn tree_block(&mut self, block: usize) -> Result<()> {
        let (column, row) = (block % self.frame.across, block / self.frame.across);
        let across_tiles = self
            .pps
            .tiles
            .as_ref()
            .is_none_or(|tiles| tiles.filter_across);
        let frame = &self.frame;
        let filtered = |other: usize| {
            (frame.slice[other] == frame.slice[block] || self.slice.filter_across)
                && (frame.tile[other] == frame.tile[block] || across_tiles)
        };
        self.edges = [
            column > 0 && filtered(block - 1),
            row > 0 && filtered(block - self.frame.across),
        ];
        if self.slice.offsets != [false; 2] {
            self.frame.offsets[block] = self.offsets(block, column, row);
        }
        self.quadtree(column << self.sps.ctb, row << self.sps.ctb, self.sps.ctb, 0)
    }

    /// The offsets to add to the samples of a coding tree block.
    fn offsets(&mut self, block: usize, column: usize, row: usize) -> [Offsets; 3] {
        let frame = &self.frame;
        let mergeable = |there: bool, back: usize| {
            let other = block.wrapping_sub(back);
            let same = there
                && frame.slice[other] == frame.slice[block]
                && frame.tile[other] == frame.tile[block];
            same.then(|| frame.offsets[other])
        };
        let (left, above) = (mergeable(column > 0, 1), mergeable(row > 0, frame.across));
        for other in [left, above].into_iter().flatten() {
            if self.cabac.bin(cabac::SAO_MERGE) {
                return other;
            }
        }
        let mut all = [Offsets::None; 3];
        let mut kind = (false, false);
        let mut direction = 0;
        for (index, offsets) in all.iter_mut().enumerate().take(self.frame.planes.len()) {
            if !self.slice.offsets[index.min(1)] {
                continue;
            }
            // Cr has the kind and direction of Cb.
            if index < 2 {
                let any = self.cabac.bin(cabac::SAO_TYPE);
                kind = (any, any && self.cabac.bypass());
            }
            if !kind.0 {
                continue;
            }
            let depth = self.frame.planes[index].depth;
            let max = (1 << (depth.min(10) - 5)) - 1;
            let mut values = [0; 4];
            for value in &mut values {
                while *value < max && self.cabac.bypass() {
                    *value += 1;
                }
            }
            *offsets = if kind.1 {
                if index < 2 {
                    direction = self.cabac.bypass_bits(2) as u8;
                }
                let [a, b, c, d] = values;
                Offsets::Edge(direction, [a, b, -c, -d])
            } else {
                for value in &mut values {
                    if *value != 0 && self.cabac.bypass() {
                        *value = -*value;
                    }
                }
                let first = self.cabac.bypass_bits(5) as u8;
                Offsets::Band(first, values)
            };
        }
        all
    }

    fn quadtree(&mut self, x: usize, y: usize, log2: u32, depth: u8) -> Result<()> {
        let size = 1 << log2;
        let fits = x + size <= self.frame.width && y + size <= self.frame.height;
        let split = log2 > self.sps.min_cb
            && (!fits || {
                let deeper = |there: (usize, usize)| {
                    self.frame.is_known((x, y), there)
                        && self.frame.depths[self.frame.cell(there.0, there.1)] > depth
                };
                let left = deeper((x.wrapping_sub(1), y));
                let above = deeper((x, y.wrapping_sub(1)));
                self.cabac
                    .bin(cabac::SPLIT_CU + usize::from(left) + usize::from(above))
            });
        if self
            .pps
            .qp_depth
            .is_some_and(|depth| log2 + depth >= self.sps.ctb)
        {
            self.qp_delta = None;
            self.qp = self.predicted_qp(x, y);
        }
        if !split {
            return self.coding_block(x, y, log2, depth);
        }
        let half = size / 2;
        for (x, y) in [(x, y), (x + half, y), (x, y + half), (x + half, y + half)] {
            if x < self.frame.width && y < self.frame.height {
                self.quadtree(x, y, log2 - 1, depth + 1)?;
            }
        }
        Ok(())
    }

    /// The mean QP of the blocks to the left of an area and above it, or the
    /// last one's where those are of another coding tree block.
    fn predicted_qp(&self, x: usize, y: usize) -> i32 {
        let mask = (1 << self.sps.ctb) - 1;
        let qp = |is_inside: bool, x: usize, y: usize| match is_inside {
            true => i32::from(self.frame.qps[self.frame.cell(x, y)]),
            false => self.last_qp,
        };
        let left = qp(x & mask != 0, x.wrapping_sub(1), y);
        let above = qp(y & mask != 0, x, y.wrapping_sub(1));
        (left + above + 1) >> 1
    }

    fn coding_block(&mut self, x: usize, y: usize, log2: u32, depth: u8) -> Result<()> {
        let size = 1 << log2;
        self.lossless = self.pps.lossless_blocks && self.cabac.bin(cabac::LOSSLESS);
        let in_parts = log2 == self.sps.min_cb && !self.cabac.bin(cabac::PART_MODE);
        let sps = self.sps;
        let raw = sps.pcm.as_ref().filter(|pcm| {
            !in_parts && (pcm.min_cb..=pcm.max_cb).contains(&log2) && self.cabac.ends()
        });
        if let Some(pcm) = raw {
            self.raw_block(x, y, size, [pcm.luma_depth, pcm.chroma_depth])?;
            self.set_modes(x, y, size, intra::DC);
            self.mark_edges(x, y, size);
        } else {
            let part = if in_parts { size / 2 } else { size };
            let parts = [(x, y), (x + part, y), (x, y + part), (x + part, y + part)];
            let parts = &parts[..if in_parts { 4 } else { 1 }];
            let mut likely = [false; 4];
            for likely in &mut likely[..parts.len()] {
                *likely = self.cabac.bin(cabac::LIKELY_MODE);
            }
            for (&(x, y), likely) in parts.iter().zip(likely) {
                let mode = self.luma_mode(x, y, likely);
                self.set_modes(x, y, part, mode);
            }
            let luma_mode = self.frame.modes[self.frame.small(x, y)];
            let mut chroma_mode = luma_mode;
            if self.sps.chroma && self.cabac.bin(cabac::CHROMA_MODE) {
                let choices = [intra::PLANAR, intra::VERTICAL, intra::HORIZONTAL, intra::DC];
                chroma_mode = match choices[self.cabac.bypass_bits(2) as usize] {
                    mode if mode == luma_mode => 34,
                    mode => mode,
                };
            }
            let coding = Coding {
                in_parts,
                chroma_mode,
            };
            let node = Node {
                x,
                y,
                log2,
                depth: 0,
                chroma: [self.sps.chroma; 2],
            };
            self.transform_tree(&coding, node, node, 0)?;
        }
        let unfiltered = raw.is_some_and(|pcm| pcm.unfiltered);
        let frame = &mut *self.frame;
        for y in (y..y + size).step_by(8) {
            let cells = frame.cell(x, y)..frame.cell(x, y) + size / 8;
            frame.depths[cells.clone()].fill(depth);
            frame.qps[cells.clone()].fill(self.qp as i8);
            frame.exact[cells].fill(self.lossless || unfiltered);
        }
        self.last_qp = self.qp;
        Ok(())
    }

    /// Samples as they are, of the given depths for luma and chroma.
    fn raw_block(&mut self, x: usize, y: usize, size: usize, depths: [u32; 2]) -> Result<()> {
        let start = self.cabac.byte_after();
        let mut bits = Bits::new(self.cabac.data().get(start..).unwrap_or_default());
        let mut read = 0;
        for (index, plane) in self.frame.planes.iter_mut().enumerate() {
            let shift = usize::from(index > 0);
            let (x, y, size) = (x >> shift, y >> shift, size >> shift);
            let depth = depths[shift];
            for y in y..y + size {
                let scale = plane.depth - depth;
                for sample in &mut plane.row_mut(y)[x..x + size] {
                    *sample = (bits.bits(depth)? << scale) as u16;
                }
            }
            read += size * size * depth as usize;
        }
        self.cabac.restart(start + read.div_ceil(8));
        Ok(())
    }

    fn set_modes(&mut self, x: usize, y: usize, size: usize, mode: u8) {
        for y in (y..y + size).step_by(4) {
            let start = self.frame.small(x, y);
            self.frame.modes[start..start + size / 4].fill(mode);
        }
    }

    /// The direction of a part, which is `likely` one that the parts to its left
    /// and above it suggest, or else one of the others.
    fn luma_mode(&mut self, x: usize, y: usize, likely: bool) -> u8 {
        let mode = |there: (usize, usize)| match self.frame.is_known((x, y), there) {
            true => self.frame.modes[self.frame.small(there.0, there.1)],
            false => intra::DC,
        };
        let left = mode((x.wrapping_sub(1), y));
        // Not from another row of coding tree blocks, so that nobody has to
        // keep its modes.
        let above = match y & ((1 << self.sps.ctb) - 1) {
            0 => intra::DC,
            _ => mode((x, y - 1)),
        };
        let mut choices = if left != above {
            let third = [intra::PLANAR, intra::DC, intra::VERTICAL]
                .into_iter()
                .find(|mode| *mode != left && *mode != above);
            [left, above, third.unwrap_or(intra::VERTICAL)]
        } else if left < 2 {
            [intra::PLANAR, intra::DC, intra::VERTICAL]
        } else {
            [left, 2 + (left + 29) % 32, 2 + (left - 2 + 1) % 32]
        };
        if likely {
            let at = match self.cabac.bypass() {
                false => 0,
                true => 1 + usize::from(self.cabac.bypass()),
            };
            return choices[at];
        }
        let mut mode = self.cabac.bypass_bits(5) as u8;
        choices.sort_unstable();
        for choice in choices {
            mode += u8::from(mode >= choice);
        }
        mode
    }

    /// `parent` is the block of twice the size, whose chroma four blocks of 4 by
    /// 4 share; this is its quarter number `quarter`.
    fn transform_tree(
        &mut self,
        coding: &Coding,
        parent: Node,
        mut node: Node,
        quarter: usize,
    ) -> Result<()> {
        let Node {
            x, y, log2, depth, ..
        } = node;
        let parted = coding.in_parts && depth == 0;
        let most = self.sps.max_depth as usize + usize::from(coding.in_parts);
        let split = if log2 <= self.sps.max_tb && log2 > self.sps.min_tb && depth < most && !parted
        {
            self.cabac.bin(cabac::SPLIT_TRANSFORM + 5 - log2 as usize)
        } else {
            log2 > self.sps.max_tb || parted
        };
        if log2 > 2 {
            for has in &mut node.chroma {
                *has = *has && self.cabac.bin(cabac::CODED_CHROMA + depth);
            }
        }
        if !split {
            return self.transform_block(coding, parent, node, quarter);
        }
        let half = 1 << (log2 - 1);
        let quarters = [(x, y), (x + half, y), (x, y + half), (x + half, y + half)];
        for (quarter, (x, y)) in quarters.into_iter().enumerate() {
            let child = Node {
                x,
                y,
                log2: log2 - 1,
                depth: depth + 1,
                chroma: node.chroma,
            };
            self.transform_tree(coding, node, child, quarter)?;
        }
        Ok(())
    }

    fn transform_block(
        &mut self,
        coding: &Coding,
        parent: Node,
        node: Node,
        quarter: usize,
    ) -> Result<()> {
        let Node { x, y, log2, .. } = node;
        let luma = self
            .cabac
            .bin(cabac::CODED_LUMA + usize::from(node.depth == 0));
        self.mark_edges(x, y, 1 << log2);
        if (luma || node.chroma != [false; 2])
            && self.pps.qp_depth.is_some()
            && self.qp_delta.is_none()
        {
            self.read_qp()?;
        }
        let mode = self.frame.modes[self.frame.small(x, y)];
        self.predict(0, x, y, log2, mode);
        if luma {
            self.residual(0, x, y, log2, mode, self.qp_of(0))?;
        }
        if !self.sps.chroma {
            return Ok(());
        }
        let block = match log2 {
            2 if quarter == 3 => parent,
            2 => return Ok(()),
            _ => node,
        };
        for (index, has) in node.chroma.into_iter().enumerate() {
            let plane = index + 1;
            let mode = coding.chroma_mode;
            self.predict(plane, block.x, block.y, block.log2, mode);
            if has {
                let (x, y) = (block.x / 2, block.y / 2);
                self.residual(plane, x, y, block.log2 - 1, mode, self.qp_of(plane))?;
            }
        }
        Ok(())
    }

    /// The difference between the QP of this area and the predicted one.
    fn read_qp(&mut self) -> Result<()> {
        let mut size = 0;
        while size < 5 && self.cabac.bin(cabac::QP_DELTA + usize::from(size > 0)) {
            size += 1;
        }
        if size == 5 {
            let mut bits = 0;
            while self.cabac.bypass() {
                size += 1 << bits;
                bits += 1;
                if bits > 7 {
                    return Err(Error::Corrupt("heic: QP out of range"));
                }
            }
            size += self.cabac.bypass_bits(bits) as i32;
        }
        let delta = if size > 0 && self.cabac.bypass() {
            -size
        } else {
            size
        };
        let below = 6 * (self.sps.luma_depth as i32 - 8);
        if !(-(26 + below / 2)..=25 + below / 2).contains(&delta) {
            return Err(Error::Corrupt("heic: QP out of range"));
        }
        self.qp_delta = Some(delta);
        self.qp = (self.qp + delta + 52 + 2 * below) % (52 + below) - below;
        Ok(())
    }

    /// The QP that scales the coefficients of a plane, counted from 0.
    fn qp_of(&self, plane: usize) -> i32 {
        let below = 6 * (self.frame.planes[plane].depth as i32 - 8);
        let qp = match plane {
            0 => self.qp,
            _ => chroma_qp((self.qp + self.slice.chroma_qp[plane - 1]).clamp(-below, 57)),
        };
        qp + below
    }

    /// Notes the left and upper edges of a block that are on the grid of 8 by 8
    /// samples, to be filtered.
    fn mark_edges(&mut self, x: usize, y: usize, size: usize) {
        if self.slice.deblocking.off {
            return;
        }
        let mask = (1 << self.sps.ctb) - 1;
        let start = self.frame.small(x, y);
        let row = self.frame.width / 4;
        if x % 8 == 0 && (x & mask != 0 || self.edges[0]) {
            for y in 0..size / 4 {
                self.frame.edges[start + y * row] |= 1;
            }
        }
        if y % 8 == 0 && (y & mask != 0 || self.edges[1]) {
            for edges in &mut self.frame.edges[start..start + size / 4] {
                *edges |= 2;
            }
        }
    }

    /// Predicts the block of a plane that covers the block of luma at `(x, y)`.
    fn predict(&mut self, plane: usize, x: usize, y: usize, log2: u32, mode: u8) {
        let size = 1 << log2;
        let frame = &mut *self.frame;
        let known = |dx: isize, dy: isize| {
            frame.is_known(
                (x, y),
                (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy)),
            )
        };
        let far = size as isize;
        let shift = usize::from(plane > 0);
        let below = match known(-1, far) {
            true => size.min(frame.height - y - size),
            false => 0,
        };
        let right = match known(far, -1) {
            true => size.min(frame.width - x - size),
            false => 0,
        };
        let above = if known(0, -1) {
            0..size + right
        } else {
            size..size + right
        };
        let around = Around {
            left: if known(-1, 0) { size + below } else { 0 } >> shift,
            corner: known(-1, -1),
            above: above.start >> shift..above.end >> shift,
        };
        let prediction = Prediction {
            mode,
            luma: plane == 0,
            strong: self.sps.strong_smoothing,
        };
        let at = (x >> shift, y >> shift);
        intra::predict(
            &mut frame.planes[plane],
            at,
            size >> shift,
            around,
            &prediction,
        );
    }

    /// The scales of the coefficients of a plane's blocks, unless they are flat.
    pub(super) fn scales(&self, plane: usize, log2: u32) -> Option<&'a [u8; 1024]> {
        let (sps, pps) = (self.sps, self.pps);
        let scaling = pps.scaling.as_ref().or(sps.scaling.as_ref());
        let scaling = scaling.filter(|_| sps.scaling.is_some())?;
        Some(&scaling.0[log2 as usize - 2][plane])
    }
}
