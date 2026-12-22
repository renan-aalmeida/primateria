//! The sequence and picture parameter sets (H.265, 7.3.2).

use primateria_core::{Error, Limits, Result};

use super::bits::Bits;

/// What holds for the whole picture.
pub(crate) struct Sps {
    pub(super) id: u32,
    /// Whether there are chroma planes, always 4:2:0.
    pub(crate) chroma: bool,
    /// Of the coded picture, before `crop`.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Samples to leave out: left, right, top, bottom.
    pub(crate) crop: [usize; 4],
    pub(crate) luma_depth: u32,
    pub(crate) chroma_depth: u32,
    pub(super) poc_bits: u32,
    pub(super) min_cb: u32,
    pub(super) ctb: u32,
    pub(super) min_tb: u32,
    pub(super) max_tb: u32,
    pub(super) max_depth: u32,
    /// The scaling lists for pictures whose PPS has none. `None` is flat.
    pub(super) scaling: Option<Box<Scaling>>,
    pub(super) sao: bool,
    pub(super) pcm: Option<Pcm>,
    pub(super) reference_sets: Vec<Vec<i32>>,
    /// The number of long-term references here, when slices name any.
    pub(super) long_term: Option<u32>,
    pub(super) temporal_mvp: bool,
    pub(super) strong_smoothing: bool,
    pub(crate) colour: Colour,
}

/// Blocks stored without coding.
pub(super) struct Pcm {
    pub(super) luma_depth: u32,
    pub(super) chroma_depth: u32,
    pub(super) min_cb: u32,
    pub(super) max_cb: u32,
    pub(super) unfiltered: bool,
}

/// What the samples mean, as the video usability information has it.
#[derive(Clone, Copy)]
pub(crate) struct Colour {
    pub(crate) full_range: bool,
    /// The transfer characteristics of ISO/IEC 23091-2; 2 is unspecified.
    pub(crate) transfer: u16,
    /// The matrix coefficients of the same standard, likewise.
    pub(crate) matrix: u16,
    /// Where a chroma sample is among its four luma samples, 0 to 5.
    pub(crate) chroma_at: u32,
}

fn unsupported(what: &'static str) -> Error {
    Error::UnsupportedFeature(what)
}

/// `profile_tier_level` for a sequence of `layers` more temporal layers.
fn skip_profile(bits: &mut Bits, layers: u32) -> Result<()> {
    bits.skip(96);
    let mut present = 0;
    for _ in 0..layers {
        present += 88 * usize::from(bits.flag()?) + 8 * usize::from(bits.flag()?);
    }
    if layers > 0 {
        bits.skip(2 * (8 - layers as usize));
    }
    bits.skip(present);
    Ok(())
}

/// A short-term reference picture set, as the distances to its pictures. A
/// still image has no use for them, but they are in the way.
pub(super) fn reference_set(
    bits: &mut Bits,
    sets: &[Vec<i32>],
    in_slice: bool,
) -> Result<Vec<i32>> {
    let mut set = Vec::new();
    if !sets.is_empty() && bits.flag()? {
        let back = if in_slice {
            bits.ue_to(sets.len() as u32 - 1)? as usize
        } else {
            0
        };
        let from = &sets[sets.len() - 1 - back];
        let minus = bits.flag()?;
        let delta = bits.ue_to(0x7fff)? as i32 + 1;
        let delta = if minus { -delta } else { delta };
        for distance in from.iter().copied().chain([0]) {
            let used = bits.flag()?;
            if (used || bits.flag()?) && distance + delta != 0 {
                set.push(distance + delta);
            }
        }
        set.sort_by_key(|distance| (*distance > 0, distance.abs()));
    } else {
        let before = bits.ue_to(16)?;
        let after = bits.ue_to(16)?;
        for (count, sign) in [(before, -1), (after, 1)] {
            let mut distance = 0;
            for _ in 0..count {
                distance += bits.ue_to(0x7fff)? as i32 + 1;
                bits.flag()?;
                set.push(sign * distance);
            }
        }
    }
    if set.len() > 16 {
        return Err(Error::Corrupt("heic: too many reference pictures"));
    }
    Ok(set)
}

impl Sps {
    pub(super) fn read(data: &[u8], limits: &Limits) -> Result<Self> {
        let mut bits = Bits::new(data);
        bits.skip(4);
        let layers = bits.bits(3)?;
        bits.skip(1);
        skip_profile(&mut bits, layers)?;
        let id = bits.ue_to(15)?;
        let chroma = match bits.ue()? {
            0 => false,
            1 => true,
            _ => return Err(unsupported("heic: 4:2:2 or 4:4:4 chroma")),
        };
        let (width, height) = (bits.ue()?, bits.ue()?);
        limits.check_dimensions(width, height)?;
        let mut crop = [0; 4];
        if bits.flag()? {
            let unit = if chroma { 2 } else { 1 };
            for side in &mut crop {
                *side = bits.ue_to(width.max(height))? as usize * unit;
            }
        }
        let (width, height) = (width as usize, height as usize);
        if crop[0] + crop[1] >= width || crop[2] + crop[3] >= height {
            return Err(Error::Corrupt("heic: nothing left of the picture"));
        }
        let luma_depth = 8 + bits.ue_to(8)?;
        let chroma_depth = 8 + bits.ue_to(8)?;
        if luma_depth.max(chroma_depth) > 12 {
            return Err(unsupported("heic: more than 12 bits per sample"));
        }
        let poc_bits = 4 + bits.ue_to(12)?;
        let each = bits.flag()?;
        for _ in 0..if each { layers + 1 } else { 1 } {
            for _ in 0..3 {
                bits.ue()?;
            }
        }
        let min_cb = 3 + bits.ue_to(3)?;
        let ctb = min_cb + bits.ue_to(3)?;
        let min_tb = 2 + bits.ue_to(3)?;
        let max_tb = min_tb + bits.ue_to(3)?;
        let size = 1 << min_cb;
        if !(4..=6).contains(&ctb)
            || min_tb >= min_cb
            || max_tb > ctb.min(5)
            || width % size != 0
            || height % size != 0
        {
            return Err(Error::Corrupt("heic: block sizes"));
        }
        bits.ue()?;
        let max_depth = bits.ue_to(ctb - min_tb)?;
        let scaling = match bits.flag()? {
            false => None,
            true if bits.flag()? => Some(Scaling::read(&mut bits)?),
            true => Some(Scaling::new(&[[List::default(); 6]; 4])),
        };
        bits.skip(1);
        let sao = bits.flag()?;
        let pcm = match bits.flag()? {
            false => None,
            true => {
                let luma_depth = 1 + bits.bits(4)?;
                let chroma_depth = 1 + bits.bits(4)?;
                let min_cb = 3 + bits.ue_to(2)?;
                Some(Pcm {
                    luma_depth,
                    chroma_depth,
                    min_cb,
                    max_cb: min_cb + bits.ue_to(2)?,
                    unfiltered: bits.flag()?,
                })
            }
        };
        if let Some(pcm) = &pcm {
            if pcm.luma_depth > luma_depth || pcm.chroma_depth > chroma_depth || pcm.max_cb > 5 {
                return Err(Error::Corrupt("heic: PCM sizes"));
            }
        }
        let mut reference_sets = Vec::new();
        for _ in 0..bits.ue_to(64)? {
            let set = reference_set(&mut bits, &reference_sets, false)?;
            reference_sets.push(set);
        }
        let long_term = match bits.flag()? {
            false => None,
            true => {
                let count = bits.ue_to(32)?;
                bits.skip(count as usize * (poc_bits as usize + 1));
                Some(count)
            }
        };
        let temporal_mvp = bits.flag()?;
        let strong_smoothing = bits.flag()?;
        let mut colour = Colour {
            full_range: false,
            transfer: 2,
            matrix: 2,
            chroma_at: 0,
        };
        if bits.flag()? {
            colour.read(&mut bits)?;
        }
        // Of the extensions, the first changes how samples are coded, the
        // next two are for more layers, and the fourth is for screens.
        if bits.flag()? {
            let extensions = bits.bits(8)?;
            if extensions & 0x80 != 0 && bits.bits(9)? != 0 || extensions & 0x10 != 0 {
                return Err(unsupported("heic: HEVC extensions"));
            }
        }
        Ok(Sps {
            id,
            chroma,
            width,
            height,
            crop,
            luma_depth,
            chroma_depth,
            poc_bits,
            min_cb,
            ctb,
            min_tb,
            max_tb,
            max_depth,
            scaling,
            sao,
            pcm,
            reference_sets,
            long_term,
            temporal_mvp,
            strong_smoothing,
            colour,
        })
    }
}

impl Colour {
    /// `vui_parameters`, to its end.
    fn read(&mut self, bits: &mut Bits) -> Result<()> {
        if bits.flag()? && bits.bits(8)? == 255 {
            bits.skip(32);
        }
        if bits.flag()? {
            bits.skip(1);
        }
        if bits.flag()? {
            bits.skip(3);
            self.full_range = bits.flag()?;
            if bits.flag()? {
                bits.skip(8);
                self.transfer = bits.bits(8)? as u16;
                self.matrix = bits.bits(8)? as u16;
            }
        }
        if bits.flag()? {
            self.chroma_at = bits.ue_to(5)?;
            bits.ue_to(5)?;
        }
        bits.skip(3);
        if bits.flag()? {
            for _ in 0..4 {
                bits.ue()?;
            }
        }
        if bits.flag()? {
            bits.skip(64);
            if bits.flag()? {
                bits.ue()?;
            }
            if bits.flag()? {
                return Err(unsupported("heic: HEVC decoder timing"));
            }
        }
        if bits.flag()? {
            bits.skip(3);
            for _ in 0..5 {
                bits.ue()?;
            }
        }
        Ok(())
    }
}

/// What holds for the slices that name it.
pub(super) struct Pps {
    pub(super) id: u32,
    pub(super) sps: u32,
    pub(super) dependent_slices: bool,
    pub(super) output_flag: bool,
    pub(super) extra_bits: u32,
    pub(super) sign_hiding: bool,
    pub(super) qp: i32,
    pub(super) transform_skip: bool,
    /// How many times smaller than a coding tree block an area with a QP of
    /// its own is, as a power of 2. `None` has one QP for the slice.
    pub(super) qp_depth: Option<u32>,
    /// Added to the QP of Cb and of Cr.
    pub(super) chroma_qp: [i32; 2],
    pub(super) slice_chroma_qp: bool,
    pub(super) lossless_blocks: bool,
    pub(super) wavefront: bool,
    pub(super) tiles: Option<Tiles>,
    pub(super) filter_across_slices: bool,
    pub(super) deblocking_override: bool,
    pub(super) deblocking: Deblocking,
    pub(super) scaling: Option<Box<Scaling>>,
    pub(super) header_extension: bool,
}

/// How strong the deblocking filter is.
#[derive(Clone, Copy)]
pub(super) struct Deblocking {
    pub(super) off: bool,
    pub(super) beta: i32,
    pub(super) tc: i32,
}

impl Deblocking {
    pub(super) fn read(bits: &mut Bits) -> Result<Self> {
        let off = bits.flag()?;
        let mut offset = || -> Result<i32> {
            match off {
                true => Ok(0),
                false => Ok(2 * bits.se(-6, 6)?),
            }
        };
        Ok(Deblocking {
            off,
            beta: offset()?,
            tc: offset()?,
        })
    }
}

pub(super) struct Tiles {
    columns: u32,
    rows: u32,
    /// The widths and heights but for the last ones. `None` is all the same.
    sizes: Option<(Vec<u32>, Vec<u32>)>,
    pub(super) filter_across: bool,
}

impl Tiles {
    fn read(bits: &mut Bits) -> Result<Self> {
        let columns = 1 + bits.ue_to(255)?;
        let rows = 1 + bits.ue_to(255)?;
        let mut sizes = None;
        if !bits.flag()? {
            let mut list = |count| (1..count).map(|_| Ok(1 + bits.ue_to(0xffff)?)).collect();
            let widths: Result<_> = list(columns);
            sizes = Some((widths?, list(rows)?));
        }
        Ok(Tiles {
            columns,
            rows,
            sizes,
            filter_across: bits.flag()?,
        })
    }

    /// Where the columns and rows of tiles start and the last ones end, in a
    /// picture of so many blocks.
    pub(super) fn bounds(&self, across: usize, down: usize) -> Result<[Vec<usize>; 2]> {
        let bounds = |count: u32, sizes: Option<&Vec<u32>>, total: usize| {
            let count = count as usize;
            let mut bounds = vec![0];
            match sizes {
                Some(sizes) => bounds.extend(sizes.iter().scan(0, |at, size| {
                    *at += *size as usize;
                    Some(*at)
                })),
                None => bounds.extend((1..count).map(|i| i * total / count)),
            }
            bounds.push(total);
            match bounds.windows(2).all(|pair| pair[0] < pair[1]) {
                true => Ok(bounds),
                false => Err(Error::Corrupt("heic: tile sizes")),
            }
        };
        let sizes = self.sizes.as_ref();
        Ok([
            bounds(self.columns, sizes.map(|sizes| &sizes.0), across)?,
            bounds(self.rows, sizes.map(|sizes| &sizes.1), down)?,
        ])
    }
}

impl Pps {
    pub(super) fn read(data: &[u8]) -> Result<Self> {
        let mut bits = Bits::new(data);
        let id = bits.ue_to(63)?;
        let sps = bits.ue_to(15)?;
        let dependent_slices = bits.flag()?;
        let output_flag = bits.flag()?;
        let extra_bits = bits.bits(3)?;
        let sign_hiding = bits.flag()?;
        bits.skip(1);
        bits.ue()?;
        bits.ue()?;
        let qp = 26 + bits.se(-50, 25)?;
        bits.skip(1);
        let transform_skip = bits.flag()?;
        let qp_depth = match bits.flag()? {
            true => Some(bits.ue_to(3)?),
            false => None,
        };
        let chroma_qp = [bits.se(-12, 12)?, bits.se(-12, 12)?];
        let slice_chroma_qp = bits.flag()?;
        bits.skip(2);
        let lossless_blocks = bits.flag()?;
        let has_tiles = bits.flag()?;
        let wavefront = bits.flag()?;
        if has_tiles && wavefront {
            // No profile that photos use allows this.
            return Err(Error::UnsupportedFeature("heic: tiles with wavefronts"));
        }
        let tiles = match has_tiles {
            true => Some(Tiles::read(&mut bits)?),
            false => None,
        };
        let filter_across_slices = bits.flag()?;
        let mut deblocking_override = false;
        let mut deblocking = Deblocking {
            off: false,
            beta: 0,
            tc: 0,
        };
        if bits.flag()? {
            deblocking_override = bits.flag()?;
            deblocking = Deblocking::read(&mut bits)?;
        }
        let scaling = match bits.flag()? {
            true => Some(Scaling::read(&mut bits)?),
            false => None,
        };
        bits.skip(1);
        bits.ue()?;
        let header_extension = bits.flag()?;
        if bits.flag()? {
            let extensions = bits.bits(8)?;
            if extensions & 0x90 != 0 {
                return Err(unsupported("heic: HEVC extensions"));
            }
        }
        Ok(Pps {
            id,
            sps,
            dependent_slices,
            output_flag,
            extra_bits,
            sign_hiding,
            qp,
            transform_skip,
            qp_depth,
            chroma_qp,
            slice_chroma_qp,
            lossless_blocks,
            wavefront,
            tiles,
            filter_across_slices,
            deblocking_override,
            deblocking,
            scaling,
            header_extension,
        })
    }
}

/// How much each coefficient is scaled, over 16: by the block's size as a
/// power of 2 from 4 up, and by plane, in rows.
pub(super) struct Scaling(pub(super) [[[u8; 1024]; 3]; 4]);

/// A scaling list: the scale of the first coefficient, and those of all in
/// the order of the diagonal scan. `None` is the default list.
type List = Option<(u8, [u8; 64])>;

/// The default list of blocks predicted within the picture, for 8 by 8 and up.
const INTRA: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20,
    21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];

impl Scaling {
    /// `scaling_list_data`. The lists for blocks predicted from other
    /// pictures, the last three of each size, are read past.
    fn read(bits: &mut Bits) -> Result<Box<Self>> {
        let mut lists = [[List::default(); 6]; 4];
        for (size, lists) in lists.iter_mut().enumerate() {
            let step = if size == 3 { 3 } else { 1 };
            for matrix in (0..6).step_by(step) {
                if !bits.flag()? {
                    let back = bits.ue_to((matrix / step) as u32)? as usize * step;
                    if back > 0 {
                        lists[matrix] = lists[matrix - back];
                    }
                    continue;
                }
                let mut next = 8;
                let mut first = None;
                if size > 1 {
                    next += bits.se(-7, 247)?;
                    first = Some(next as u8);
                }
                let mut list = [0; 64];
                for scale in &mut list[..if size == 0 { 16 } else { 64 }] {
                    next = (next + bits.se(-128, 127)?).rem_euclid(256);
                    *scale = next as u8;
                }
                lists[matrix] = Some((first.unwrap_or(list[0]), list));
            }
        }
        Ok(Self::new(&lists))
    }

    fn new(lists: &[[List; 6]; 4]) -> Box<Self> {
        let mut scaling = Box::new(Scaling([[[16; 1024]; 3]; 4]));
        for (size, lists) in lists.iter().enumerate() {
            let (side, coded) = (4 << size, if size == 0 { 4 } else { 8 });
            for (list, scales) in lists.iter().zip(&mut scaling.0[size]) {
                let (first, list) = match list {
                    Some(list) => *list,
                    None if size == 0 => (16, [16; 64]),
                    None => (16, INTRA),
                };
                for (scale, (x, y)) in list.iter().zip(super::scan::diagonal(coded)) {
                    let times = side / coded;
                    for row in 0..times {
                        let at = (y * times + row) * side + x * times;
                        scales[at..at + times].fill(*scale);
                    }
                }
                scales[0] = first;
            }
        }
        scaling
    }
}
