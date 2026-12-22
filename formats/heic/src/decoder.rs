use primateria_core::{DecodeContext, Decoder, Error, Image, ImageBuffer, Limits, Object, Result};

use crate::color;
use crate::container::{Fields, File, Property};
use crate::hevc::{self, Colour, Plane};

/// What says that an image is the alpha channel of another.
const ALPHA: [&[u8]; 2] = [
    b"urn:mpeg:hevc:2015:auxid:1",
    b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha",
];

/// The properties that are taken into account, or change nothing in the pixels.
const KNOWN: [&[u8; 4]; 9] = [
    b"hvcC", b"ispe", b"pixi", b"colr", b"pasp", b"auxC", b"clap", b"irot", b"imir",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct HeicDecoder;

impl Decoder for HeicDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let file = File::read(input)?;
        let id = file.primary;
        let mut needed = file
            .properties(id)
            .iter()
            .filter(|property| property.is_essential);
        if needed.any(|property| !KNOWN.contains(&&property.kind)) {
            return Err(Error::UnsupportedFeature("heic: an unknown property"));
        }
        let mut picture = picture(&file, id, limits)?;

        // A grid without a colour space of its own has that of its tiles.
        let first = file.references(b"dimg", id).first();
        let of_colour = match (file.property(id, b"colr"), first) {
            (None, Some(first)) => *first,
            _ => id,
        };
        let mut icc = None;
        let colours = file.properties(of_colour).iter();
        for property in colours.filter(|property| &property.kind == b"colr") {
            match property.data.split_first_chunk() {
                Some((b"prof" | b"rICC", profile)) => icc = Some(profile.to_vec()),
                Some((b"nclx", rest)) => {
                    let mut fields = Fields(rest);
                    fields.take(2)?;
                    picture.colour.transfer = fields.uint(2)? as u16;
                    picture.colour.matrix = fields.uint(2)? as u16;
                    picture.colour.full_range = fields.uint(1)? & 0x80 != 0;
                }
                _ => {}
            }
        }
        if icc.is_none() && matches!(picture.colour.transfer, 16 | 18) {
            // As the pixels of an ordinary image they would look washed out.
            return Err(Error::UnsupportedFeature("heic: HDR photos (PQ or HLG)"));
        }

        let alpha = alpha(&file, id, limits)?;
        if let Some(alpha) = &alpha {
            if (alpha.width, alpha.height) != (picture.planes[0].width, picture.planes[0].height) {
                return Err(Error::UnsupportedFeature("heic: alpha of another size"));
            }
        }
        let mut buffer = color::pixels(&picture.planes, &picture.colour, alpha.as_ref())?;
        let mut turned = Turned::default();
        for Property { kind, data, .. } in file.properties(id) {
            match kind {
                b"clap" if turned == Turned::default() => buffer = crop(buffer, Fields(data))?,
                b"clap" => return Err(Error::UnsupportedFeature("heic: a crop after a turn")),
                b"irot" => turned.left(Fields(data).uint(1)?),
                b"imir" => turned.mirror(Fields(data).uint(1)?),
                _ => {}
            }
        }

        let mut image = Image::new(buffer);
        image.meta.icc = icc;
        image.meta.exif = exif(&file, id);
        image.meta.orientation = Some(turned.orientation());
        Ok(Object::Image(image))
    }
}

/// An image before it becomes pixels.
struct Planes {
    /// Luma, and Cb and Cr of half its size, rounded up, if there are.
    planes: Vec<Plane>,
    colour: Colour,
}

/// Decodes an item: a coded image, or a grid of them.
fn picture(file: &File, id: u32, limits: &Limits) -> Result<Planes> {
    match file.kind(id).as_ref() {
        Some(b"hvc1") => {
            let coded = coded(file, id, limits)?;
            let [left, right, top, bottom] = coded.crop;
            let (width, height) = (
                coded.planes[0].width - left - right,
                coded.planes[0].height - top - bottom,
            );
            let mut whole = Planes::new(&coded, width, height);
            whole.paste(&coded, 0, 0);
            Ok(whole)
        }
        Some(b"grid") => grid(file, id, limits),
        Some(_) => Err(Error::UnsupportedFeature("heic: this kind of image item")),
        None => Err(Error::Corrupt("heic: no main image")),
    }
}

fn coded(file: &File, id: u32, limits: &Limits) -> Result<hevc::Picture> {
    let config = file
        .property(id, b"hvcC")
        .ok_or(Error::Corrupt("heic: no decoder configuration"))?;
    let data = file.data(id)?;
    let mut fields = Fields(config);
    fields.take(21)?;
    let size = (fields.uint(1)? & 3) as usize + 1;
    let mut units = Vec::new();
    for _ in 0..fields.uint(1)? {
        fields.take(1)?;
        for _ in 0..fields.uint(2)? {
            let len = fields.uint(2)? as usize;
            units.push(fields.take(len)?);
        }
    }
    let mut fields = Fields(&data);
    while !fields.0.is_empty() {
        let len = fields.uint(size)? as usize;
        units.push(fields.take(len)?);
    }
    hevc::decode(units.iter().copied(), limits)
}

/// An image in tiles of one size, whose last column and row may stick out.
fn grid(file: &File, id: u32, limits: &Limits) -> Result<Planes> {
    let data = file.data(id)?;
    let mut fields = Fields(&data);
    let flags = fields.uint(2)?;
    let rows = fields.uint(1)? as usize + 1;
    let columns = fields.uint(1)? as usize + 1;
    let size = if flags & 1 == 0 { 2 } else { 4 };
    let width = fields.uint(size)? as u32;
    let height = fields.uint(size)? as u32;
    limits.check_dimensions(width, height)?;
    let (width, height) = (width as usize, height as usize);

    let tiles = file.references(b"dimg", id);
    let wrong = || Error::Corrupt("heic: the tiles do not make up the image");
    if tiles.len() != rows * columns {
        return Err(wrong());
    }
    if file.is_shared(tiles) {
        return Err(Error::LimitExceeded("heic: tiles that share data"));
    }
    let mut whole: Option<(Planes, usize, usize)> = None;
    for (at, tile) in tiles.iter().enumerate() {
        let is_turned = [b"clap", b"irot", b"imir"]
            .iter()
            .any(|kind| file.property(*tile, kind).is_some());
        if file.kind(*tile).as_ref() != Some(b"hvc1") || is_turned {
            return Err(Error::UnsupportedFeature("heic: this kind of tile"));
        }
        let tile = coded(file, *tile, limits)?;
        let [left, right, top, bottom] = tile.crop;
        let (across, down) = (
            tile.planes[0].width - left - right,
            tile.planes[0].height - top - bottom,
        );
        let (whole, first_across, first_down) = match &mut whole {
            Some(whole) => whole,
            None => {
                // Every tile shows, so there are no more than fit.
                let fits = |count: usize, tile: usize, whole: usize| {
                    (count - 1) * tile < whole && whole <= count * tile
                };
                if !fits(columns, across, width) || !fits(rows, down, height) {
                    return Err(wrong());
                }
                whole.insert((Planes::new(&tile, width, height), across, down))
            }
        };
        let is_alike = whole.planes.len() == tile.planes.len()
            && whole
                .planes
                .iter()
                .zip(&tile.planes)
                .all(|(a, b)| a.depth == b.depth);
        if (across, down) != (*first_across, *first_down) || !is_alike {
            return Err(wrong());
        }
        whole.paste(&tile, at % columns * across, at / columns * down);
    }
    Ok(whole.ok_or_else(wrong)?.0)
}

impl Planes {
    /// Empty planes for pictures like `tile`.
    fn new(tile: &hevc::Picture, width: usize, height: usize) -> Self {
        let planes = tile.planes.iter().enumerate();
        Planes {
            planes: planes
                .map(|(index, plane)| match index {
                    0 => Plane::new(width, height, plane.depth),
                    _ => Plane::new(width.div_ceil(2), height.div_ceil(2), plane.depth),
                })
                .collect(),
            colour: tile.colour,
        }
    }

    /// Copies what `tile` shows to `(x, y)`, as far as it fits. The sizes of
    /// tiles are even if there is chroma.
    fn paste(&mut self, tile: &hevc::Picture, x: usize, y: usize) {
        for (index, (to, from)) in self.planes.iter_mut().zip(&tile.planes).enumerate() {
            let shift = usize::from(index > 0);
            let [left, right, top, bottom] = tile.crop.map(|samples| samples >> shift);
            let (x, y) = (x >> shift, y >> shift);
            let columns = (from.width - left - right).min(to.width - x);
            let rows = (from.height - top - bottom).min(to.height - y);
            for row in 0..rows {
                let from = &from.row(top + row)[left..left + columns];
                to.row_mut(y + row)[x..x + columns].copy_from_slice(from);
            }
        }
    }
}

/// The alpha channel of an item, if it has one. Other images that go with it,
/// such as a map of depth or of how much brighter HDR screens show it, are left
/// out.
fn alpha(file: &File, id: u32, limits: &Limits) -> Result<Option<Plane>> {
    let is_alpha = |id: &u32| {
        let kind = file.property(*id, b"auxC").and_then(|data| data.get(4..));
        let kind = kind.and_then(|kind| kind.split(|byte| *byte == 0).next());
        kind.is_some_and(|kind| ALPHA.contains(&kind))
    };
    let Some(alpha) = file.referring(*b"auxl", id).find(is_alpha) else {
        return Ok(None);
    };
    if file.references(b"prem", id).contains(&alpha) {
        return Err(Error::UnsupportedFeature("heic: premultiplied alpha"));
    }
    Ok(picture(file, alpha, limits)?.planes.into_iter().next())
}

/// The part of an image that its clean aperture shows.
fn crop(buffer: ImageBuffer, mut fields: Fields) -> Result<ImageBuffer> {
    let wrong = || Error::Corrupt("heic: bad clean aperture");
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

/// The EXIF data that describes an item, without what comes before it.
fn exif(file: &File, id: u32) -> Option<Vec<u8>> {
    let mut about = file.referring(*b"cdsc", id);
    let item = about.find(|item| file.kind(*item).as_ref() == Some(b"Exif"))?;
    let data = file.data(item).ok()?;
    let mut fields = Fields(&data);
    let skip = fields.uint(4).ok()?;
    fields.take(usize::try_from(skip).ok()?).ok()?;
    Some(fields.0.to_vec())
}
