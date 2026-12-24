//! The headers of a sequence and of a frame (AV1, 5.5 and 5.9), as far as a
//! picture needs them that is predicted from no other.

use primateria_core::{Error, Limits, Result};

use super::bits::Bits;

/// How samples become colours: the numbers of ISO/IEC 23091-2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Colour {
    pub(crate) transfer: u16,
    pub(crate) matrix: u16,
    pub(crate) full_range: bool,
    /// Whether chroma of half the size is at the first of two samples of luma
    /// downwards too, and not between them.
    pub(crate) chroma_at_corner: bool,
}

/// What all frames share.
pub(super) struct Sequence {
    /// Neither the sequence nor the frames say what a still picture need not.
    is_reduced: bool,
    /// The clock of a decoder that keeps time: how many bits two times take,
    /// and whether each frame has one.
    timing: Option<Timing>,
    /// Bits of the width and the height of a frame, and their values.
    size_bits: [u32; 2],
    size: [usize; 2],
    /// Bits of the number of a frame.
    id_bits: u32,
    order_bits: u32,
    /// Whether tools for screen content are used, and whether vectors are
    /// whole samples, unless each frame says so.
    screen_content: Option<bool>,
    whole_vectors: Option<bool>,
    /// Superblocks are 128 samples wide, not 64.
    pub(super) big_blocks: bool,
    pub(super) filter_intra: bool,
    pub(super) edge_filter: bool,
    has_upscaling: bool,
    has_cdef: bool,
    has_restoration: bool,
    has_grain: bool,
    separate_chroma_q: bool,
    pub(super) depth: u32,
    /// 1, or 3 with chroma.
    pub(super) planes: usize,
    /// Whether chroma has half the width and half the height of luma.
    pub(super) halved: [usize; 2],
    pub(super) colour: Colour,
}

struct Timing {
    removal_bits: u32,
    presentation_bits: u32,
    each_frame: bool,
    /// For each operating point that has a model: its layers.
    points: Vec<u32>,
}

impl Sequence {
    pub(super) fn read(data: &[u8]) -> Result<Self> {
        let bits = &mut Bits::new(data);
        let profile = bits.bits(3)?;
        if profile > 2 {
            return Err(Error::UnsupportedFeature("avif: this AV1 profile"));
        }
        bits.flag()?;
        let is_reduced = bits.flag()?;
        let mut timing = None;
        if is_reduced {
            bits.bits(5)?;
        } else {
            timing = operating_points(bits)?;
        }
        let size_bits = [bits.bits(4)? + 1, bits.bits(4)? + 1];
        let size = [bits.size(size_bits[0])? + 1, bits.size(size_bits[1])? + 1];
        let mut id_bits = 0;
        if !is_reduced && bits.flag()? {
            id_bits = bits.bits(4)? + bits.bits(3)? + 3;
        }
        let big_blocks = bits.flag()?;
        let filter_intra = bits.flag()?;
        let edge_filter = bits.flag()?;
        let mut order_bits = 0;
        let mut screen_content = None;
        let mut whole_vectors = None;
        if !is_reduced {
            // Tools of prediction from other frames.
            bits.bits(4)?;
            let has_order = bits.flag()?;
            if has_order {
                bits.bits(2)?;
            }
            if !bits.flag()? {
                screen_content = Some(bits.flag()?);
            }
            if screen_content != Some(false) && !bits.flag()? {
                whole_vectors = Some(bits.flag()?);
            }
            if has_order {
                order_bits = bits.bits(3)? + 1;
            }
        }
        let has_upscaling = bits.flag()?;
        let has_cdef = bits.flag()?;
        let has_restoration = bits.flag()?;

        let depth = match (bits.flag()?, profile) {
            (false, _) => 8,
            (true, 2) if bits.flag()? => 12,
            (true, _) => 10,
        };
        let is_grey = profile != 1 && bits.flag()?;
        let mut colour = Colour {
            transfer: 2,
            matrix: 2,
            full_range: true,
            chroma_at_corner: false,
        };
        let mut primaries = 2;
        if bits.flag()? {
            primaries = bits.bits(8)?;
            colour.transfer = bits.bits(8)? as u16;
            colour.matrix = bits.bits(8)? as u16;
        }
        let mut halved = [1, 1];
        let mut separate_chroma_q = false;
        if is_grey {
            colour.full_range = bits.flag()?;
        } else {
            // sRGB, which has no other choices.
            if (primaries, colour.transfer, colour.matrix) == (1, 13, 0) {
                halved = [0, 0];
            } else {
                colour.full_range = bits.flag()?;
                halved = match (profile, depth) {
                    (0, _) => [1, 1],
                    (1, _) => [0, 0],
                    (_, 12) if bits.flag()? => [1, bits.size(1)?],
                    (_, 12) => [0, 0],
                    _ => [1, 0],
                };
                if halved == [1, 1] {
                    colour.chroma_at_corner = bits.bits(2)? == 2;
                }
            }
            separate_chroma_q = bits.flag()?;
        }
        let has_grain = bits.flag()?;
        Ok(Sequence {
            is_reduced,
            timing,
            size_bits,
            size,
            id_bits,
            order_bits,
            screen_content,
            whole_vectors,
            big_blocks,
            filter_intra,
            edge_filter,
            has_upscaling,
            has_cdef,
            has_restoration,
            has_grain,
            separate_chroma_q,
            depth,
            planes: if is_grey { 1 } else { 3 },
            halved,
            colour,
        })
    }

    /// Whether a plane has half the width and half the height of luma.
    pub(super) fn halved_in(&self, plane: usize) -> [usize; 2] {
        match plane {
            0 => [0, 0],
            _ => self.halved,
        }
    }

    /// The power of 2 of the side of a superblock, in units of 4 samples.
    pub(super) fn block_shift(&self) -> usize {
        4 + usize::from(self.big_blocks)
    }
}

/// When to decode and to show frames, and which layers there are.
fn operating_points(bits: &mut Bits) -> Result<Option<Timing>> {
    let mut timing = None;
    let mut delay_bits = 0;
    if bits.flag()? {
        bits.bits(32)?;
        bits.bits(32)?;
        let is_even = bits.flag()?;
        if is_even {
            // How long a frame lasts, as an Exp-Golomb number.
            let mut zeros = 0;
            while !bits.flag()? {
                zeros += 1;
                if zeros == 32 {
                    return Err(Error::Corrupt("avif: number too large"));
                }
            }
            bits.bits(zeros)?;
        }
        if bits.flag()? {
            delay_bits = bits.bits(5)? + 1;
            bits.bits(32)?;
            timing = Some(Timing {
                removal_bits: bits.bits(5)? + 1,
                presentation_bits: bits.bits(5)? + 1,
                each_frame: !is_even,
                points: Vec::new(),
            });
        }
    }
    let has_delay = bits.flag()?;
    for point in 0..=bits.bits(5)? {
        let layers = bits.bits(12)?;
        // The first one has all there is.
        if point == 0 && (layers >> 8).count_ones() > 1 {
            return Err(LAYERS);
        }
        if bits.bits(5)? > 7 {
            bits.flag()?;
        }
        if let Some(timing) = &mut timing {
            if bits.flag()? {
                bits.bits(delay_bits)?;
                bits.bits(delay_bits)?;
                bits.flag()?;
                timing.points.push(layers);
            }
        }
        if has_delay && bits.flag()? {
            bits.bits(4)?;
        }
    }
    Ok(timing)
}

/// Several frames make up the picture.
pub(super) const LAYERS: Error = Error::UnsupportedFeature("avif: an image in layers");

/// The strengths of the filter of edges along directions.
#[derive(Default)]
pub(super) struct Cdef {
    pub(super) damping: u32,
    /// Bits that choose one of the strengths.
    pub(super) bits: u32,
    /// Of luma and of chroma: along the direction and across it.
    pub(super) strengths: [[(i32, i32); 2]; 8],
}

/// Which filter restores a plane.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Restoration {
    None,
    Wiener,
    SelfGuided,
    /// Each unit says which.
    Any,
}

/// What a segment changes.
pub(super) const ALTERED_Q: usize = 0;
pub(super) const ALTERED_FILTER: usize = 1;
const REFERENCE: usize = 5;
pub(super) const SKIP: usize = 6;

/// How film grain is made and added.
#[derive(Clone, Default)]
pub(super) struct Grain {
    pub(super) seed: u16,
    /// Of each plane: how strong it is at which brightness.
    pub(super) points: [Vec<(u8, u8)>; 3],
    pub(super) chroma_from_luma: bool,
    pub(super) scaling_shift: u32,
    pub(super) lag: usize,
    pub(super) coefficients: [Vec<i32>; 3],
    pub(super) coefficient_shift: u32,
    pub(super) scale_shift: u32,
    /// Of Cb and Cr: the weight of chroma, that of luma, and what is added.
    pub(super) mixes: [[i32; 3]; 2],
    pub(super) overlaps: bool,
    pub(super) stays_in_range: bool,
}

pub(super) struct Header {
    /// In samples of luma. The width is that before upscaling.
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) upscaled: usize,
    /// How many eighths wider the picture becomes; 8 if it does not.
    pub(super) denominator: usize,
    pub(super) adapts: bool,
    pub(super) screen_content: bool,
    /// Whether blocks can be copied from the same frame.
    pub(super) copies: bool,
    /// Where tiles start, in units of 4 samples, and the end of the last.
    pub(super) columns: Vec<usize>,
    pub(super) rows: Vec<usize>,
    /// Bits of the number of a tile, and bytes of its size.
    pub(super) tile_bits: u32,
    pub(super) tile_size_len: usize,
    pub(super) q: i32,
    /// Of each plane: what is added for the first coefficient and the others.
    pub(super) q_offsets: [[i32; 2]; 3],
    /// The level of the matrices, if they are used.
    pub(super) matrices: Option<[usize; 3]>,
    pub(super) segments: Option<[[Option<i32>; 8]; 8]>,
    /// The segment of a block comes before whether it is skipped.
    pub(super) segment_first: bool,
    pub(super) last_segment: usize,
    /// How far changes of the quantizer are shifted, and those of the loop
    /// filter, which are one for all or several.
    pub(super) delta_q: Option<u32>,
    pub(super) delta_filter: Option<(u32, bool)>,
    /// Of each segment.
    pub(super) lossless: [bool; 8],
    /// For edges of luma that are upright and level, Cb and Cr.
    pub(super) filter_levels: [i32; 4],
    pub(super) sharpness: i32,
    /// What the loop filter adds to blocks that are predicted within the frame.
    pub(super) filter_offset: i32,
    pub(super) cdef: Option<Cdef>,
    pub(super) restoration: [Restoration; 3],
    /// The side of the units that are restored, as a power of 2, for luma and
    /// for chroma.
    pub(super) unit_shifts: [u32; 2],
    /// Blocks say which size their transforms have.
    pub(super) chooses_transform: bool,
    pub(super) few_transforms: bool,
    pub(super) grain: Option<Grain>,
}

impl Header {
    /// Reads the header of a frame that `layer` holds: its temporal and its
    /// spatial layer.
    pub(super) fn read(
        bits: &mut Bits,
        sequence: &Sequence,
        layer: [u32; 2],
        limits: &Limits,
    ) -> Result<Self> {
        let mut is_key = true;
        let mut resilient = true;
        if !sequence.is_reduced {
            if bits.flag()? {
                return Err(LAYERS);
            }
            let kind = bits.bits(2)?;
            if kind != 0 && kind != 2 {
                return Err(Error::Corrupt("avif: a frame that needs others"));
            }
            is_key = kind == 0;
            // It would be shown later.
            if !bits.flag()? {
                return Err(LAYERS);
            }
            if let Some(timing) = sequence.timing.as_ref().filter(|timing| timing.each_frame) {
                bits.bits(timing.presentation_bits)?;
            }
            resilient = is_key || bits.flag()?;
        }
        let adapts = !bits.flag()?;
        let screen_content = match sequence.screen_content {
            Some(value) => value,
            None => bits.flag()?,
        };
        if screen_content && sequence.whole_vectors.is_none() {
            bits.flag()?;
        }
        bits.bits(sequence.id_bits)?;
        let has_size = !sequence.is_reduced && bits.flag()?;
        bits.bits(sequence.order_bits)?;
        if let Some(timing) = &sequence.timing {
            if bits.flag()? {
                for layers in &timing.points {
                    let is_in = layers >> layer[0] & layers >> (layer[1] + 8) & 1 == 1;
                    if *layers == 0 || is_in {
                        bits.bits(timing.removal_bits)?;
                    }
                }
            }
        }
        if !is_key && bits.bits(8)? != 0xff && resilient {
            for _ in 0..8 {
                bits.bits(sequence.order_bits)?;
            }
        }

        let mut size = sequence.size;
        if has_size {
            for (size, count) in size.iter_mut().zip(sequence.size_bits) {
                *size = bits.size(count)? + 1;
            }
        }
        let [upscaled, height] = size;
        limits.check_dimensions(upscaled as u32, height as u32)?;
        let mut denominator = 8;
        if sequence.has_upscaling && bits.flag()? {
            denominator = bits.size(3)? + 9;
        }
        // The least width is not in the specification, but dav1d has it.
        let width = ((upscaled * 8 + denominator / 2) / denominator).max(upscaled.min(16));
        if denominator > 8 && width == upscaled {
            // Decoders do not agree on what else the header has then.
            return Err(Error::UnsupportedFeature(
                "avif: a tiny image to be upscaled",
            ));
        }
        // The size to show it at, which other decoders do not heed either.
        if bits.flag()? {
            bits.bits(32)?;
        }
        let copies = screen_content && upscaled == width && bits.flag()?;
        if !sequence.is_reduced && adapts {
            bits.flag()?;
        }

        let mut header = Header {
            width,
            height,
            upscaled,
            denominator,
            adapts,
            screen_content,
            copies,
            columns: Vec::new(),
            rows: Vec::new(),
            tile_bits: 0,
            tile_size_len: 0,
            q: 0,
            q_offsets: [[0; 2]; 3],
            matrices: None,
            segments: None,
            segment_first: false,
            last_segment: 0,
            delta_q: None,
            delta_filter: None,
            lossless: [false; 8],
            filter_levels: [0; 4],
            sharpness: 0,
            filter_offset: 1,
            cdef: None,
            restoration: [Restoration::None; 3],
            unit_shifts: [0; 2],
            chooses_transform: false,
            few_transforms: false,
            grain: None,
        };
        header.read_tiles(bits, sequence)?;
        header.read_quantizer(bits, sequence)?;
        header.read_segments(bits)?;
        if header.q > 0 && bits.flag()? {
            header.delta_q = Some(bits.bits(2)?);
            if !copies && bits.flag()? {
                header.delta_filter = Some((bits.bits(2)?, bits.flag()?));
            }
        }
        let has_no_offsets = header.q_offsets == [[0; 2]; 3];
        header.lossless = std::array::from_fn(|segment| {
            header.q_of_segment(segment, header.q) == 0 && has_no_offsets
        });
        let is_lossless = header.is_lossless();
        if !is_lossless && !copies {
            header.read_loop_filter(bits, sequence)?;
            if sequence.has_cdef {
                header.cdef = Some(read_cdef(bits, sequence)?);
            }
        }
        if (!is_lossless || upscaled != width) && !copies && sequence.has_restoration {
            header.read_restoration(bits, sequence)?;
        }
        header.chooses_transform = !is_lossless && bits.flag()?;
        header.few_transforms = bits.flag()?;
        if sequence.has_grain && bits.flag()? {
            header.grain = Some(read_grain(bits, sequence)?);
        }
        Ok(header)
    }

    /// The size in units of 4 samples, always even.
    pub(super) fn units(&self) -> [usize; 2] {
        [self.width, self.height].map(|side| side.div_ceil(8) * 2)
    }

    /// Whether every segment is.
    pub(super) fn is_lossless(&self) -> bool {
        self.lossless == [true; 8]
    }

    pub(super) fn feature(&self, segment: usize, feature: usize) -> Option<i32> {
        self.segments.as_ref()?[segment][feature]
    }

    /// The quantizer in a segment where it is `q` elsewhere.
    pub(super) fn q_of_segment(&self, segment: usize, q: i32) -> i32 {
        match self.feature(segment, ALTERED_Q) {
            Some(change) => (q + change).clamp(0, 255),
            None => q,
        }
    }

    fn read_tiles(&mut self, bits: &mut Bits, sequence: &Sequence) -> Result<()> {
        let shift = sequence.block_shift();
        let units = self.units();
        let [across, down] = units.map(|units| units.div_ceil(1 << shift));
        let widest = 1024 >> shift;
        let largest = (1024 * 576) >> (2 * shift);
        let log2 = |count: usize| count.next_power_of_two().ilog2();
        let min_columns = log2(across.div_ceil(widest));
        let min_tiles = min_columns.max(log2((across * down).div_ceil(largest)));
        if bits.flag()? {
            // All as large as the first.
            let mut even = |count: usize, least: u32| -> Result<_> {
                let mut log = least;
                while log < log2(count.min(64)) && bits.flag()? {
                    log += 1;
                }
                let step = count.div_ceil(1 << log);
                Ok((log, (0..count).step_by(step).collect()))
            };
            let (columns_log, columns) = even(across, min_columns)?;
            let (rows_log, rows) = even(down, min_tiles.saturating_sub(columns_log))?;
            self.tile_bits = columns_log + rows_log;
            (self.columns, self.rows) = (columns, rows);
        } else {
            let mut each = |count: usize, most: usize| -> Result<_> {
                let mut starts = Vec::new();
                let mut largest = 0;
                let mut start = 0;
                while start < count {
                    starts.push(start);
                    let size = bits.below(most.min(count - start))? + 1;
                    largest = largest.max(size);
                    start += size;
                }
                match starts.len() {
                    ..=64 => Ok((starts, largest)),
                    _ => Err(Error::Corrupt("avif: too many tiles")),
                }
            };
            let (columns, widest) = each(across, widest)?;
            let area = match min_tiles {
                0 => across * down,
                _ => (across * down) >> (min_tiles + 1),
            };
            let (rows, _) = each(down, (area / widest).max(1))?;
            self.tile_bits = log2(columns.len()) + log2(rows.len());
            (self.columns, self.rows) = (columns, rows);
        }
        for (starts, end) in [&mut self.columns, &mut self.rows].into_iter().zip(units) {
            starts.iter_mut().for_each(|start| *start <<= shift);
            starts.push(end);
        }
        if self.tile_bits > 0 {
            // The tile that later frames learn from.
            bits.bits(self.tile_bits)?;
            self.tile_size_len = bits.size(2)? + 1;
        }
        Ok(())
    }

    fn read_quantizer(&mut self, bits: &mut Bits, sequence: &Sequence) -> Result<()> {
        self.q = bits.bits(8)? as i32;
        let offset = |bits: &mut Bits| match bits.flag()? {
            true => bits.signed(7),
            false => Ok(0),
        };
        self.q_offsets[0][0] = offset(bits)?;
        if sequence.planes > 1 {
            let is_split = sequence.separate_chroma_q && bits.flag()?;
            self.q_offsets[1] = [offset(bits)?, offset(bits)?];
            self.q_offsets[2] = match is_split {
                true => [offset(bits)?, offset(bits)?],
                false => self.q_offsets[1],
            };
        }
        if bits.flag()? {
            let [luma, cb] = [bits.size(4)?, bits.size(4)?];
            let cr = match sequence.separate_chroma_q {
                true => bits.size(4)?,
                false => cb,
            };
            self.matrices = Some([luma, cb, cr]);
        }
        Ok(())
    }

    fn read_segments(&mut self, bits: &mut Bits) -> Result<()> {
        /// Bits of each feature, without a sign, and the largest value.
        const FEATURES: [(u32, i32); 8] = [
            (8, 255),
            (6, 63),
            (6, 63),
            (6, 63),
            (6, 63),
            (3, 7),
            (0, 0),
            (0, 0),
        ];
        if !bits.flag()? {
            return Ok(());
        }
        let mut segments = [[None; 8]; 8];
        for (id, segment) in segments.iter_mut().enumerate() {
            for (kind, (feature, (count, max))) in segment.iter_mut().zip(FEATURES).enumerate() {
                if !bits.flag()? {
                    continue;
                }
                let value = match kind < REFERENCE {
                    true => bits.signed(count + 1)?,
                    false => bits.bits(count)? as i32,
                };
                *feature = Some(value.clamp(-max, max));
                self.last_segment = id;
                self.segment_first |= kind >= REFERENCE;
            }
        }
        self.segments = Some(segments);
        Ok(())
    }

    fn read_loop_filter(&mut self, bits: &mut Bits, sequence: &Sequence) -> Result<()> {
        let count = match sequence.planes {
            1 => 2,
            _ => 4,
        };
        for at in 0..count {
            if at < 2 || self.filter_levels[..2] != [0; 2] {
                self.filter_levels[at] = bits.bits(6)? as i32;
            }
        }
        self.sharpness = bits.bits(3)? as i32;
        if !bits.flag()? {
            self.filter_offset = 0;
        } else if bits.flag()? {
            // The first is for blocks predicted within the frame, the others
            // for kinds of blocks that it does not have.
            for at in 0..10 {
                if bits.flag()? {
                    let offset = bits.signed(7)?;
                    if at == 0 {
                        self.filter_offset = offset;
                    }
                }
            }
        }
        Ok(())
    }

    fn read_restoration(&mut self, bits: &mut Bits, sequence: &Sequence) -> Result<()> {
        for plane in &mut self.restoration[..sequence.planes] {
            *plane = match bits.bits(2)? {
                0 => Restoration::None,
                1 => Restoration::Any,
                2 => Restoration::Wiener,
                _ => Restoration::SelfGuided,
            };
        }
        let [_, chroma @ ..] = self.restoration;
        if self.restoration == [Restoration::None; 3] {
            return Ok(());
        }
        let mut shift = 6;
        if sequence.big_blocks || bits.flag()? {
            shift += 1 + bits.bits(1)?;
        }
        self.unit_shifts = [shift; 2];
        if sequence.halved == [1, 1] && chroma != [Restoration::None; 2] {
            self.unit_shifts[1] -= bits.bits(1)?;
        }
        Ok(())
    }
}

fn read_cdef(bits: &mut Bits, sequence: &Sequence) -> Result<Cdef> {
    let mut cdef = Cdef {
        damping: bits.bits(2)? + 3,
        bits: bits.bits(2)?,
        ..Cdef::default()
    };
    for planes in &mut cdef.strengths[..1 << cdef.bits] {
        for strength in &mut planes[..sequence.planes.min(2)] {
            let along = bits.bits(4)? as i32;
            let across = bits.bits(2)? as i32;
            *strength = (along, across + i32::from(across == 3));
        }
    }
    Ok(cdef)
}

fn read_grain(bits: &mut Bits, sequence: &Sequence) -> Result<Grain> {
    let mut grain = Grain {
        seed: bits.bits(16)? as u16,
        ..Grain::default()
    };
    let points = |bits: &mut Bits, most: u32| -> Result<Vec<(u8, u8)>> {
        let count = bits.bits(4)?;
        let points: Result<Vec<_>> = (0..count)
            .map(|_| Ok((bits.bits(8)? as u8, bits.bits(8)? as u8)))
            .collect();
        let points = points?;
        let is_rising = points.windows(2).all(|pair| pair[0].0 < pair[1].0);
        if count > most || !is_rising {
            return Err(Error::Corrupt("avif: bad film grain"));
        }
        Ok(points)
    };
    grain.points[0] = points(bits, 14)?;
    let has_chroma = sequence.planes > 1;
    grain.chroma_from_luma = has_chroma && bits.flag()?;
    let is_left_out = sequence.halved == [1, 1] && grain.points[0].is_empty();
    if has_chroma && !grain.chroma_from_luma && !is_left_out {
        grain.points[1] = points(bits, 10)?;
        grain.points[2] = points(bits, 10)?;
    }
    grain.scaling_shift = bits.bits(2)? + 8;
    grain.lag = bits.size(2)?;
    let count = 2 * grain.lag * (grain.lag + 1);
    let has_luma = !grain.points[0].is_empty();
    for plane in 0..3 {
        let (is_used, count) = match plane {
            0 => (has_luma, count),
            _ => {
                let is_used = grain.chroma_from_luma || !grain.points[plane].is_empty();
                (is_used, count + usize::from(has_luma))
            }
        };
        if is_used {
            let all: Result<_> = (0..count).map(|_| Ok(bits.bits(8)? as i32 - 128)).collect();
            grain.coefficients[plane] = all?;
        }
    }
    grain.coefficient_shift = bits.bits(2)? + 6;
    grain.scale_shift = bits.bits(2)?;
    for (points, mix) in grain.points[1..].iter().zip(&mut grain.mixes) {
        if !points.is_empty() {
            let [chroma, luma] = [bits.bits(8)? as i32 - 128, bits.bits(8)? as i32 - 128];
            *mix = [chroma, luma, bits.bits(9)? as i32 - 256];
        }
    }
    grain.overlaps = bits.flag()?;
    grain.stays_in_range = bits.flag()?;
    Ok(grain)
}
