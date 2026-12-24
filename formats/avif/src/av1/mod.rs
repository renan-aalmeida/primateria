//! A decoder of AV1, as far as still pictures need it: frames that are predicted
//! from no other. Written from the AV1 Bitstream & Decoding Process
//! Specification, version 1.0.0 with errata 1; the numbers of sections are its.

mod bits;
mod block;
mod cdef;
mod copy;
mod deblock;
mod frame;
mod grain;
mod header;
mod intra;
mod residual;
mod restore;
mod symbol;
#[rustfmt::skip]
mod tables;
mod transform;

use primateria_core::{Error, Limits, Result};

use bits::Bits;
use block::Tile;
use frame::Frame;
use header::{Header, Restoration, Sequence, LAYERS};

pub(crate) use frame::Plane;
pub(crate) use header::Colour;

pub(crate) struct Picture {
    /// Luma, and Cb and Cr if there are.
    pub(crate) planes: Vec<Plane>,
    /// Whether chroma has half the width and half the height, rounded up.
    pub(crate) halved: [usize; 2],
    pub(crate) colour: Colour,
}

/// A frame that tiles are missing of.
struct Current {
    header: Header,
    frame: Frame,
    tiles: usize,
}

const TRUNCATED: Error = Error::Corrupt("avif: truncated AV1 data");

/// Decodes the one frame in `parts`: the headers of the container and the data.
pub(crate) fn decode(parts: [&[u8]; 2], limits: &Limits) -> Result<Picture> {
    let mut sequence = None;
    let mut current: Option<Current> = None;
    for mut data in parts {
        while let Some((first, rest)) = data.split_first() {
            let mut rest = rest;
            let mut layer = [0; 2];
            if first & 4 != 0 {
                let (byte, after) = rest.split_first().ok_or(TRUNCATED)?;
                layer = [byte >> 5, byte >> 3 & 3].map(u32::from);
                rest = after;
            }
            let len = match first & 2 != 0 {
                true => read_len(&mut rest)?,
                false => rest.len(),
            };
            let (unit, after) = rest.split_at_checked(len).ok_or(TRUNCATED)?;
            data = after;
            let kind = first >> 3 & 15;
            match (kind, &sequence) {
                (1, _) if current.is_none() => sequence = Some(Sequence::read(unit)?),
                (3 | 6, Some(sequence)) => {
                    if current.is_some() {
                        return Err(LAYERS);
                    }
                    let bits = &mut Bits::new(unit);
                    let header = Header::read(bits, sequence, layer, limits)?;
                    let current = current.insert(Current {
                        frame: Frame::new(sequence, &header),
                        header,
                        tiles: 0,
                    });
                    if kind == 6 {
                        current.read_tiles(sequence, bits.rest())?;
                    }
                }
                (4, Some(sequence)) => {
                    let current = current.as_mut().ok_or(TRUNCATED)?;
                    current.read_tiles(sequence, unit)?;
                }
                (3 | 4 | 6, None) => return Err(Error::Corrupt("avif: no sequence header")),
                // Metadata, padding and what is said again.
                _ => {}
            }
        }
    }
    let (Some(sequence), Some(current)) = (sequence, current) else {
        return Err(Error::Corrupt("avif: no picture"));
    };
    if current.tiles < (current.header.columns.len() - 1) * (current.header.rows.len() - 1) {
        return Err(TRUNCATED);
    }
    Ok(current.finish(sequence))
}

/// A number of bytes, 7 bits in each byte.
fn read_len(data: &mut &[u8]) -> Result<usize> {
    let mut len = 0;
    for at in 0..8 {
        let (byte, rest) = data.split_first().ok_or(TRUNCATED)?;
        *data = rest;
        len |= u64::from(byte & 127) << (at * 7);
        if byte & 128 == 0 {
            break;
        }
    }
    usize::try_from(len).map_err(|_| TRUNCATED)
}

impl Current {
    /// Decodes a group of tiles.
    fn read_tiles(&mut self, sequence: &Sequence, data: &[u8]) -> Result<()> {
        let header = &self.header;
        let across = header.columns.len() - 1;
        let count = across * (header.rows.len() - 1);
        let mut bits = Bits::new(data);
        let mut tiles = 0..count;
        if count > 1 && bits.flag()? {
            tiles = bits.size(header.tile_bits)?..bits.size(header.tile_bits)? + 1;
        }
        if tiles.start != self.tiles || tiles.is_empty() || tiles.end > count {
            return Err(Error::Corrupt("avif: tiles out of order"));
        }
        self.tiles = tiles.end;
        let mut data = bits.rest();
        for tile in tiles.clone() {
            let mut len = data.len();
            if tile + 1 < tiles.end {
                let (size, rest) = data
                    .split_at_checked(header.tile_size_len)
                    .ok_or(TRUNCATED)?;
                let size = size
                    .iter()
                    .rev()
                    .fold(0, |size, byte| size << 8 | u64::from(*byte));
                len = usize::try_from(size + 1).map_err(|_| TRUNCATED)?;
                data = rest;
            }
            let (tile_data, rest) = data.split_at_checked(len).ok_or(TRUNCATED)?;
            data = rest;
            let place = [tile / across, tile % across];
            Tile::new(sequence, header, &mut self.frame, tile_data, place).decode()?;
        }
        Ok(())
    }

    /// Applies the filters.
    fn finish(self, sequence: Sequence) -> Picture {
        let Current {
            header, mut frame, ..
        } = self;
        deblock::filter(&sequence, &header, &mut frame);
        let is_wider = header.upscaled > header.width;
        let height = |half: usize| header.height.div_ceil(1 << half);
        // Upscaling looks at all that is coded, also past the picture.
        let width = if is_wider {
            frame.across * 4
        } else {
            header.width
        };
        // Cuts off what is not shown.
        let shown = |mut plane: Plane, half: usize, height: usize| {
            plane.crop(width.div_ceil(1 << half), height);
            match is_wider {
                true => restore::upscale(&plane, &header, half),
                false => plane,
            }
        };
        let edges: Vec<_> = (frame.planes.iter().enumerate())
            .map(|(at, plane)| {
                let [x, y] = sequence.halved_in(at);
                let edges = restore::edges(plane, height(y), y);
                let rows = edges.height;
                shown(edges, x, rows)
            })
            .collect();
        cdef::filter(&sequence, &header, &mut frame);
        let mut planes = Vec::new();
        for ((at, plane), edges) in frame.planes.into_iter().enumerate().zip(&edges) {
            let [x, y] = sequence.halved_in(at);
            let mut plane = shown(plane, x, height(y));
            if header.restoration[at] != Restoration::None {
                let shift = header.unit_shifts[at.min(1)];
                restore::filter(&mut plane, edges, &frame.units[at], shift, y);
            }
            planes.push(plane);
        }
        if let Some(grain) = &header.grain {
            grain::add(grain, &sequence, &mut planes);
        }
        Picture {
            planes,
            halved: sequence.halved,
            colour: sequence.colour,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pictures with what encoders rarely write, against dav1d's samples.
    #[test]
    fn rare_pictures_have_the_samples_of_dav1d() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let mut count = 0;
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "obu") {
                continue;
            }
            let data = std::fs::read(&path).unwrap();
            let picture = decode([&[], &data], &Limits::default()).unwrap();
            let mut samples: Vec<u8> = Vec::new();
            for plane in &picture.planes {
                for sample in &plane.samples {
                    let bytes = sample.to_le_bytes();
                    samples.extend(&bytes[..if plane.depth > 8 { 2 } else { 1 }]);
                }
            }
            let expected = std::fs::read(path.with_extension("yuv")).unwrap();
            assert!(samples == expected, "{}", path.display());
            count += 1;

            // Damaged, they end in an error or a picture.
            for at in (0..data.len()).step_by(data.len() / 16 + 1) {
                let mut damaged = data.clone();
                damaged[at] ^= 0x55;
                let _ = decode([&[], &damaged], &Limits::default());
                let _ = decode([&[], &data[..at]], &Limits::default());
            }
        }
        assert_eq!(count, 12);
    }
}
