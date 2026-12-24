//! PNG decoder: every colour type and bit depth, plain or Adam7, into `Rgba8`, and the
//! frames of an APNG.

use primateria_core::{
    exif, Canvas, DecodeContext, Decoder, Dispose, Error, Frame, Image, ImageBuffer, Limits,
    Object, Result,
};

use crate::encoder::PNG_SIGNATURE;
use crate::reader::ChunkReader;
use crate::unfilter::unfilter;

/// Decodes every valid PNG into `Rgba8`: 16-bit samples round with
/// `(v + 128) / 257`, low-depth gray scales to 0..255.
///
/// An APNG is an animation, without the default image (IDAT) if that is not one of its
/// frames. A frame that cannot be read, after the first, ends the animation and sets
/// [`Image::more`]. When it is to stop at the first picture, that is the default image.
#[derive(Debug, Default, Clone, Copy)]
pub struct PngDecoder;

impl Decoder for PngDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let rest = input
            .strip_prefix(&PNG_SIGNATURE[..])
            .ok_or(Error::Corrupt("png: bad signature"))?;

        let mut chunks = ChunkReader::new(rest);
        let first = chunks.next().ok_or(Error::Corrupt("png: missing IHDR"))??;
        if first.fourcc != *b"IHDR" {
            return Err(Error::Corrupt("png: missing IHDR"));
        }
        if first.data.len() != 13 {
            return Err(Error::Corrupt("png: invalid IHDR"));
        }
        let header = Header::parse(first.data)?;
        limits.check_dimensions(header.width, header.height)?;

        let mut state = State::new(header);
        for chunk in chunks {
            let chunk = chunk?;
            match &chunk.fourcc {
                b"IHDR" => return Err(Error::Corrupt("png: duplicate IHDR")),
                b"PLTE" => state.set_palette(chunk.data)?,
                b"tRNS" => state.set_transparency(chunk.data)?,
                b"IDAT" => state.push_idat(chunk.data)?,
                // Later than IDAT it means nothing.
                b"acTL" if !state.saw_idat => {
                    state.plays = chunk.data.get(4..8).map(be32);
                }
                b"fcTL" if state.plays.is_some() => {
                    state.end_idat();
                    if !state.saw_idat {
                        state.default_is_frame = true;
                        state.frames.clear();
                    }
                    state.frames.push((chunk.data, Vec::new()));
                }
                b"fdAT" => {
                    state.end_idat();
                    if let (Some((_, data)), Some(part)) =
                        (state.frames.last_mut(), chunk.data.get(4..))
                    {
                        data.push(part);
                    }
                }
                b"eXIf" => {
                    state.end_idat();
                    state.exif.get_or_insert_with(|| chunk.data.to_vec());
                }
                b"iCCP" => {
                    state.end_idat();
                    state.icc = state.icc.take().or_else(|| iccp_profile(chunk.data));
                }
                b"pHYs" => {
                    state.end_idat();
                    state.dpi = state.dpi.or_else(|| phys_dpi(chunk.data));
                }
                b"IEND" => {
                    if !chunk.data.is_empty() {
                        return Err(Error::Corrupt("png: non-empty IEND"));
                    }
                    state.saw_iend = true;
                    break;
                }
                _ => {
                    state.end_idat();
                    if !chunk.fourcc[0].is_ascii_lowercase() {
                        return Err(Error::UnsupportedFeature("png: unknown critical chunk"));
                    }
                }
            }
        }
        if !state.saw_iend {
            return Err(Error::Corrupt("png: missing IEND"));
        }
        state.finish(ctx)
    }
}

fn be32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |value, &b| value << 8 | u32::from(b))
}

/// An `fcTL` chunk: where a frame goes, for how long, and how it is drawn.
struct Control {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    delay: u32,
    dispose: Dispose,
    over: bool,
}

impl Control {
    fn parse(data: &[u8]) -> Result<Self> {
        if data.len() != 26 {
            return Err(Error::Corrupt("png: invalid fcTL"));
        }
        // A fraction of a second; over 0 means hundredths.
        let parts = match be32(&data[22..24]) {
            0 => 100,
            parts => parts,
        };
        Ok(Control {
            width: be32(&data[4..8]),
            height: be32(&data[8..12]),
            x: be32(&data[12..16]),
            y: be32(&data[16..20]),
            delay: (be32(&data[20..22]) * 1000 + parts / 2) / parts,
            dispose: match data[24] {
                0 => Dispose::Keep,
                1 => Dispose::Clear,
                2 => Dispose::Restore,
                _ => return Err(Error::Corrupt("png: invalid fcTL")),
            },
            over: data[25] == 1,
        })
    }
}

/// The largest ICC profile kept: 16 MiB, about what 255 JPEG `APP2` chunks hold.
const MAX_ICC: usize = 16 << 20;

/// The profile in an `iCCP` chunk: a 1..=79 byte name, NUL, compression
/// method 0 and a zlib stream. Malformed, empty or larger than `MAX_ICC`
/// reads as no profile and never fails the decode.
fn iccp_profile(data: &[u8]) -> Option<Vec<u8>> {
    let name = data.iter().position(|&byte| byte == 0)?;
    let [0, compressed @ ..] = data.get(name + 1..)? else {
        return None;
    };
    if !(1..=79).contains(&name) {
        return None;
    }
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(compressed, MAX_ICC)
        .ok()
        .filter(|profile| !profile.is_empty())
}

/// Dots per inch from a `pHYs` chunk in pixels per metre (unit 1); unit 0
/// is only an aspect ratio and reads as none.
fn phys_dpi(data: &[u8]) -> Option<(f32, f32)> {
    let [x0, x1, x2, x3, y0, y1, y2, y3, 1] = *data else {
        return None;
    };
    let x = u32::from_be_bytes([x0, x1, x2, x3]);
    let y = u32::from_be_bytes([y0, y1, y2, y3]);
    let inch = |per_metre: u32| (f64::from(per_metre) * 0.0254) as f32;
    (x > 0 && y > 0).then(|| (inch(x), inch(y)))
}

/// Inflates the zlib stream `idat` into exactly `expected` bytes, in one
/// pass into a buffer of the final size.
///
/// `Corrupt("png: corrupt deflate stream")` for a bad, truncated or longer
/// stream (or a bad Adler-32); `Corrupt("png: unexpected decompressed size")`
/// for a shorter one.
fn inflate(idat: &[u8], expected: usize) -> Result<Vec<u8>> {
    use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
    use miniz_oxide::inflate::TINFLStatus;
    // Deflate yields at most 1032 bytes per input byte (a 258-byte match in
    // two bits), so a tiny stream never gets a huge buffer.
    let bound = idat.len().saturating_mul(1032).saturating_add(258);
    let mut out = vec![0u8; expected.min(bound)];
    let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
        | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let mut state = Box::<DecompressorOxide>::default();
    let (status, _, written) = decompress(&mut state, idat, &mut out, 0, flags);
    match status {
        TINFLStatus::Done if written == expected => Ok(out),
        TINFLStatus::Done => Err(Error::Corrupt("png: unexpected decompressed size")),
        _ => Err(Error::Corrupt("png: corrupt deflate stream")),
    }
}

/// Adam7 passes as `(x0, y0, dx, dy)`: first pixel and step of each sub-image.
pub(crate) const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

struct Header {
    width: u32,
    height: u32,
    bit_depth: u8,
    colour_type: u8,
    interlaced: bool,
}

impl Header {
    /// Compression, filter and interlace are validated first, then bit depth and
    /// colour type, as the plan orders them.
    fn parse(data: &[u8]) -> Result<Self> {
        let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        let bit_depth = data[8];
        let colour_type = data[9];
        if data[10] != 0 {
            return Err(Error::Corrupt("png: unsupported compression method"));
        }
        if data[11] != 0 {
            return Err(Error::Corrupt("png: unsupported filter method"));
        }
        if data[12] > 1 {
            return Err(Error::Corrupt("png: invalid interlace method"));
        }
        if !matches!(bit_depth, 1 | 2 | 4 | 8 | 16) {
            return Err(Error::Corrupt("png: invalid bit depth"));
        }
        if !matches!(colour_type, 0 | 2 | 3 | 4 | 6) {
            return Err(Error::Corrupt("png: invalid colour type"));
        }
        // Only gray and palette go below 8 bits; palette never reaches 16.
        if (bit_depth < 8 && !matches!(colour_type, 0 | 3)) || (bit_depth == 16 && colour_type == 3)
        {
            return Err(Error::Corrupt("png: invalid colour type and bit depth"));
        }
        Ok(Header {
            width,
            height,
            bit_depth,
            colour_type,
            interlaced: data[12] == 1,
        })
    }

    /// Bytes in one unfiltered row of `width` pixels; sub-byte rows round up.
    fn row_len(&self, width: usize) -> Result<usize> {
        width
            .checked_mul(self.channels() * usize::from(self.bit_depth))
            .map(|bits| bits.div_ceil(8))
            .ok_or(Error::Corrupt("png: image too large"))
    }

    /// The filter's byte distance to the "left" pixel: at least one byte.
    fn filter_bpp(&self) -> usize {
        (self.channels() * usize::from(self.bit_depth)).div_ceil(8)
    }

    fn channels(&self) -> usize {
        match self.colour_type {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }
}

struct State<'a> {
    header: Header,
    palette: Option<Vec<u8>>,
    transparency: Option<Vec<u8>>,
    idat: Vec<u8>,
    /// The first `eXIf` payload.
    exif: Option<Vec<u8>>,
    /// The first `iCCP` profile that inflates.
    icc: Option<Vec<u8>>,
    /// The first `pHYs` in pixels per metre, as dots per inch.
    dpi: Option<(f32, f32)>,
    saw_idat: bool,
    idat_ended: bool,
    saw_iend: bool,
    /// From `acTL`; without one before the image data it is no APNG.
    plays: Option<u32>,
    /// An `fcTL` came before the image data, which is then the first frame's.
    default_is_frame: bool,
    /// Each `fcTL` and the parts of its frame's data.
    frames: Vec<(&'a [u8], Vec<&'a [u8]>)>,
}

impl<'a> State<'a> {
    fn new(header: Header) -> Self {
        State {
            header,
            palette: None,
            transparency: None,
            idat: Vec::new(),
            exif: None,
            icc: None,
            dpi: None,
            saw_idat: false,
            idat_ended: false,
            saw_iend: false,
            plays: None,
            default_is_frame: false,
            frames: Vec::new(),
        }
    }

    fn end_idat(&mut self) {
        if self.saw_idat {
            self.idat_ended = true;
        }
    }

    fn push_idat(&mut self, data: &[u8]) -> Result<()> {
        if self.idat_ended {
            return Err(Error::Corrupt("png: non-contiguous IDAT"));
        }
        self.saw_idat = true;
        self.idat.extend_from_slice(data);
        Ok(())
    }

    fn set_palette(&mut self, data: &[u8]) -> Result<()> {
        self.end_idat();
        if self.saw_idat {
            return Err(Error::Corrupt("png: PLTE after IDAT"));
        }
        if self.palette.is_some() {
            return Err(Error::Corrupt("png: duplicate PLTE"));
        }
        if matches!(self.header.colour_type, 0 | 4) {
            return Err(Error::Corrupt("png: palette not allowed"));
        }
        if data.is_empty() || !data.len().is_multiple_of(3) || data.len() > 256 * 3 {
            return Err(Error::Corrupt("png: invalid palette"));
        }
        self.palette = Some(data.to_vec());
        Ok(())
    }

    fn set_transparency(&mut self, data: &[u8]) -> Result<()> {
        self.end_idat();
        if self.saw_idat {
            return Err(Error::Corrupt("png: tRNS after IDAT"));
        }
        if self.transparency.is_some() {
            return Err(Error::Corrupt("png: duplicate tRNS"));
        }
        match self.header.colour_type {
            4 | 6 => return Err(Error::Corrupt("png: tRNS not allowed")),
            // Below 16 bits the key's high bytes must be zero.
            0 => {
                if data.len() != 2 || (self.header.bit_depth < 16 && data[0] != 0) {
                    return Err(Error::Corrupt("png: invalid trns"));
                }
            }
            2 => {
                if data.len() != 6
                    || (self.header.bit_depth < 16 && (data[0] | data[2] | data[4]) != 0)
                {
                    return Err(Error::Corrupt("png: invalid trns"));
                }
            }
            3 => {
                let palette = self
                    .palette
                    .as_ref()
                    .ok_or(Error::Corrupt("png: tRNS before PLTE"))?;
                let entries = palette.len() / 3;
                if data.len() > entries {
                    return Err(Error::Corrupt("png: invalid trns"));
                }
            }
            _ => {}
        }
        self.transparency = Some(data.to_vec());
        Ok(())
    }

    fn finish(mut self, ctx: &DecodeContext<'_>) -> Result<Object<'static>> {
        if !self.saw_idat {
            return Err(Error::Corrupt("png: missing IDAT"));
        }
        if self.header.colour_type == 3 && self.palette.is_none() {
            return Err(Error::Corrupt("png: missing palette"));
        }

        let (width, height) = (self.header.width, self.header.height);
        let idat = std::mem::take(&mut self.idat);
        let still = ImageBuffer::rgba8(width, height, self.pixels(width, height, &idat)?)?;
        let later = self.frames.len() - usize::from(self.default_is_frame);
        let mut image = if later == 0 || ctx.stops_at_first() {
            Image::new(still)
        } else {
            self.animation(still, ctx.limits())?
        };
        image.more |= later > 0 && ctx.stops_at_first();
        image.meta.icc = self.icc;
        image.meta.dpi = self.dpi;
        if let Some(exif) = self.exif {
            image.meta.orientation = exif::orientation(&exif);
            image.meta.exif = Some(exif);
        }
        Ok(Object::Image(image))
    }

    /// The frames, of which `still` is the first or none; `still` alone when no frame can
    /// be read.
    fn animation(&self, still: ImageBuffer, limits: &Limits) -> Result<Image> {
        let mut canvas = Canvas::new(still.width, still.height, limits)?;
        let mut frames = self.frames.as_slice();
        let mut still = Some(still);
        if let (true, [(control, _), rest @ ..]) = (self.default_is_frame, frames) {
            let (delay, dispose) = Control::parse(control).map_or((0, Dispose::Keep), |control| {
                (control.delay, control.dispose)
            });
            if let Some(buffer) = still.take() {
                let frame = Frame {
                    x: 0,
                    y: 0,
                    delay,
                    buffer,
                };
                canvas.draw(frame, false, dispose)?;
            }
            frames = rest;
        }
        let mut more = false;
        for (control, data) in frames {
            let drawn = Control::parse(control).and_then(|control| {
                let frame = self.frame(&control, data)?;
                canvas.draw(frame, control.over, control.dispose)
            });
            match drawn {
                Ok(()) => still = None,
                Err(error @ Error::LimitExceeded(_)) => return Err(error),
                Err(_) => {
                    more = true;
                    break;
                }
            }
        }
        let mut image = match still {
            Some(still) => Image::new(still),
            None => canvas.finish(self.plays.unwrap_or(0))?,
        };
        image.more = more;
        Ok(image)
    }

    fn frame(&self, control: &Control, data: &[&[u8]]) -> Result<Frame> {
        let &Control {
            x,
            y,
            width,
            height,
            delay,
            ..
        } = control;
        let is_inside = |at: u32, length: u32, edge: u32| {
            length > 0 && at.checked_add(length).is_some_and(|end| end <= edge)
        };
        if !is_inside(x, width, self.header.width) || !is_inside(y, height, self.header.height) {
            return Err(Error::Corrupt("png: frame outside the image"));
        }
        let pixels = self.pixels(width, height, &data.concat())?;
        Ok(Frame {
            x,
            y,
            delay,
            buffer: ImageBuffer::rgba8(width, height, pixels)?,
        })
    }

    /// The RGBA pixels of a zlib stream that holds `width` by `height` of them.
    fn pixels(&self, width: u32, height: u32, stream: &[u8]) -> Result<Vec<u8>> {
        const TOO_LARGE: Error = Error::Corrupt("png: image too large");
        let (width, height) = (width as usize, height as usize);
        let grid: &[_] = if self.header.interlaced {
            &ADAM7
        } else {
            &[(0, 0, 1, 1)]
        };
        // Each pass is a sub-image; an empty one has no bytes, not even filter bytes.
        let passes = grid.iter().filter_map(|&(x0, y0, dx, dy)| {
            let pass_width = width.saturating_sub(x0).div_ceil(dx);
            let pass_height = height.saturating_sub(y0).div_ceil(dy);
            (pass_width > 0 && pass_height > 0).then_some((x0, y0, dx, dy, pass_width, pass_height))
        });
        // (row length, bytes including filter bytes) of a pass.
        let pass_len = |pass_width: usize, pass_height: usize| -> Result<(usize, usize)> {
            let row_len = self.header.row_len(pass_width)?;
            let len = row_len
                .checked_add(1)
                .and_then(|stride| stride.checked_mul(pass_height))
                .ok_or(TOO_LARGE)?;
            Ok((row_len, len))
        };
        let mut expected = 0usize;
        for (.., pass_width, pass_height) in passes.clone() {
            expected = expected
                .checked_add(pass_len(pass_width, pass_height)?.1)
                .ok_or(TOO_LARGE)?;
        }

        let raw = inflate(stream, expected)?;

        let size = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(TOO_LARGE)?;
        let converter = self.converter();
        let mut rgba = vec![0u8; size];
        let mut rest = raw.as_slice();
        for (x0, y0, dx, dy, pass_width, pass_height) in passes {
            let (row_len, len) = pass_len(pass_width, pass_height)?;
            let (data, tail) = rest
                .split_at_checked(len)
                .ok_or(Error::Corrupt("png: unexpected decompressed size"))?;
            rest = tail;
            let pixels = unfilter(data, row_len, pass_height, self.header.filter_bpp())?;
            // One pass row in RGBA8, before its pixels are spread `dx` apart.
            let mut line = vec![0u8; pass_width * 4];
            // pass_width >= 1, so row_len >= 1.
            for (py, row) in pixels.chunks_exact(row_len).enumerate() {
                // Inside the image by construction, so below the checked `size`.
                let at = (y0 + py * dy) * width * 4;
                let out = rgba.get_mut(at..at + width * 4).ok_or(TOO_LARGE)?;
                if dx == 1 {
                    // Only with x0 == 0: the pass row is the whole image row.
                    converter.row(row, out)?;
                } else {
                    converter.row(row, &mut line)?;
                    let targets = out.as_chunks_mut::<4>().0.iter_mut().skip(x0).step_by(dx);
                    for (target, pixel) in targets.zip(line.as_chunks::<4>().0) {
                        *target = *pixel;
                    }
                }
            }
        }

        Ok(rgba)
    }

    /// The bit depth, colour type, palette and tRNS, resolved once per image.
    fn converter(&self) -> Converter {
        let (colour_type, bit_depth) = (self.header.colour_type, self.header.bit_depth);
        let trns = self.transparency.as_deref();
        let key = trns.filter(|_| matches!(colour_type, 0 | 2)).map(|trns| {
            let mut key = [0u16; 3];
            for (sample, bytes) in key.iter_mut().zip(trns.as_chunks::<2>().0) {
                *sample = u16::from_be_bytes(*bytes);
            }
            key
        });
        let lut = match colour_type {
            3 => {
                let palette = self.palette.as_deref().unwrap_or_default();
                let entries = palette.as_chunks::<3>().0.iter().enumerate();
                entries
                    .map(|(index, &[r, g, b])| {
                        let alpha = trns.and_then(|t| t.get(index)).copied().unwrap_or(255);
                        [r, g, b, alpha]
                    })
                    .collect()
            }
            0 if bit_depth <= 8 => {
                let max = (1u16 << bit_depth) - 1;
                (0..=max)
                    .map(|sample| {
                        // 1-bit ×255, 2-bit ×85, 4-bit ×17, 8-bit ×1.
                        let gray = (sample * (255 / max)) as u8;
                        [gray, gray, gray, alpha(key, [sample, 0, 0])]
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        Converter {
            colour_type,
            bit_depth,
            lut,
            key,
        }
    }
}

/// Turns unfiltered rows into RGBA8.
struct Converter {
    colour_type: u8,
    bit_depth: u8,
    /// RGBA8 of every palette index, or of every gray sample up to 8 bits.
    lut: Vec<[u8; 4]>,
    /// The gray or RGB tRNS key as 16-bit samples; gray fills only the first.
    key: Option<[u16; 3]>,
}

impl Converter {
    /// Converts one unfiltered row into the `out.len() / 4` RGBA8 pixels of `out`.
    fn row(&self, row: &[u8], out: &mut [u8]) -> Result<()> {
        let pixels = out.as_chunks_mut::<4>().0;
        match (self.colour_type, self.bit_depth) {
            (0 | 3, 8) => {
                for (pixel, &sample) in pixels.iter_mut().zip(row) {
                    *pixel = self.lookup(sample)?;
                }
            }
            (0 | 3, depth @ (1 | 2 | 4)) => {
                let mask = (1u8 << depth) - 1;
                // Packed MSB first; the padding bits at the end of a row are ignored.
                for (group, &byte) in pixels.chunks_mut(usize::from(8 / depth)).zip(row) {
                    let mut shift = 8;
                    for pixel in group {
                        shift -= depth;
                        *pixel = self.lookup((byte >> shift) & mask)?;
                    }
                }
            }
            (0, _) => {
                for (pixel, &bytes) in pixels.iter_mut().zip(row.as_chunks::<2>().0) {
                    let sample = u16::from_be_bytes(bytes);
                    let gray = scale16(sample);
                    *pixel = [gray, gray, gray, alpha(self.key, [sample, 0, 0])];
                }
            }
            (2, 8) => {
                for (pixel, &[r, g, b]) in pixels.iter_mut().zip(row.as_chunks::<3>().0) {
                    *pixel = [r, g, b, alpha(self.key, [r, g, b].map(u16::from))];
                }
            }
            (2, _) => {
                for (pixel, &[r0, r1, g0, g1, b0, b1]) in
                    pixels.iter_mut().zip(row.as_chunks::<6>().0)
                {
                    let rgb = [[r0, r1], [g0, g1], [b0, b1]].map(u16::from_be_bytes);
                    let [r, g, b] = rgb.map(scale16);
                    *pixel = [r, g, b, alpha(self.key, rgb)];
                }
            }
            (4, 8) => {
                for (pixel, &[gray, a]) in pixels.iter_mut().zip(row.as_chunks::<2>().0) {
                    *pixel = [gray, gray, gray, a];
                }
            }
            (4, _) => {
                for (pixel, &[g0, g1, a0, a1]) in pixels.iter_mut().zip(row.as_chunks::<4>().0) {
                    let [gray, a] = [[g0, g1], [a0, a1]].map(|s| scale16(u16::from_be_bytes(s)));
                    *pixel = [gray, gray, gray, a];
                }
            }
            (_, 8) => {
                for (pixel, &rgba) in pixels.iter_mut().zip(row.as_chunks::<4>().0) {
                    *pixel = rgba;
                }
            }
            _ => {
                for (pixel, &[r0, r1, g0, g1, b0, b1, a0, a1]) in
                    pixels.iter_mut().zip(row.as_chunks::<8>().0)
                {
                    let samples = [[r0, r1], [g0, g1], [b0, b1], [a0, a1]];
                    *pixel = samples.map(|s| scale16(u16::from_be_bytes(s)));
                }
            }
        }
        Ok(())
    }

    fn lookup(&self, index: u8) -> Result<[u8; 4]> {
        self.lut
            .get(usize::from(index))
            .copied()
            .ok_or(Error::Corrupt("png: palette index out of range"))
    }
}

/// tRNS keys are compared before any scaling.
fn alpha(key: Option<[u16; 3]>, samples: [u16; 3]) -> u8 {
    if key == Some(samples) {
        0
    } else {
        255
    }
}

/// The `image` oracle's u16 -> u8 rounding.
fn scale16(sample: u16) -> u8 {
    ((u32::from(sample) + 128) / 257) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::write_chunk;

    #[test]
    fn iccp_needs_a_name_method_0_and_a_zlib_stream() {
        let zlib = miniz_oxide::deflate::compress_to_vec_zlib(b"profile", 6);
        let chunk = |name: &[u8], method: u8, data: &[u8]| [name, &[0, method], data].concat();
        assert_eq!(
            iccp_profile(&chunk(b"ICC Profile", 0, &zlib)).as_deref(),
            Some(&b"profile"[..])
        );
        assert_eq!(iccp_profile(&chunk(b"", 0, &zlib)), None, "empty name");
        assert_eq!(
            iccp_profile(&chunk(&[b'a'; 80], 0, &zlib)),
            None,
            "long name"
        );
        assert_eq!(iccp_profile(&chunk(b"x", 1, &zlib)), None, "method 1");
        assert_eq!(iccp_profile(&chunk(b"x", 0, b"not zlib")), None);
        assert_eq!(iccp_profile(b"no nul"), None);
        let empty = miniz_oxide::deflate::compress_to_vec_zlib(b"", 6);
        assert_eq!(iccp_profile(&chunk(b"x", 0, &empty)), None, "empty profile");
    }

    #[test]
    fn phys_reads_dpi_only_in_metres() {
        let phys =
            |x: u32, y: u32, unit: u8| [&x.to_be_bytes()[..], &y.to_be_bytes(), &[unit]].concat();
        let (x, y) = phys_dpi(&phys(11811, 2835, 1)).unwrap();
        assert!(
            (x - 300.0).abs() < 0.01 && (y - 72.0).abs() < 0.01,
            "{x} {y}"
        );
        assert_eq!(phys_dpi(&phys(1, 1, 0)), None, "aspect ratio only");
        assert_eq!(phys_dpi(&phys(0, 2835, 1)), None);
        assert_eq!(phys_dpi(&phys(2835, 2835, 1)[..8]), None);
    }
    use primateria_core::{Decoder, Limits};

    fn ihdr_bytes(
        width: u32,
        height: u32,
        bit_depth: u8,
        colour_type: u8,
        interlace: u8,
    ) -> [u8; 13] {
        let mut ihdr = [0u8; 13];
        ihdr[0..4].copy_from_slice(&width.to_be_bytes());
        ihdr[4..8].copy_from_slice(&height.to_be_bytes());
        ihdr[8] = bit_depth;
        ihdr[9] = colour_type;
        ihdr[12] = interlace;
        ihdr
    }

    fn assemble(
        width: u32,
        height: u32,
        bit_depth: u8,
        colour_type: u8,
        interlace: u8,
        chunks: &[(&[u8; 4], &[u8])],
    ) -> Vec<u8> {
        let mut out = PNG_SIGNATURE.to_vec();
        write_chunk(
            &mut out,
            *b"IHDR",
            &ihdr_bytes(width, height, bit_depth, colour_type, interlace),
        )
        .unwrap();
        for (fourcc, data) in chunks {
            write_chunk(&mut out, **fourcc, data).unwrap();
        }
        out
    }

    fn build_png(
        width: u32,
        height: u32,
        colour_type: u8,
        palette: Option<&[u8]>,
        trns: Option<&[u8]>,
        raw: &[u8],
    ) -> Vec<u8> {
        build(
            ihdr_bytes(width, height, 8, colour_type, 0),
            palette,
            trns,
            raw,
        )
    }

    /// Any IHDR, optional PLTE and tRNS, then `raw` deflated into one IDAT.
    fn build(ihdr: [u8; 13], palette: Option<&[u8]>, trns: Option<&[u8]>, raw: &[u8]) -> Vec<u8> {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(raw, 6);
        let mut out = PNG_SIGNATURE.to_vec();
        write_chunk(&mut out, *b"IHDR", &ihdr).unwrap();
        let chunks = [
            (b"PLTE", palette),
            (b"tRNS", trns),
            (b"IDAT", Some(&compressed[..])),
            (b"IEND", Some(&[][..])),
        ];
        for (fourcc, data) in chunks {
            if let Some(data) = data {
                write_chunk(&mut out, *fourcc, data).unwrap();
            }
        }
        out
    }

    fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = PngDecoder
            .decode(png, &DecodeContext::new(&Limits::default()))
            .expect("decode");
        let image = object.as_image().expect("image object");
        (
            image.buffer.width,
            image.buffer.height,
            image.buffer.data.clone(),
        )
    }

    fn error(png: &[u8]) -> Error {
        PngDecoder
            .decode(png, &DecodeContext::new(&Limits::default()))
            .expect_err("must fail")
    }

    fn forward_filter(filter: u8, row: &[u8], prev: Option<&[u8]>, bpp: usize) -> Vec<u8> {
        let up = |i: usize| -> u8 { prev.and_then(|p| p.get(i)).copied().unwrap_or(0) };
        let left = |i: usize| -> u8 {
            if i < bpp {
                0
            } else {
                row[i - bpp]
            }
        };
        let up_left = |i: usize| -> u8 {
            if i < bpp {
                0
            } else {
                prev.and_then(|p| p.get(i - bpp)).copied().unwrap_or(0)
            }
        };
        (0..row.len())
            .map(|i| {
                let predictor = match filter {
                    1 => left(i),
                    2 => up(i),
                    3 => ((u16::from(left(i)) + u16::from(up(i))) / 2) as u8,
                    4 => crate::unfilter::paeth(left(i), up(i), up_left(i)),
                    _ => 0,
                };
                row[i].wrapping_sub(predictor)
            })
            .collect()
    }

    fn scanlines(width: u32, height: u32, channels: usize, filter: u8, pixels: &[u8]) -> Vec<u8> {
        let row_len = width as usize * channels;
        let mut out = Vec::new();
        for y in 0..height as usize {
            let row = &pixels[y * row_len..(y + 1) * row_len];
            out.push(filter);
            if filter == 0 {
                out.extend_from_slice(row);
            } else {
                let prev = if y == 0 {
                    None
                } else {
                    Some(&pixels[(y - 1) * row_len..y * row_len])
                };
                out.extend_from_slice(&forward_filter(filter, row, prev, channels));
            }
        }
        out
    }

    #[test]
    fn gray_expands_to_rgba() {
        let raw = scanlines(2, 2, 1, 0, &[10, 20, 30, 40]);
        let (width, height, rgba) = decode(&build_png(2, 2, 0, None, None, &raw));
        assert_eq!((width, height), (2, 2));
        assert_eq!(
            rgba,
            vec![10, 10, 10, 255, 20, 20, 20, 255, 30, 30, 30, 255, 40, 40, 40, 255,]
        );
    }

    #[test]
    fn rgb_expands_to_rgba() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let raw = scanlines(2, 2, 3, 0, &pixels);
        let (_, _, rgba) = decode(&build_png(2, 2, 2, None, None, &raw));
        assert_eq!(
            rgba,
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255,]
        );
    }

    #[test]
    fn gray_alpha_expands_to_rgba() {
        let pixels = [10, 1, 20, 2];
        let raw = scanlines(2, 1, 2, 0, &pixels);
        let (_, _, rgba) = decode(&build_png(2, 1, 4, None, None, &raw));
        assert_eq!(rgba, vec![10, 10, 10, 1, 20, 20, 20, 2]);
    }

    #[test]
    fn rgba_passes_through() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8];
        let raw = scanlines(2, 1, 4, 0, &pixels);
        let (_, _, rgba) = decode(&build_png(2, 1, 6, None, None, &raw));
        assert_eq!(rgba, pixels.to_vec());
    }

    #[test]
    fn palette_expands_to_rgba() {
        let palette = [255, 0, 0, 0, 255, 0, 0, 0, 255];
        let raw = scanlines(3, 1, 1, 0, &[0, 1, 2]);
        let (_, _, rgba) = decode(&build_png(3, 1, 3, Some(&palette), None, &raw));
        assert_eq!(rgba, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn palette_uses_trns_alpha() {
        let palette = [255, 0, 0, 0, 255, 0, 0, 0, 255];
        let trns = [0u8, 128];
        let raw = scanlines(3, 1, 1, 0, &[0, 1, 2]);
        let (_, _, rgba) = decode(&build_png(3, 1, 3, Some(&palette), Some(&trns), &raw));
        assert_eq!(rgba, vec![255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 255]);
    }

    #[test]
    fn gray_trns_matches_one_value() {
        let trns = [0u8, 10];
        let raw = scanlines(2, 1, 1, 0, &[10, 20]);
        let (_, _, rgba) = decode(&build_png(2, 1, 0, None, Some(&trns), &raw));
        assert_eq!(rgba, vec![10, 10, 10, 0, 20, 20, 20, 255]);
    }

    #[test]
    fn rgb_trns_matches_one_colour() {
        let trns = [0u8, 10, 0, 20, 0, 30];
        let pixels = [10, 20, 30, 10, 20, 31];
        let raw = scanlines(2, 1, 3, 0, &pixels);
        let (_, _, rgba) = decode(&build_png(2, 1, 2, None, Some(&trns), &raw));
        assert_eq!(rgba, vec![10, 20, 30, 0, 10, 20, 31, 255]);
    }

    #[test]
    fn trns_high_byte_must_be_zero() {
        let raw = scanlines(1, 1, 1, 0, &[10]);
        let png = build_png(1, 1, 0, None, Some(&[1, 10]), &raw);
        assert!(matches!(error(&png), Error::Corrupt("png: invalid trns")));

        let raw = scanlines(1, 1, 3, 0, &[10, 20, 30]);
        let png = build_png(1, 1, 2, None, Some(&[1, 10, 0, 20, 0, 30]), &raw);
        assert!(matches!(error(&png), Error::Corrupt("png: invalid trns")));
    }

    #[test]
    fn short_trns_is_corrupt() {
        for depth in [8u8, 16] {
            let png = build(ihdr_bytes(1, 1, depth, 2, 0), None, Some(&[0]), &[0; 7]);
            assert!(matches!(error(&png), Error::Corrupt("png: invalid trns")));
            let png = build(ihdr_bytes(1, 1, depth, 0, 0), None, Some(&[0]), &[0; 3]);
            assert!(matches!(error(&png), Error::Corrupt("png: invalid trns")));
        }
    }

    #[test]
    fn palette_trns_before_plte_is_corrupt() {
        let palette = [255, 0, 0];
        let raw = scanlines(1, 1, 1, 0, &[0]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let png = assemble(
            1,
            1,
            8,
            3,
            0,
            &[
                (b"tRNS", &[]),
                (b"PLTE", &palette),
                (b"IDAT", &compressed),
                (b"IEND", &[]),
            ],
        );
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: tRNS before PLTE")
        ));
    }

    #[test]
    fn filters_one_to_four_match_filter_zero() {
        let width = 4u32;
        let height = 3u32;
        let pixels: Vec<u8> = (0..width * height * 4).map(|i| (i * 37) as u8).collect();
        let expected = decode(&build_png(
            width,
            height,
            6,
            None,
            None,
            &scanlines(width, height, 4, 0, &pixels),
        ));
        for filter in 1..=4u8 {
            let raw = scanlines(width, height, 4, filter, &pixels);
            let decoded = decode(&build_png(width, height, 6, None, None, &raw));
            assert_eq!(decoded, expected, "filter {filter}");
        }
    }

    #[test]
    fn idat_split_across_two_chunks() {
        let raw = scanlines(2, 1, 4, 0, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let (first, second) = compressed.split_at(compressed.len() / 2);
        let png = assemble(
            2,
            1,
            8,
            6,
            0,
            &[(b"IDAT", first), (b"IDAT", second), (b"IEND", &[])],
        );
        let (_, _, rgba) = decode(&png);
        assert_eq!(rgba, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn bad_signature_is_corrupt() {
        let mut png = build_png(1, 1, 6, None, None, &scanlines(1, 1, 4, 0, &[1, 2, 3, 4]));
        png[0] = 0;
        assert!(matches!(error(&png), Error::Corrupt("png: bad signature")));
    }

    #[test]
    fn truncated_chunk_is_corrupt() {
        let mut png = PNG_SIGNATURE.to_vec();
        png.extend_from_slice(&[0, 0, 0, 0, b'I']);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: truncated chunk")
        ));
    }

    #[test]
    fn crc_mismatch_is_corrupt() {
        let mut png = build_png(1, 1, 6, None, None, &scanlines(1, 1, 4, 0, &[1, 2, 3, 4]));
        png[29] ^= 0xFF; // IHDR CRC
        assert!(matches!(error(&png), Error::Corrupt("png: crc mismatch")));
    }

    #[test]
    fn missing_iend_is_corrupt() {
        let mut png = build_png(1, 1, 6, None, None, &scanlines(1, 1, 4, 0, &[1, 2, 3, 4]));
        png.truncate(png.len() - 12);
        assert!(matches!(error(&png), Error::Corrupt("png: missing IEND")));
    }

    #[test]
    fn non_contiguous_idat_is_corrupt() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let png = assemble(
            1,
            1,
            8,
            6,
            0,
            &[
                (b"IDAT", &compressed),
                (b"tEXt", b"a"),
                (b"IDAT", &compressed),
                (b"IEND", &[]),
            ],
        );
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: non-contiguous IDAT")
        ));
    }

    #[test]
    fn first_exif_chunk_fills_metadata() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        // IFD0 with one entry: Orientation, SHORT, count 1, value 6.
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let chunks: [(&[u8; 4], &[u8]); 4] = [
            (b"eXIf", exif),
            (b"eXIf", b"second"),
            (b"IDAT", &compressed),
            (b"IEND", &[]),
        ];
        let object = PngDecoder
            .decode(
                &assemble(1, 1, 8, 6, 0, &chunks),
                &DecodeContext::new(&Limits::default()),
            )
            .unwrap()
            .into_owned();
        let image = object.as_image().unwrap();
        assert_eq!(image.meta.exif.as_deref(), Some(&exif[..]));
        assert_eq!(image.meta.orientation, Some(6));
        assert_eq!(image.buffer.data, [1, 2, 3, 4], "pixels stay as stored");

        // Like any other chunk, eXIf between IDATs ends the image data.
        let split: [(&[u8; 4], &[u8]); 4] = [
            (b"IDAT", &compressed),
            (b"eXIf", exif),
            (b"IDAT", &compressed),
            (b"IEND", &[]),
        ];
        assert!(matches!(
            error(&assemble(1, 1, 8, 6, 0, &split)),
            Error::Corrupt("png: non-contiguous IDAT")
        ));
    }

    #[test]
    fn idat_after_iend_is_ignored() {
        let mut png = build_png(1, 1, 6, None, None, &scanlines(1, 1, 4, 0, &[1, 2, 3, 4]));
        write_chunk(&mut png, *b"IDAT", b"garbage after IEND").unwrap();
        assert_eq!(decode(&png).2, vec![1, 2, 3, 4]);
    }

    #[test]
    fn duplicate_ihdr_is_corrupt() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let ihdr = ihdr_bytes(1, 1, 8, 6, 0);
        let png = assemble(
            1,
            1,
            8,
            6,
            0,
            &[(b"IDAT", &compressed), (b"IHDR", &ihdr), (b"IEND", &[])],
        );
        assert!(matches!(error(&png), Error::Corrupt("png: duplicate IHDR")));
    }

    #[test]
    fn unknown_critical_chunk_is_unsupported() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let png = build_png(1, 1, 6, None, None, &raw);
        let mut with_chunk = PNG_SIGNATURE.to_vec();
        let ihdr = ihdr_bytes(1, 1, 8, 6, 0);
        write_chunk(&mut with_chunk, *b"IHDR", &ihdr).unwrap();
        write_chunk(&mut with_chunk, *b"ABCD", b"x").unwrap();
        with_chunk.extend_from_slice(&png[33..]);
        assert!(matches!(
            error(&with_chunk),
            Error::UnsupportedFeature("png: unknown critical chunk")
        ));
    }

    #[test]
    fn palette_index_out_of_range_is_corrupt() {
        let palette = [255, 0, 0];
        let raw = scanlines(2, 1, 1, 0, &[0, 1]);
        let png = build_png(2, 1, 3, Some(&palette), None, &raw);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: palette index out of range")
        ));
    }

    #[test]
    fn trns_on_rgba_is_corrupt() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let png = build_png(1, 1, 6, None, Some(&[0, 1, 0, 2, 0, 3]), &raw);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: tRNS not allowed")
        ));
    }

    #[test]
    fn palette_on_gray_is_corrupt() {
        let raw = scanlines(1, 1, 1, 0, &[7]);
        let png = build_png(1, 1, 0, Some(&[1, 2, 3]), None, &raw);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: palette not allowed")
        ));
    }

    fn be16(samples: &[u16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_be_bytes()).collect()
    }

    #[test]
    fn sixteen_bit_gray_rounds_like_image() {
        // image's u16 -> u8 is (v + 128) / 257; a plain `>> 8` fails on 129 and 255.
        let samples = [0, 128, 129, 255, 32767, 32768, 65535];
        let raw = scanlines(7, 1, 2, 0, &be16(&samples));
        let png = build(ihdr_bytes(7, 1, 16, 0, 0), None, None, &raw);
        let gray: Vec<u8> = decode(&png).2.chunks(4).map(|p| p[0]).collect();
        assert_eq!(gray, vec![0, 0, 1, 1, 127, 128, 255]);
    }

    #[test]
    fn sixteen_bit_colour_types_reduce_every_channel() {
        for (colour_type, samples, expected) in [
            (2u8, vec![0x0100u16, 0x8000, 0xFFFF], [1u8, 128, 255, 255]),
            (4, vec![0x8000, 0x0081], [128, 128, 128, 1]),
            (6, vec![0x0100, 0x8000, 0xFFFF, 0x7FFF], [1, 128, 255, 127]),
        ] {
            let bytes = be16(&samples);
            let raw = scanlines(1, 1, bytes.len(), 0, &bytes);
            let png = build(ihdr_bytes(1, 1, 16, colour_type, 0), None, None, &raw);
            assert_eq!(decode(&png).2, expected, "colour type {colour_type}");
        }
    }

    #[test]
    fn sixteen_bit_filters_step_whole_pixels() {
        let bytes: Vec<u8> = (0..4 * 3 * 8).map(|i| (i * 37 % 251) as u8).collect();
        let expected = decode(&build(
            ihdr_bytes(4, 3, 16, 6, 0),
            None,
            None,
            &scanlines(4, 3, 8, 0, &bytes),
        ));
        for filter in 1..=4u8 {
            let raw = scanlines(4, 3, 8, filter, &bytes);
            let png = build(ihdr_bytes(4, 3, 16, 6, 0), None, None, &raw);
            assert_eq!(decode(&png), expected, "filter {filter}");
        }
    }

    #[test]
    fn sixteen_bit_trns_compares_the_full_sample() {
        // 0x1234 and 0x1235 both reduce to 18: only the exact key is transparent.
        let raw = scanlines(2, 1, 2, 0, &be16(&[0x1234, 0x1235]));
        let png = build(ihdr_bytes(2, 1, 16, 0, 0), None, Some(&[0x12, 0x34]), &raw);
        assert_eq!(decode(&png).2, vec![18, 18, 18, 0, 18, 18, 18, 255]);

        let key = be16(&[0x1234, 0x5678, 0x9ABC]);
        let raw = scanlines(
            2,
            1,
            6,
            0,
            &be16(&[0x1234, 0x5678, 0x9ABC, 0x1234, 0x5678, 0x9ABD]),
        );
        let png = build(ihdr_bytes(2, 1, 16, 2, 0), None, Some(&key), &raw);
        assert_eq!(decode(&png).2, vec![18, 86, 154, 0, 18, 86, 154, 255]);
    }

    #[test]
    fn low_depth_gray_scales_to_full_range() {
        for (depth, width, row, expected) in [
            (1u8, 3u32, vec![0b1010_0000], vec![255u8, 0, 255]),
            (2, 4, vec![0b0001_1011], vec![0, 85, 170, 255]),
            (4, 3, vec![0x0F, 0x80], vec![0, 255, 136]),
        ] {
            let mut raw = vec![0];
            raw.extend_from_slice(&row);
            let (_, _, rgba) = decode(&build(ihdr_bytes(width, 1, depth, 0, 0), None, None, &raw));
            let want: Vec<u8> = expected.iter().flat_map(|&g| [g, g, g, 255]).collect();
            assert_eq!(rgba, want, "depth {depth}");
        }
    }

    #[test]
    fn low_depth_gray_trns_compares_the_raw_sample() {
        let raw = [0, 0b0110_0000];
        let png = build(ihdr_bytes(2, 1, 2, 0, 0), None, Some(&[0, 2]), &raw);
        assert_eq!(decode(&png).2, vec![85, 85, 85, 255, 170, 170, 170, 0]);
    }

    #[test]
    fn low_depth_palette_reads_packed_indices() {
        let palette = [10, 11, 12, 20, 21, 22, 30, 31, 32, 40, 41, 42];
        let raw = [0, 0b1110_0100];
        let png = build(ihdr_bytes(4, 1, 2, 3, 0), Some(&palette), Some(&[7]), &raw);
        assert_eq!(
            decode(&png).2,
            vec![40, 41, 42, 255, 30, 31, 32, 255, 20, 21, 22, 255, 10, 11, 12, 7]
        );
    }

    #[test]
    fn low_depth_padding_bits_are_ignored() {
        // One palette entry; the seven padding bits would all be index 1.
        let png = build(
            ihdr_bytes(1, 1, 1, 3, 0),
            Some(&[1, 2, 3]),
            None,
            &[0, 0b0111_1111],
        );
        assert_eq!(decode(&png).2, vec![1, 2, 3, 255]);
    }

    #[test]
    fn low_depth_palette_index_out_of_range_is_corrupt() {
        let png = build(
            ihdr_bytes(2, 1, 2, 3, 0),
            Some(&[1, 2, 3, 4, 5, 6]),
            None,
            &[0, 0b0111_0000],
        );
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: palette index out of range")
        ));
    }

    #[test]
    fn low_depth_filters_step_one_byte() {
        // 1-bit, 16 px: Sub with bpp 1 turns [0x80, 0x01] into [0x80, 0x81].
        let png = build(ihdr_bytes(16, 1, 1, 0, 0), None, None, &[1, 0x80, 0x81]);
        let rgba = decode(&png).2;
        let lit: Vec<usize> = (0..16).filter(|&x| rgba[x * 4] == 255).collect();
        assert_eq!(lit, vec![0, 15]);
    }

    #[test]
    fn invalid_colour_type_and_bit_depth_combinations_are_corrupt() {
        for (colour_type, depth) in [
            (2u8, 1u8),
            (2, 2),
            (2, 4),
            (3, 16),
            (4, 1),
            (4, 2),
            (4, 4),
            (6, 1),
            (6, 2),
            (6, 4),
        ] {
            let png = assemble(
                1,
                1,
                depth,
                colour_type,
                0,
                &[(b"IDAT", &[]), (b"IEND", &[])],
            );
            assert!(
                matches!(
                    error(&png),
                    Error::Corrupt("png: invalid colour type and bit depth")
                ),
                "colour type {colour_type}, depth {depth}"
            );
        }
    }

    #[test]
    fn invalid_bit_depth_and_colour_type_are_corrupt() {
        let png = assemble(1, 1, 3, 0, 0, &[(b"IDAT", &[]), (b"IEND", &[])]);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: invalid bit depth")
        ));
        let png = assemble(1, 1, 8, 5, 0, &[(b"IDAT", &[]), (b"IEND", &[])]);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: invalid colour type")
        ));
    }

    /// Byte-aligned Adam7 scanlines (filter 0) of `pixels`, `bpp` bytes each.
    fn adam7_scanlines(width: usize, height: usize, bpp: usize, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for (x0, y0, dx, dy) in ADAM7 {
            if x0 >= width || y0 >= height {
                continue;
            }
            for y in (y0..height).step_by(dy) {
                out.push(0);
                for x in (x0..width).step_by(dx) {
                    let at = (y * width + x) * bpp;
                    out.extend_from_slice(&pixels[at..at + bpp]);
                }
            }
        }
        out
    }

    #[test]
    fn adam7_matches_the_progressive_image() {
        for (width, height) in [(1usize, 1usize), (3, 2), (2, 5), (5, 7), (8, 8), (9, 11)] {
            let pixels: Vec<u8> = (0..width * height * 4).map(|i| (i * 37) as u8).collect();
            let (w, h) = (width as u32, height as u32);
            let progressive = scanlines(w, h, 4, 0, &pixels);
            let interlaced = adam7_scanlines(width, height, 4, &pixels);
            let expected = decode(&build(ihdr_bytes(w, h, 8, 6, 0), None, None, &progressive));
            let png = build(ihdr_bytes(w, h, 8, 6, 1), None, None, &interlaced);
            assert_eq!(decode(&png), expected, "{width}x{height}");
        }
    }

    #[test]
    fn adam7_empty_passes_carry_no_filter_bytes() {
        // 1x1: only pass 1 has pixels, so the stream is one filter byte + one pixel.
        let png = build(ihdr_bytes(1, 1, 8, 6, 1), None, None, &[0, 1, 2, 3, 4]);
        assert_eq!(decode(&png).2, vec![1, 2, 3, 4]);
    }

    #[test]
    fn adam7_packs_sub_byte_rows_per_pass() {
        // 1-bit 3x3, all ones: passes 1, 4, 5, 6 and 7 hold 1, 1, 2, 2 and 3 px.
        let raw = [0, 0x80, 0, 0x80, 0, 0xC0, 0, 0x80, 0, 0x80, 0, 0xE0];
        let png = build(ihdr_bytes(3, 3, 1, 0, 1), None, None, &raw);
        assert_eq!(decode(&png).2, vec![255; 3 * 3 * 4]);
    }

    #[test]
    fn truncated_adam7_data_is_corrupt() {
        let pixels: Vec<u8> = (0..5 * 7 * 4).map(|i| i as u8).collect();
        let mut raw = adam7_scanlines(5, 7, 4, &pixels);
        raw.pop();
        let png = build(ihdr_bytes(5, 7, 8, 6, 1), None, None, &raw);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: unexpected decompressed size")
        ));

        let png = build(ihdr_bytes(5, 7, 8, 6, 1), None, None, &[]);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: unexpected decompressed size")
        ));

        // A valid IDAT chunk holding half of the deflate stream.
        let raw = adam7_scanlines(5, 7, 4, &pixels);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let half = &compressed[..compressed.len() / 2];
        let png = assemble(5, 7, 8, 6, 1, &[(b"IDAT", half), (b"IEND", &[])]);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: corrupt deflate stream")
        ));
    }

    #[test]
    fn apng_decodes_only_the_default_image() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let png = assemble(
            1,
            1,
            8,
            6,
            0,
            &[
                (b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]),
                (b"fcTL", &[0; 26]),
                (b"IDAT", &compressed),
                (b"fcTL", &[0; 26]),
                (b"fdAT", b"second frame, never inflated"),
                (b"IEND", &[]),
            ],
        );
        assert_eq!(decode(&png).2, vec![1, 2, 3, 4]);
    }

    #[test]
    fn unknown_interlace_method_is_corrupt() {
        let png = assemble(1, 1, 8, 0, 2, &[(b"IDAT", &[]), (b"IEND", &[])]);
        assert!(matches!(
            error(&png),
            Error::Corrupt("png: invalid interlace method")
        ));
    }

    #[test]
    fn zero_width_is_corrupt() {
        let png = assemble(0, 1, 8, 0, 0, &[(b"IDAT", &[]), (b"IEND", &[])]);
        assert!(matches!(error(&png), Error::Corrupt("dimensions: zero")));
    }

    #[test]
    fn wide_image_hits_the_dimension_limit_before_inflate() {
        // The IDAT is deliberately not deflate: LimitExceeded must win over the
        // inflate error, proving the dimension check runs first.
        let png = assemble(
            16_385,
            1,
            8,
            0,
            0,
            &[(b"IDAT", b"not zlib"), (b"IEND", &[])],
        );
        assert!(matches!(error(&png), Error::LimitExceeded("dimension")));
    }

    #[test]
    fn missing_idat_is_corrupt() {
        let png = assemble(1, 1, 8, 0, 0, &[(b"IEND", &[])]);
        assert!(matches!(error(&png), Error::Corrupt("png: missing IDAT")));
    }

    #[test]
    fn non_empty_iend_is_corrupt() {
        let raw = scanlines(1, 1, 4, 0, &[1, 2, 3, 4]);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let png = assemble(1, 1, 8, 6, 0, &[(b"IDAT", &compressed), (b"IEND", b"x")]);
        assert!(matches!(error(&png), Error::Corrupt("png: non-empty IEND")));
    }

    #[test]
    fn inflate_checks_the_length_both_ways() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&[7; 100], 6);
        assert_eq!(super::inflate(&compressed, 100).unwrap(), vec![7; 100]);
        assert!(matches!(
            super::inflate(&compressed, 99),
            Err(Error::Corrupt("png: corrupt deflate stream"))
        ));
        // A claimed size far past what the stream can give is short, and its
        // buffer stays at the deflate bound instead of the claim.
        assert!(matches!(
            super::inflate(&compressed, usize::MAX),
            Err(Error::Corrupt("png: unexpected decompressed size"))
        ));
    }

    #[test]
    fn garbage_idat_is_corrupt() {
        let mut with_bad_idat = PNG_SIGNATURE.to_vec();
        let ihdr = ihdr_bytes(1, 1, 8, 6, 0);
        write_chunk(&mut with_bad_idat, *b"IHDR", &ihdr).unwrap();
        write_chunk(&mut with_bad_idat, *b"IDAT", b"not zlib").unwrap();
        write_chunk(&mut with_bad_idat, *b"IEND", &[]).unwrap();
        assert!(matches!(
            error(&with_bad_idat),
            Error::Corrupt("png: corrupt deflate stream")
        ));
    }
}
