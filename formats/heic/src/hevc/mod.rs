//! A still picture of HEVC (ITU-T H.265): what a decoder needs when no block is
//! predicted from another picture.

mod bits;
mod cabac;
mod filter;
mod intra;
mod params;
mod picture;
mod residual;
mod scan;
mod slice;
mod transform;

use primateria_core::{Error, Limits, Result};

pub(crate) use params::Colour;
pub(crate) use picture::Plane;

use params::{Pps, Sps};
use picture::{Frame, Offsets};
use slice::{Header, Progress, Slice};

/// A decoded picture.
pub(crate) struct Picture {
    /// Luma, and Cb and Cr of half its width and height if there are.
    pub(crate) planes: Vec<Plane>,
    /// Samples of luma to leave out: left, right, top, bottom.
    pub(crate) crop: [usize; 4],
    pub(crate) colour: Colour,
}

/// A picture on its way.
struct Decoding<'a> {
    sps: &'a Sps,
    pps: &'a Pps,
    frame: Frame,
    slices: Vec<Slice>,
    progress: Progress,
}

/// The first picture that the NAL units hold.
pub(crate) fn decode<'a>(
    units: impl Iterator<Item = &'a [u8]> + Clone,
    limits: &Limits,
) -> Result<Picture> {
    let of_kind = |kinds: std::ops::RangeInclusive<u8>| {
        // Units of another layer are for a decoder that knows what it is.
        units.clone().filter(move |unit| {
            unit.len() > 2
                && kinds.contains(&(unit[0] >> 1 & 63))
                && unit[0] & 1 == 0
                && unit[1] >> 3 == 0
        })
    };
    let all_sps: Result<Vec<_>> = of_kind(33..=33)
        .map(|unit| Sps::read(&bits::payload(unit), limits))
        .collect();
    let all_pps: Result<Vec<_>> = of_kind(34..=34)
        .map(|unit| Pps::read(&bits::payload(unit)))
        .collect();
    let (all_sps, all_pps) = (all_sps?, all_pps?);

    let mut decoding: Option<Decoding> = None;
    for unit in of_kind(0..=31) {
        let kind = unit[0] >> 1 & 63;
        if (10..16).contains(&kind) || kind > 21 {
            continue;
        }
        let data = bits::payload(unit);
        let start = slice::start(&data, kind)?;
        if start.is_first && decoding.is_some() {
            break;
        }
        let decoding = match &mut decoding {
            Some(decoding) => decoding,
            None => {
                let missing = Error::Corrupt("heic: missing parameter set");
                let pps = all_pps.iter().rfind(|pps| pps.id == start.pps);
                let pps = pps.ok_or(missing)?;
                let sps = all_sps.iter().rfind(|sps| sps.id == pps.sps);
                let sps = sps.ok_or(Error::Corrupt("heic: missing parameter set"))?;
                decoding.insert(Decoding::new(sps, pps)?)
            }
        };
        decoding.slice(&data, kind)?;
    }
    decoding.ok_or(Error::Corrupt("heic: no picture"))?.finish()
}

impl<'a> Decoding<'a> {
    fn new(sps: &'a Sps, pps: &'a Pps) -> Result<Self> {
        let (width, height) = (sps.width, sps.height);
        let (across, down) = (width.div_ceil(1 << sps.ctb), height.div_ceil(1 << sps.ctb));
        if pps.qp_depth > Some(sps.ctb - sps.min_cb) {
            return Err(Error::Corrupt("heic: areas of one QP are too small"));
        }
        let [columns, rows] = match &pps.tiles {
            Some(tiles) => tiles.bounds(across, down)?,
            None => [vec![0, across], vec![0, down]],
        };
        let mut order = Vec::with_capacity(across * down);
        let mut tile = vec![0; across * down];
        for (row, ys) in rows.windows(2).enumerate() {
            for (column, xs) in columns.windows(2).enumerate() {
                for y in ys[0]..ys[1] {
                    let blocks = y * across + xs[0]..y * across + xs[1];
                    tile[blocks.clone()].fill(row * columns.len() + column);
                    order.extend(blocks);
                }
            }
        }
        let mut rank = vec![0; across * down];
        for (at, block) in order.iter().enumerate() {
            rank[*block] = at;
        }
        let mut planes = vec![Plane::new(width, height, sps.luma_depth)];
        if sps.chroma {
            let chroma = Plane::new(width / 2, height / 2, sps.chroma_depth);
            planes.extend([chroma.clone(), chroma]);
        }
        Ok(Decoding {
            sps,
            pps,
            frame: Frame {
                planes,
                width,
                height,
                ctb: sps.ctb,
                across,
                down,
                order,
                rank,
                tile,
                slice: vec![None; across * down],
                offsets: vec![[Offsets::None; 3]; across * down],
                modes: vec![intra::DC; width / 4 * (height / 4)],
                edges: vec![0; width / 4 * (height / 4)],
                depths: vec![0; width / 8 * (height / 8)],
                qps: vec![0; width / 8 * (height / 8)],
                exact: vec![false; width / 8 * (height / 8)],
            },
            slices: Vec::new(),
            progress: Progress::default(),
        })
    }

    /// One slice or a part of one that depends on what came before.
    fn slice(&mut self, data: &[u8], kind: u8) -> Result<()> {
        let blocks = self.frame.order.len();
        let header = Header::read(data, kind, self.sps, self.pps, blocks)?;
        // The parts of a picture come in order, and none is missing.
        if self.frame.order.get(self.progress.next) != Some(&header.block) {
            return Err(Error::Corrupt("heic: slices out of order"));
        }
        let depends = header.slice.is_none();
        self.slices.extend(header.slice);
        if self.slices.is_empty() {
            return Err(Error::Corrupt("heic: slices out of order"));
        }
        slice::decode(
            &mut self.frame,
            (self.sps, self.pps),
            &self.slices,
            &mut self.progress,
            &data[header.data..],
            depends,
        )
    }

    fn finish(mut self) -> Result<Picture> {
        if self.progress.next < self.frame.order.len() {
            return Err(Error::Corrupt("heic: the picture is not complete"));
        }
        filter::deblock(&mut self.frame, &self.slices, self.pps.chroma_qp);
        let across_tiles = self
            .pps
            .tiles
            .as_ref()
            .is_none_or(|tiles| tiles.filter_across);
        filter::add_offsets(&mut self.frame, &self.slices, across_tiles);
        Ok(Picture {
            planes: self.frame.planes,
            crop: self.sps.crop,
            colour: self.sps.colour,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is between the start codes of a stream.
    fn units(data: &[u8]) -> Vec<&[u8]> {
        let codes = data.windows(3).enumerate();
        let mut starts: Vec<usize> = codes
            .filter(|(_, code)| *code == [0, 0, 1])
            .map(|(at, _)| at)
            .collect();
        starts.push(data.len());
        let unit = |ends: &[usize]| {
            let unit = &data[ends[0] + 3..ends[1]];
            // The start codes of four bytes begin with one more zero.
            unit.strip_suffix(&[0]).unwrap_or(unit)
        };
        starts.windows(2).map(unit).collect()
    }

    /// Pictures with what encoders rarely write, against ffmpeg's samples.
    #[test]
    fn rare_pictures_have_the_samples_of_ffmpeg() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let mut count = 0;
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "hevc") {
                continue;
            }
            let data = std::fs::read(&path).unwrap();
            let picture = decode(units(&data).into_iter(), &Limits::default()).unwrap();
            let mut samples: Vec<u8> = Vec::new();
            for (index, plane) in picture.planes.iter().enumerate() {
                let crop = picture.crop.map(|side| side >> usize::from(index > 0));
                let [left, right, top, bottom] = crop;
                for y in top..plane.height - bottom {
                    for sample in &plane.row(y)[left..plane.width - right] {
                        let bytes = sample.to_le_bytes();
                        samples.extend(&bytes[..if plane.depth > 8 { 2 } else { 1 }]);
                    }
                }
            }
            let expected = std::fs::read(path.with_extension("yuv")).unwrap();
            assert!(samples == expected, "{}", path.display());
            count += 1;
        }
        assert_eq!(count, 13);
    }
}
