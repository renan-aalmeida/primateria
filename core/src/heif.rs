//! The boxes of a HEIF file (ISO/IEC 23008-12) that lead to a still image, as
//! HEIC and AVIF files hold it: its items, where their bytes are, how they refer
//! to each other and what their properties are.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::{Error, ImageBuffer, Limits, Result};

/// What a box, an item or a reference is.
pub type Kind = [u8; 4];

const TRUNCATED: Error = Error::Corrupt("heif: truncated box");

/// What says that an image is the alpha channel of another.
const ALPHA: [&[u8]; 2] = [
    b"urn:mpeg:hevc:2015:auxid:1",
    b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha",
];

/// Reads fields from the front.
#[derive(Debug)]
pub struct Fields<'a>(pub &'a [u8]);

impl<'a> Fields<'a> {
    /// The next `len` bytes.
    pub fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len).ok_or(TRUNCATED)?;
        self.0 = rest;
        Ok(taken)
    }

    /// A number of `len` bytes, at most 8.
    pub fn uint(&mut self, len: usize) -> Result<u64> {
        let bytes = self.take(len)?;
        Ok(bytes
            .iter()
            .fold(0, |value, byte| value << 8 | u64::from(*byte)))
    }

    /// The identifier of an item, which some boxes have in two sizes.
    fn id(&mut self, is_long: bool) -> Result<u32> {
        Ok(self.uint(if is_long { 4 } else { 2 })? as u32)
    }

    /// The version and flags that many boxes start with.
    fn version(&mut self) -> Result<(u8, u32)> {
        let word = self.uint(4)? as u32;
        Ok(((word >> 24) as u8, word & 0xff_ffff))
    }

    /// The next box: what it is and what it holds.
    fn next_box(&mut self) -> Result<Option<(Kind, Fields<'a>)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let size = self.uint(4)?;
        let kind = self.take(4)?.try_into().map_err(|_| TRUNCATED)?;
        let len = match size {
            0 => self.0.len() as u64,
            1 => self.uint(8)?.checked_sub(16).ok_or(TRUNCATED)?,
            _ => size.checked_sub(8).ok_or(TRUNCATED)?,
        };
        let body = self.take(usize::try_from(len).map_err(|_| TRUNCATED)?)?;
        Ok(Some((kind, Fields(body))))
    }
}

/// Where the bytes of an item are.
#[derive(Debug)]
struct Place {
    in_idat: bool,
    /// Start and length of each piece; a length of 0 is all there is.
    pieces: Vec<(u64, u64)>,
}

/// A property of an item.
#[derive(Debug, Clone, Copy)]
pub struct Property<'a> {
    /// What it is.
    pub kind: Kind,
    /// Its bytes.
    pub data: &'a [u8],
    /// Whether an image is wrong without it.
    pub is_essential: bool,
}

/// An image in tiles of one size, whose last column and row may stick out.
#[derive(Debug)]
pub struct Grid<'a> {
    /// The size of the image.
    pub width: usize,
    /// The size of the image.
    pub height: usize,
    /// How many tiles are side by side.
    pub columns: usize,
    /// How many tiles are above each other.
    pub rows: usize,
    /// Row by row.
    pub tiles: &'a [u32],
}

/// The colours of an item.
#[derive(Debug, Default)]
pub struct Colours {
    /// An ICC profile.
    pub icc: Option<Vec<u8>>,
    /// The numbers of ISO/IEC 23091-2 for the transfer function and the matrix,
    /// and whether the samples use the full range.
    pub numbers: Option<(u16, u16, bool)>,
}

/// The items of a file.
#[derive(Debug, Default)]
pub struct File<'a> {
    input: &'a [u8],
    idat: &'a [u8],
    /// The item to show.
    pub primary: u32,
    /// In the order of the file.
    items: Vec<(u32, Kind)>,
    places: HashMap<u32, Place>,
    /// What an item refers to, and in which way.
    references: Vec<(Kind, u32, Vec<u32>)>,
    properties: HashMap<u32, Vec<Property<'a>>>,
}

impl<'a> File<'a> {
    /// Reads the boxes, without the data of the items.
    pub fn read(input: &'a [u8]) -> Result<Self> {
        let mut file = File {
            input,
            ..File::default()
        };
        let mut top = Fields(input);
        let mut meta = loop {
            match top.next_box()? {
                Some((kind, body)) if &kind == b"meta" => break body,
                Some(_) => {}
                None => return Err(Error::Corrupt("heif: no meta box")),
            }
        };
        meta.version()?;
        while let Some((kind, mut body)) = meta.next_box()? {
            match &kind {
                b"pitm" => {
                    let (version, _) = body.version()?;
                    file.primary = body.id(version > 0)?;
                }
                b"iinf" => file.read_items(body)?,
                b"iloc" => file.read_places(body)?,
                b"iref" => file.read_references(body)?,
                b"iprp" => file.read_properties(body)?,
                b"idat" => file.idat = body.0,
                _ => {}
            }
        }
        Ok(file)
    }

    fn read_items(&mut self, mut body: Fields<'a>) -> Result<()> {
        let (version, _) = body.version()?;
        body.uint(if version == 0 { 2 } else { 4 })?;
        while let Some((kind, mut body)) = body.next_box()? {
            let (version, _) = body.version()?;
            // Before version 2 an item has no type, and is no image.
            if &kind == b"infe" && version >= 2 {
                let id = body.id(version > 2)?;
                body.take(2)?;
                let kind = body.take(4)?.try_into().map_err(|_| TRUNCATED)?;
                self.items.push((id, kind));
            }
        }
        Ok(())
    }

    fn read_places(&mut self, mut body: Fields<'a>) -> Result<()> {
        let (version, _) = body.version()?;
        let sizes = body.uint(2)? as usize;
        let [offset, length, base, index] = [12, 8, 4, 0].map(|shift| sizes >> shift & 15);
        if version > 2 || [offset, length, base, index].iter().any(|size| *size > 8) {
            return Err(Error::Corrupt("heif: bad item locations"));
        }
        let count = body.id(version == 2)?;
        for _ in 0..count {
            let id = body.id(version == 2)?;
            let method = match version {
                0 => 0,
                _ => body.uint(2)? & 15,
            };
            body.take(2)?;
            let start = body.uint(base)?;
            let mut pieces = Vec::new();
            for _ in 0..body.uint(2)? {
                if version > 0 {
                    body.take(index)?;
                }
                let start = start.saturating_add(body.uint(offset)?);
                pieces.push((start, body.uint(length)?));
            }
            // Bytes of another file, or of another item.
            if method < 2 {
                let in_idat = method == 1;
                self.places.insert(id, Place { in_idat, pieces });
            }
        }
        Ok(())
    }

    fn read_references(&mut self, mut body: Fields<'a>) -> Result<()> {
        let (version, _) = body.version()?;
        while let Some((kind, mut body)) = body.next_box()? {
            let from = body.id(version > 0)?;
            let count = body.uint(2)?;
            let to: Result<_> = (0..count).map(|_| body.id(version > 0)).collect();
            self.references.push((kind, from, to?));
        }
        Ok(())
    }

    fn read_properties(&mut self, mut body: Fields<'a>) -> Result<()> {
        let mut all = Vec::new();
        while let Some((kind, mut body)) = body.next_box()? {
            if &kind == b"ipco" {
                while let Some((kind, body)) = body.next_box()? {
                    all.push((kind, body.0));
                }
            } else if &kind == b"ipma" {
                let (version, flags) = body.version()?;
                for _ in 0..body.uint(4)? {
                    let id = body.id(version > 0)?;
                    for _ in 0..body.uint(1)? {
                        let (index, is_essential) = match flags & 1 {
                            0 => {
                                let byte = body.uint(1)?;
                                (byte & 0x7f, byte & 0x80 != 0)
                            }
                            _ => {
                                let word = body.uint(2)?;
                                (word & 0x7fff, word & 0x8000 != 0)
                            }
                        };
                        // The first is number 1; 0 is none.
                        let Some(index) = (index as usize).checked_sub(1) else {
                            continue;
                        };
                        let (kind, data) = *all
                            .get(index)
                            .ok_or(Error::Corrupt("heif: missing property"))?;
                        self.properties.entry(id).or_default().push(Property {
                            kind,
                            data,
                            is_essential,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// What an item is.
    pub fn kind(&self, id: u32) -> Option<Kind> {
        let item = self.items.iter().find(|item| item.0 == id)?;
        Some(item.1)
    }

    /// In the order in which they apply.
    pub fn properties(&self, id: u32) -> &[Property<'a>] {
        self.properties.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The data of the first property of a kind.
    pub fn property(&self, id: u32, kind: &Kind) -> Option<&'a [u8]> {
        let mut all = self.properties(id).iter();
        Some(all.find(|property| property.kind == *kind)?.data)
    }

    /// What `from` refers to in the way `kind`.
    pub fn references(&self, kind: &Kind, from: u32) -> &[u32] {
        let mut all = self.references.iter();
        all.find(|reference| reference.0 == *kind && reference.1 == from)
            .map_or(&[], |reference| &reference.2)
    }

    /// The items that refer to `to` in the way `kind`.
    pub fn referring(&self, kind: Kind, to: u32) -> impl Iterator<Item = u32> + '_ {
        let all = self.references.iter();
        all.filter(move |reference| reference.0 == kind && reference.2.contains(&to))
            .map(|reference| reference.1)
    }

    /// Whether the data of `items` adds up to more than the file and a little,
    /// so that they share it. A small file could keep a decoder busy for long
    /// that way. `config` is the property that has the headers of the images.
    fn is_shared(&self, items: &[u32], config: &Kind) -> bool {
        let len = |id: &u32| {
            let config = self.property(*id, config).map_or(0, <[u8]>::len) as u64;
            let pieces = self.places.get(id).map_or(&[][..], |place| &place.pieces);
            // All there is.
            let whole = |len: u64| {
                if len == 0 {
                    self.input.len() as u64
                } else {
                    len
                }
            };
            let lens = pieces.iter().map(|piece| whole(piece.1));
            lens.fold(config, u64::saturating_add)
        };
        let total = items.iter().map(len).fold(0, u64::saturating_add);
        total > self.input.len() as u64 + (1 << 20)
    }

    /// The bytes of an item.
    pub fn data(&self, id: u32) -> Result<Cow<'a, [u8]>> {
        let place = self
            .places
            .get(&id)
            .ok_or(Error::Corrupt("heif: item without data"))?;
        let source = match place.in_idat {
            true => self.idat,
            false => self.input,
        };
        let piece = |&(start, len): &(u64, u64)| {
            let rest = source.get(usize::try_from(start).ok()?..)?;
            match len {
                0 => Some(rest),
                _ => rest.get(..usize::try_from(len).ok()?),
            }
        };
        let missing = Error::Corrupt("heif: truncated item");
        if let [one] = &place.pieces[..] {
            return piece(one).map(Cow::Borrowed).ok_or(missing);
        }
        let mut data = Vec::new();
        for one in &place.pieces {
            let bytes = piece(one).ok_or(Error::Corrupt("heif: truncated item"))?;
            // Pieces that overlap could make far more than the file has.
            if data.len() + bytes.len() > source.len() {
                return Err(missing);
            }
            data.extend_from_slice(bytes);
        }
        Ok(Cow::Owned(data))
    }
    /// How the item `id`, a grid, is made up. `config` is the property that has
    /// the headers of its tiles. Whether they are of the right size is for the
    /// caller to check.
    pub fn grid(&self, id: u32, config: &Kind, limits: &Limits) -> Result<Grid<'_>> {
        let data = self.data(id)?;
        let mut fields = Fields(&data);
        let flags = fields.uint(2)?;
        let rows = fields.uint(1)? as usize + 1;
        let columns = fields.uint(1)? as usize + 1;
        let size = if flags & 1 == 0 { 2 } else { 4 };
        let width = fields.uint(size)? as u32;
        let height = fields.uint(size)? as u32;
        limits.check_dimensions(width, height)?;

        let tiles = self.references(b"dimg", id);
        if tiles.len() != rows * columns {
            return Err(Error::Corrupt("heif: the tiles do not make up the image"));
        }
        if self.is_shared(tiles, config) {
            return Err(Error::LimitExceeded("heif: tiles that share data"));
        }
        Ok(Grid {
            width: width as usize,
            height: height as usize,
            columns,
            rows,
            tiles,
        })
    }

    /// The colours of an item. A grid without a colour space of its own has that
    /// of its tiles.
    pub fn colours(&self, id: u32) -> Result<Colours> {
        let first = self.references(b"dimg", id).first();
        let id = match (self.property(id, b"colr"), first) {
            (None, Some(first)) => *first,
            _ => id,
        };
        let mut colours = Colours::default();
        let all = self.properties(id).iter();
        for property in all.filter(|property| &property.kind == b"colr") {
            match property.data.split_first_chunk() {
                Some((b"prof" | b"rICC", profile)) => colours.icc = Some(profile.to_vec()),
                Some((b"nclx", rest)) => {
                    let mut fields = Fields(rest);
                    fields.take(2)?;
                    let transfer = fields.uint(2)? as u16;
                    let matrix = fields.uint(2)? as u16;
                    let is_full = fields.uint(1)? & 0x80 != 0;
                    colours.numbers = Some((transfer, matrix, is_full));
                }
                _ => {}
            }
        }
        Ok(colours)
    }

    /// The item that is the alpha channel of `id`, if it has one. Other images
    /// that go with it, such as a map of depth or of how much brighter HDR
    /// screens show it, are left out.
    pub fn alpha(&self, id: u32) -> Option<u32> {
        let is_alpha = |id: &u32| {
            let kind = self.property(*id, b"auxC").and_then(|data| data.get(4..));
            let kind = kind.and_then(|kind| kind.split(|byte| *byte == 0).next());
            kind.is_some_and(|kind| ALPHA.contains(&kind))
        };
        self.referring(*b"auxl", id).find(is_alpha)
    }

    /// The EXIF data that describes an item, without what comes before it.
    pub fn exif(&self, id: u32) -> Option<Vec<u8>> {
        let mut about = self.referring(*b"cdsc", id);
        let item = about.find(|item| self.kind(*item).as_ref() == Some(b"Exif"))?;
        let data = self.data(item).ok()?;
        let mut fields = Fields(&data);
        let skip = fields.uint(4).ok()?;
        fields.take(usize::try_from(skip).ok()?).ok()?;
        Some(fields.0.to_vec())
    }

    /// The part of the pixels of an item that it shows, and how they are turned
    /// upright, as EXIF counts it and whatever its EXIF data says.
    pub fn shown(&self, id: u32, mut buffer: ImageBuffer) -> Result<(ImageBuffer, u8)> {
        let mut turned = Turned::default();
        for Property { kind, data, .. } in self.properties(id) {
            match kind {
                b"clap" if turned == Turned::default() => buffer = crop(buffer, Fields(data))?,
                b"clap" => return Err(Error::UnsupportedFeature("heif: a crop after a turn")),
                b"irot" => turned.left(Fields(data).uint(1)?),
                b"imir" => turned.mirror(Fields(data).uint(1)?),
                _ => {}
            }
        }
        Ok((buffer, turned.orientation()))
    }
}

/// The part of an image that its clean aperture shows.
fn crop(buffer: ImageBuffer, mut fields: Fields) -> Result<ImageBuffer> {
    let wrong = || Error::Corrupt("heif: bad clean aperture");
    let mut numbers = [0i64; 8];
    for number in &mut numbers {
        *number = i64::from(fields.uint(4)? as u32 as i32);
    }
    // How much of a side is left, and where it starts: the middle of the part
    // is off the middle of the image by a fraction.
    let part = |whole: u32, [len, len_by, off, off_by]: [i64; 4]| {
        if len_by <= 0 || off_by <= 0 || len <= 0 {
            return None;
        }
        let len = len / len_by;
        let start = ((i64::from(whole) - len) * off_by + 2 * off).div_euclid(2 * off_by);
        let is_inside = len > 0 && start >= 0 && start + len <= i64::from(whole);
        is_inside.then_some((start as usize, len as usize))
    };
    let [a, b, c, d, e, f, g, h] = numbers;
    let (left, width) = part(buffer.width, [a, b, e, f]).ok_or_else(wrong)?;
    let (top, height) = part(buffer.height, [c, d, g, h]).ok_or_else(wrong)?;
    let per_pixel = buffer.format.bytes_per_pixel();
    let rows = buffer.data.chunks_exact(buffer.width as usize * per_pixel);
    let data = rows
        .skip(top)
        .take(height)
        .flat_map(|row| &row[left * per_pixel..][..width * per_pixel])
        .copied()
        .collect();
    ImageBuffer::new(width as u32, height as u32, buffer.format, data)
}

/// How an item is turned upright, whatever its EXIF data says.
#[derive(Default, PartialEq)]
struct Turned {
    /// Whether left and right change places, before anything else.
    is_mirrored: bool,
    /// Quarter turns to the left after that.
    quarters: u64,
}

impl Turned {
    fn left(&mut self, quarters: u64) {
        self.quarters = (self.quarters + (quarters & 3)) % 4;
    }

    /// Left and right change places if the lowest bit of `axis` is set, else
    /// top and bottom, which is the same after half a turn.
    fn mirror(&mut self, axis: u64) {
        self.is_mirrored = !self.is_mirrored;
        self.quarters = (4 - self.quarters + 2 * (1 - (axis & 1))) % 4;
    }

    /// As EXIF counts it.
    fn orientation(&self) -> u8 {
        let all = match self.is_mirrored {
            false => [1, 8, 3, 6],
            true => [2, 5, 4, 7],
        };
        all[self.quarters as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_share_no_more_than_a_little() {
        let input = vec![0; 2 << 20];
        let place = Place {
            in_idat: false,
            pieces: vec![(0, 1 << 20)],
        };
        let file = File {
            input: &input,
            places: HashMap::from([(1, place)]),
            ..File::default()
        };
        assert!(!file.is_shared(&[1; 3], b"hvcC"));
        assert!(file.is_shared(&[1; 4], b"hvcC"));
    }
}
