use primateria_core::heif::{Fields, File};
use primateria_core::{DecodeContext, Decoder, Error, Image, Limits, Object, Result};

use crate::av1::{self, Picture, Plane};
use crate::color;

/// The properties that are taken into account, or change nothing in the pixels.
const KNOWN: [&[u8; 4]; 9] = [
    b"av1C", b"ispe", b"pixi", b"colr", b"pasp", b"auxC", b"clap", b"irot", b"imir",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct AvifDecoder;

impl Decoder for AvifDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let file = File::read(input)?;
        let id = file.primary;
        let mut whole = picture(&file, id, limits)?;

        let colours = file.colours(id)?;
        if let Some((transfer, matrix, full_range)) = colours.numbers {
            whole.colour.transfer = transfer;
            whole.colour.matrix = matrix;
            whole.colour.full_range = full_range;
        }
        if colours.icc.is_none() && matches!(whole.colour.transfer, 16 | 18) {
            // As the pixels of an ordinary image they would look washed out.
            return Err(Error::UnsupportedFeature("avif: HDR images (PQ or HLG)"));
        }

        let alpha_id = file.alpha(id);
        let alpha = alpha_id.map(|id| picture(&file, id, limits)).transpose()?;
        if let Some(alpha) = &alpha {
            let size = |picture: &Picture| (picture.planes[0].width, picture.planes[0].height);
            if size(alpha) != size(&whole) {
                return Err(Error::UnsupportedFeature("avif: alpha of another size"));
            }
        }
        let mut buffer = color::pixels(&whole, alpha.as_ref())?;
        if alpha_id.is_some_and(|alpha| file.references(b"prem", id).contains(&alpha)) {
            color::divide_by_alpha(&mut buffer);
        }
        let (buffer, orientation) = file.shown(id, buffer)?;

        let mut image = Image::new(buffer);
        image.meta.icc = colours.icc;
        image.meta.exif = file.exif(id);
        image.meta.orientation = Some(orientation);
        Ok(Object::Image(image))
    }
}

/// Decodes an item: a coded image, or a grid of them.
fn picture(file: &File, id: u32, limits: &Limits) -> Result<Picture> {
    let mut needed = file
        .properties(id)
        .iter()
        .filter(|property| property.is_essential);
    if needed.any(|property| !KNOWN.contains(&&property.kind)) {
        return Err(Error::UnsupportedFeature("avif: an unknown property"));
    }
    match file.kind(id).as_ref() {
        Some(b"av01") => {
            let config = file
                .property(id, b"av1C")
                .ok_or(Error::Corrupt("avif: no decoder configuration"))?;
            let mut headers = Fields(config);
            headers.take(4)?;
            av1::decode([headers.0, &file.data(id)?], limits)
        }
        Some(b"grid") => grid(file, id, limits),
        Some(_) => Err(Error::UnsupportedFeature("avif: this kind of image item")),
        None => Err(Error::Corrupt("avif: no main image")),
    }
}

/// An image in tiles of one size, whose last column and row may stick out.
fn grid(file: &File, id: u32, limits: &Limits) -> Result<Picture> {
    let grid = file.grid(id, b"av1C", limits)?;
    let wrong = || Error::Corrupt("avif: the tiles do not make up the image");
    let mut whole: Option<(Picture, usize, usize)> = None;
    for (at, tile) in grid.tiles.iter().enumerate() {
        let is_changed = [b"clap", b"irot", b"imir"]
            .iter()
            .any(|kind| file.property(*tile, kind).is_some());
        if file.kind(*tile).as_ref() != Some(b"av01") || is_changed || file.alpha(*tile).is_some() {
            return Err(Error::UnsupportedFeature("avif: this kind of tile"));
        }
        let tile = picture(file, *tile, limits)?;
        let (across, down) = (tile.planes[0].width, tile.planes[0].height);
        let (whole, first_across, first_down) = match &mut whole {
            Some(whole) => whole,
            None => {
                // Every tile shows, so there are no more than fit, and between
                // two of them there is no half sample of chroma.
                let fits = |count: usize, tile: usize, whole: usize, halved: usize| {
                    (count - 1) * tile < whole
                        && whole <= count * tile
                        && (count == 1 || tile % (1 << halved) == 0)
                };
                if !fits(grid.columns, across, grid.width, tile.halved[0])
                    || !fits(grid.rows, down, grid.height, tile.halved[1])
                {
                    return Err(wrong());
                }
                let planes = tile.planes.iter().enumerate().map(|(at, plane)| {
                    let [x, y] = if at == 0 { [0, 0] } else { tile.halved };
                    let (width, height) =
                        (grid.width.div_ceil(1 << x), grid.height.div_ceil(1 << y));
                    Plane::new(width, height, plane.depth)
                });
                let empty = Picture {
                    planes: planes.collect(),
                    ..tile
                };
                whole.insert((empty, across, down))
            }
        };
        let is_alike = (whole.halved, whole.colour) == (tile.halved, tile.colour)
            && whole.planes.len() == tile.planes.len()
            && whole.planes[0].depth == tile.planes[0].depth;
        if (across, down) != (*first_across, *first_down) || !is_alike {
            return Err(wrong());
        }
        for (to, from) in whole.planes.iter_mut().zip(&tile.planes) {
            let x = at % grid.columns * from.width;
            let y = at / grid.columns * from.height;
            let columns = from.width.min(to.width - x);
            for row in 0..from.height.min(to.height - y) {
                to.row_mut(y + row)[x..x + columns].copy_from_slice(&from.row(row)[..columns]);
            }
        }
    }
    Ok(whole.ok_or_else(wrong)?.0)
}
