use primateria_core::heif::{Fields, File};
use primateria_core::{DecodeContext, Decoder, Error, Image, Limits, Object, Result};

use crate::color;
use crate::hevc::{self, Colour, Plane};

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

        let colours = file.colours(id)?;
        if let Some((transfer, matrix, full_range)) = colours.numbers {
            picture.colour.transfer = transfer;
            picture.colour.matrix = matrix;
            picture.colour.full_range = full_range;
        }
        if colours.icc.is_none() && matches!(picture.colour.transfer, 16 | 18) {
            // As the pixels of an ordinary image they would look washed out.
            return Err(Error::UnsupportedFeature("heic: HDR photos (PQ or HLG)"));
        }

        let alpha = alpha(&file, id, limits)?;
        if let Some(alpha) = &alpha {
            if (alpha.width, alpha.height) != (picture.planes[0].width, picture.planes[0].height) {
                return Err(Error::UnsupportedFeature("heic: alpha of another size"));
            }
        }
        let buffer = color::pixels(&picture.planes, &picture.colour, alpha.as_ref())?;
        let (buffer, orientation) = file.shown(id, buffer)?;

        let mut image = Image::new(buffer);
        image.meta.icc = colours.icc;
        image.meta.exif = file.exif(id);
        image.meta.orientation = Some(orientation);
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
    let grid = file.grid(id, b"hvcC", limits)?;
    let wrong = || Error::Corrupt("heic: the tiles do not make up the image");
    let mut whole: Option<(Planes, usize, usize)> = None;
    for (at, tile) in grid.tiles.iter().enumerate() {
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
                if !fits(grid.columns, across, grid.width) || !fits(grid.rows, down, grid.height) {
                    return Err(wrong());
                }
                whole.insert((Planes::new(&tile, grid.width, grid.height), across, down))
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
        whole.paste(&tile, at % grid.columns * across, at / grid.columns * down);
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

/// The alpha channel of an item, if it has one.
fn alpha(file: &File, id: u32, limits: &Limits) -> Result<Option<Plane>> {
    let Some(alpha) = file.alpha(id) else {
        return Ok(None);
    };
    if file.references(b"prem", id).contains(&alpha) {
        return Err(Error::UnsupportedFeature("heic: premultiplied alpha"));
    }
    Ok(picture(file, alpha, limits)?.planes.into_iter().next())
}
