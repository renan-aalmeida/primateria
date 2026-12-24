use miniz_oxide::deflate::compress_to_vec_zlib;
use miniz_oxide::deflate::core::{
    compress_to_output, deflate_flags, CompressorOxide, TDEFLFlush, TDEFLStatus,
};
use primateria_core::{
    Animation, EncodeOptions, Encoder, Error, Frame, ImageBuffer, Metadata, Object, PixelFormat,
    Result, Sequence,
};

use crate::chunk::write_chunk;
use crate::unfilter::paeth;

/// The 8-byte PNG signature.
pub const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// `miniz_oxide` compression level passed to `compress_to_vec_zlib`.
pub const ZLIB_COMPRESSION_LEVEL: u8 = 6;

/// A single probe per position, and no match under 6 bytes (zlib's `Z_FILTERED`).
const SMOOTH_FLAGS: u32 = 1
    | deflate_flags::TDEFL_FILTER_MATCHES
    | deflate_flags::TDEFL_WRITE_ZLIB_HEADER
    | deflate_flags::TDEFL_COMPUTE_ADLER32;

#[derive(Debug, Default, Clone, Copy)]
pub struct PngEncoder;

impl Encoder for PngEncoder {
    /// Writes 8-bit grey, grey + alpha, RGB or RGBA: the smallest colour type
    /// that holds every pixel exactly. Each row is filtered as `filter_stream` picks.
    ///
    /// `meta.icc` goes into `iCCP`, `meta.dpi` into `pHYs` and `meta.exif`
    /// into `eXIf`. An RGB profile keeps grey pixels in an RGB colour type; a
    /// grey profile on colour pixels, or any other colour space, is not written.
    ///
    /// An animation makes an APNG, whose first frame is all that other readers show.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let buffer = image.buffer.to_format(PixelFormat::Rgba8)?;
        let animation = match &image.sequence {
            Some(Sequence::Animation(animation)) => Some(animation),
            _ => None,
        };
        encode_rgba8(
            buffer.width,
            buffer.height,
            &buffer.data,
            &image.meta,
            animation,
        )
    }
}

/// `Corrupt("png: pixel data size mismatch")` if `data.len() != width * height * 4`.
pub(crate) fn encode_rgba8(
    width: u32,
    height: u32,
    data: &[u8],
    meta: &Metadata,
    animation: Option<&Animation>,
) -> Result<Vec<u8>> {
    let expected = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8)
        .ok_or(Error::Corrupt("png: pixel data size mismatch"))?;
    if data.len() != expected {
        return Err(Error::Corrupt("png: pixel data size mismatch"));
    }

    let mut frames = Vec::new();
    if let Some(animation) = animation {
        animation.check(width, height)?;
        for frame in &animation.frames {
            frames.push((frame, frame.buffer.to_format(PixelFormat::Rgba8)?));
        }
    }
    let (mut colour_type, mut channels) =
        frames.iter().fold(colour_type(data), |both, (_, buffer)| {
            match colour_type(&buffer.data) {
                one if one.0 | both.0 == both.0 => both,
                one if one.0 | both.0 == one.0 => one,
                // Grey with transparency and opaque colours.
                _ => (6, &[0, 1, 2, 3]),
            }
        });
    let grey = colour_type & 2 == 0;
    let icc = match meta.icc_colour_space().as_ref() {
        Some(b"RGB ") => {
            if grey {
                (colour_type, channels) = if colour_type == 0 {
                    (2, &[0, 1, 2][..])
                } else {
                    (6, &[0, 1, 2, 3][..])
                };
            }
            meta.icc.as_deref()
        }
        Some(b"GRAY") if grey => meta.icc.as_deref(),
        _ => None,
    };
    let stream = |width: u32, height: u32, data: &[u8]| {
        let mut pixels = Vec::with_capacity(data.len() / 4 * channels.len());
        for pixel in data.chunks_exact(4) {
            pixels.extend(channels.iter().map(|&c| pixel[c]));
        }
        let row_len = width as usize * channels.len();
        compress(&filter_stream(
            &pixels,
            row_len,
            height as usize,
            channels.len(),
        ))
    };

    let mut ihdr = [0u8; 13];
    ihdr[..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = colour_type;
    // bytes 10..13 stay 0: compression, filter method, interlace

    let mut out = Vec::new();
    out.extend_from_slice(&PNG_SIGNATURE);
    write_chunk(&mut out, *b"IHDR", &ihdr)?;
    if let Some(profile) = icc {
        let mut iccp = b"ICC Profile\0\0".to_vec();
        iccp.extend(compress_to_vec_zlib(profile, ZLIB_COMPRESSION_LEVEL));
        write_chunk(&mut out, *b"iCCP", &iccp)?;
    }
    if let Some((x, y)) = meta.dpi.filter(|&(x, y)| x >= 0.5 && y >= 0.5) {
        // dpi / 0.0254 pixels per metre, unit 1 = metre.
        let per_metre =
            |dpi: f32| (f64::from(dpi) / 0.0254).round().min(f64::from(i32::MAX)) as u32;
        let mut phys = [1u8; 9];
        phys[..4].copy_from_slice(&per_metre(x).to_be_bytes());
        phys[4..8].copy_from_slice(&per_metre(y).to_be_bytes());
        write_chunk(&mut out, *b"pHYs", &phys)?;
    }
    if let Some(exif) = meta.exif.as_deref() {
        write_chunk(&mut out, *b"eXIf", exif)?;
    }
    if let Some(animation) = animation {
        let count = frames.len() as u32 + 1;
        let control = [count.to_be_bytes(), animation.plays.to_be_bytes()].concat();
        write_chunk(&mut out, *b"acTL", &control)?;
        let control = frame_control(0, [width, height, 0, 0], animation.delay);
        write_chunk(&mut out, *b"fcTL", &control)?;
    }
    write_chunk(&mut out, *b"IDAT", &stream(width, height, data))?;
    // `fcTL` and `fdAT` chunks are numbered together.
    for (number, (frame, buffer)) in (1u32..).step_by(2).zip(&frames) {
        let &&Frame { x, y, delay, .. } = frame;
        let control = frame_control(number, [buffer.width, buffer.height, x, y], delay);
        write_chunk(&mut out, *b"fcTL", &control)?;
        let mut data = (number + 1).to_be_bytes().to_vec();
        data.extend(stream(buffer.width, buffer.height, &buffer.data));
        write_chunk(&mut out, *b"fdAT", &data)?;
    }
    write_chunk(&mut out, *b"IEND", &[])?;
    Ok(out)
}

/// The data of an `fcTL` chunk for a frame at `[width, height, x, y]` that replaces what is
/// there and stays.
fn frame_control(number: u32, place: [u32; 4], delay: u32) -> Vec<u8> {
    // Milliseconds as a fraction of two 16-bit numbers.
    let (mut time, mut parts) = (delay, 1000u16);
    while time > u32::from(u16::MAX) && parts > 1 {
        time /= 10;
        parts /= 10;
    }
    let time = time.min(u32::from(u16::MAX)) as u16;
    let mut data = number.to_be_bytes().to_vec();
    data.extend(place.iter().flat_map(|value| value.to_be_bytes()));
    data.extend(time.to_be_bytes());
    data.extend(parts.to_be_bytes());
    data.extend([0, 0]);
    data
}

/// The PNG colour type for RGBA `data` and the RGBA channels it keeps:
/// grey (0) when R = G = B everywhere, RGB (2) when every alpha is 255.
pub(crate) fn colour_type(data: &[u8]) -> (u8, &'static [usize]) {
    let opaque = data.chunks_exact(4).all(|p| p[3] == 255);
    let grey = data.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]);
    match (grey, opaque) {
        (true, true) => (0, &[0]),
        (true, false) => (4, &[0, 3]),
        (false, true) => (2, &[0, 1, 2]),
        (false, false) => (6, &[0, 1, 2, 3]),
    }
}

/// `height` rows of `row_len` bytes, each prefixed by the filter (None, Sub, Up,
/// Average, Paeth) whose output has the smallest sum of absolute signed bytes,
/// as libpng picks; the lowest filter number wins a tie.
pub(crate) fn filter_stream(pixels: &[u8], row_len: usize, height: usize, bpp: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity((row_len + 1) * height);
    let zeros = vec![0; row_len];
    let mut best = vec![0; row_len];
    let mut candidate = vec![0; row_len];
    for y in 0..height {
        let row = &pixels[y * row_len..(y + 1) * row_len];
        let prev = if y == 0 {
            &zeros[..]
        } else {
            &pixels[(y - 1) * row_len..y * row_len]
        };
        let mut best_filter = 0;
        let mut best_cost = u64::MAX;
        for filter in 0..5 {
            filter_row(filter, row, prev, bpp, &mut candidate);
            let cost: u64 = candidate
                .iter()
                .map(|&b| u64::from((b as i8).unsigned_abs()))
                .sum();
            if cost < best_cost {
                best_cost = cost;
                best_filter = filter;
                std::mem::swap(&mut best, &mut candidate);
            }
        }
        out.push(best_filter);
        out.extend_from_slice(&best);
    }
    out
}

/// Writes `row` filtered with `filter` (0–4) into `out`; `prev` is the row above
/// (zeros for the first row) and `bpp` the left-neighbour distance in bytes.
pub(crate) fn filter_row(filter: u8, row: &[u8], prev: &[u8], bpp: usize, out: &mut [u8]) {
    match filter {
        0 => out.copy_from_slice(row),
        1 => subtract(row, prev, bpp, out, |a, _, _| a),
        2 => subtract(row, prev, bpp, out, |_, b, _| b),
        3 => subtract(row, prev, bpp, out, |a, b, _| {
            ((u16::from(a) + u16::from(b)) / 2) as u8
        }),
        _ => subtract(row, prev, bpp, out, paeth),
    }
}

/// `out[i] = row[i] - predictor(left, above, upper left)`; generic so each
/// filter gets its own loop without a per-byte branch on the filter type.
fn subtract(
    row: &[u8],
    prev: &[u8],
    bpp: usize,
    out: &mut [u8],
    predictor: impl Fn(u8, u8, u8) -> u8,
) {
    for i in 0..row.len() {
        let a = if i < bpp { 0 } else { row[i - bpp] };
        let c = if i < bpp { 0 } else { prev[i - bpp] };
        out[i] = row[i].wrapping_sub(predictor(a, prev[i], c));
    }
}

/// The filtered rows as a zlib stream: level 6, except for smooth pictures. Their
/// short matches cost more bits than the literals, and level 6 spends most of its
/// time looking for them.
fn compress(filtered: &[u8]) -> Vec<u8> {
    if !is_smooth(filtered) {
        return compress_to_vec_zlib(filtered, ZLIB_COMPRESSION_LEVEL);
    }
    let mut out = Vec::new();
    let mut deflate = CompressorOxide::new(SMOOTH_FLAGS);
    let (status, _) = compress_to_output(&mut deflate, filtered, TDEFLFlush::Finish, |bytes| {
        out.extend_from_slice(bytes);
        true
    });
    debug_assert_eq!(status, TDEFLStatus::Done);
    out
}

/// More than a third of the filtered bytes are ±1 or ±2. Two-level pictures have
/// only ±1 there and gain from every match, so some ±2 is needed too.
fn is_smooth(filtered: &[u8]) -> bool {
    // At most 255 per chunk, so each sum fits the u8 lanes the compiler vectorizes to.
    let count = |size: u8| -> usize {
        filtered
            .chunks(255)
            .map(|chunk| {
                let is_size = |&b: &u8| u8::from((b as i8).unsigned_abs() == size);
                usize::from(chunk.iter().map(is_size).sum::<u8>())
            })
            .sum()
    };
    let twos = count(2);
    twos > filtered.len() / 64 && count(1) + twos > filtered.len() / 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unfilter::{apply_filter, unfilter};
    use primateria_core::{Image, ImageBuffer};

    fn encode(width: u32, height: u32, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::rgba8(width, height, data).unwrap();
        let obj = Object::Image(Image::new(buffer));
        PngEncoder.encode(&obj, &EncodeOptions::default()).unwrap()
    }

    fn chunk_payload<'a>(png: &'a [u8], fourcc: &[u8; 4]) -> &'a [u8] {
        let mut pos = 8;
        while pos + 8 <= png.len() {
            let len =
                u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
            let kind = &png[pos + 4..pos + 8];
            let start = pos + 8;
            let end = start + len;
            if kind == fourcc {
                return &png[start..end];
            }
            pos = end + 4;
        }
        panic!("chunk not found");
    }

    fn idat_rows(png: &[u8]) -> Vec<u8> {
        miniz_oxide::inflate::decompress_to_vec_zlib(chunk_payload(png, b"IDAT")).unwrap()
    }

    /// Colour type of a one-row image of the given RGBA pixels.
    fn colour_type_of(data: Vec<u8>) -> u8 {
        encode(data.len() as u32 / 4, 1, data)[25]
    }

    #[test]
    fn signature_is_png_signature() {
        let png = encode(1, 1, vec![1, 2, 3, 4]);
        assert_eq!(&png[..8], &PNG_SIGNATURE);
    }

    #[test]
    fn ihdr_fields_are_8_bit_non_interlaced() {
        let png = encode(3, 2, (0..3 * 2 * 4).collect());
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([png[8], png[9], png[10], png[11]]), 13);
        assert_eq!(u32::from_be_bytes([png[16], png[17], png[18], png[19]]), 3);
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 2);
        assert_eq!(png[24], 8, "bit depth");
        assert_eq!(png[25], 6, "colour type: truecolour with alpha");
        assert_eq!(png[26], 0, "compression");
        assert_eq!(png[27], 0, "filter");
        assert_eq!(png[28], 0, "interlace");
    }

    #[test]
    fn one_by_one_rgba_matches_golden_header() {
        // Alpha below 255 keeps colour type 6.
        let png = encode(1, 1, vec![255, 0, 0, 128]);
        // IHDR payload: 00 00 00 01 00 00 00 01 08 06 00 00 00 → CRC 0x1f15c489.
        assert_eq!(&png[29..33], &[0x1F, 0x15, 0xC4, 0x89]);
        // The IDAT length field follows the IHDR CRC; its fourcc is 4 bytes later.
        assert_eq!(&png[37..41], b"IDAT");
    }

    #[test]
    fn single_idat_and_iend_terminate() {
        let png = encode(2, 2, vec![0; 16]);
        let count = |needle: &[u8]| {
            png.windows(needle.len())
                .filter(|window| *window == needle)
                .count()
        };
        assert_eq!(count(b"IDAT"), 1);
        assert_eq!(count(b"IEND"), 1);
        assert_eq!(&png[png.len() - 12..png.len() - 8], &[0, 0, 0, 0]);
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        assert_eq!(&png[png.len() - 4..], &0xAE42_6082u32.to_be_bytes());
    }

    #[test]
    fn idat_holds_the_filtered_rows() {
        let (width, height) = (3u32, 2u32);
        let data: Vec<u8> = (0..width * height * 4).map(|i| i as u8).collect();
        let raw = idat_rows(&encode(width, height, data.clone()));
        assert_eq!(raw, filter_stream(&data, 12, 2, 4));
        assert_eq!(unfilter(&raw, 12, 2, 4).unwrap(), data);
    }

    #[test]
    fn opaque_grey_is_colour_type_0() {
        assert_eq!(colour_type_of(vec![7, 7, 7, 255, 9, 9, 9, 255]), 0);
    }

    #[test]
    fn grey_with_alpha_is_colour_type_4() {
        assert_eq!(colour_type_of(vec![7, 7, 7, 255, 9, 9, 9, 128]), 4);
    }

    #[test]
    fn opaque_colour_is_colour_type_2() {
        assert_eq!(colour_type_of(vec![7, 8, 9, 255, 9, 9, 9, 255]), 2);
    }

    #[test]
    fn colour_with_alpha_is_colour_type_6() {
        assert_eq!(colour_type_of(vec![7, 8, 9, 255, 9, 9, 9, 0]), 6);
    }

    #[test]
    fn idat_keeps_only_the_channels_of_the_colour_type() {
        let rgb = idat_rows(&encode(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]));
        assert_eq!(unfilter(&rgb, 6, 1, 3).unwrap(), vec![1, 2, 3, 4, 5, 6]);
        let grey_alpha = idat_rows(&encode(2, 1, vec![1, 1, 1, 10, 2, 2, 2, 20]));
        assert_eq!(unfilter(&grey_alpha, 4, 1, 2).unwrap(), vec![1, 10, 2, 20]);
        let grey = idat_rows(&encode(2, 1, vec![1, 1, 1, 255, 2, 2, 2, 255]));
        assert_eq!(unfilter(&grey, 2, 1, 1).unwrap(), vec![1, 2]);
    }

    /// `[10, 20, 30]` over `[1, 2, 3]`, one byte per pixel.
    fn filtered(filter: u8) -> Vec<u8> {
        let mut out = vec![0; 3];
        filter_row(filter, &[10, 20, 30], &[1, 2, 3], 1, &mut out);
        out
    }

    #[test]
    fn filter_none_copies() {
        assert_eq!(filtered(0), vec![10, 20, 30]);
    }

    #[test]
    fn filter_sub_subtracts_the_left_byte() {
        assert_eq!(filtered(1), vec![10, 10, 10]);
    }

    #[test]
    fn filter_up_subtracts_the_byte_above() {
        assert_eq!(filtered(2), vec![9, 18, 27]);
    }

    #[test]
    fn filter_average_subtracts_the_floored_mean() {
        // floor((0 + 1) / 2) = 0, floor((10 + 2) / 2) = 6, floor((20 + 3) / 2) = 11.
        assert_eq!(filtered(3), vec![10, 14, 19]);
    }

    #[test]
    fn filter_paeth_subtracts_the_paeth_predictor() {
        // Predictors: b = 1, then a = 10, then a = 20.
        assert_eq!(filtered(4), vec![9, 10, 10]);
    }

    #[test]
    fn every_filter_round_trips_through_unfilter() {
        let row: Vec<u8> = (0..24u32).map(|i| (i * 97 % 251) as u8).collect();
        let prev: Vec<u8> = (0..24u32).map(|i| (i * 31 % 253) as u8).collect();
        for bpp in 1..=4 {
            for filter in 0..5 {
                let mut out = vec![0; row.len()];
                filter_row(filter, &row, &prev, bpp, &mut out);
                let mut back = vec![0; row.len()];
                apply_filter(filter, &mut back, &out, Some(&prev), bpp).unwrap();
                assert_eq!(back, row, "filter {filter}, bpp {bpp}");
            }
        }
    }

    #[test]
    fn heuristic_picks_sub_for_a_horizontal_ramp() {
        // Above the first row is zeros, so Paeth equals Sub and the lower number wins.
        let pixels: Vec<u8> = (0..16).map(|i| i * 10).collect();
        let out = filter_stream(&pixels, 16, 1, 1);
        assert_eq!(out[0], 1);
        assert_eq!(&out[2..], &[10; 15]);
    }

    #[test]
    fn heuristic_picks_up_for_a_repeated_row() {
        let row = [200, 3, 90, 17, 250, 64];
        let out = filter_stream(&[row, row].concat(), 6, 2, 3);
        assert_eq!(out[7], 2);
        assert_eq!(&out[8..], &[0; 6]);
    }

    #[test]
    fn heuristic_keeps_none_on_a_tie() {
        assert_eq!(filter_stream(&[0; 4], 4, 1, 1), vec![0; 5]);
    }

    /// Length of the `IDAT` of an opaque grey image next to that of level 6 on the same rows.
    fn idat_and_level_6(width: u32, height: u32, grey: impl Fn(u32, u32) -> u8) -> (usize, usize) {
        let pixels: Vec<u8> = (0..width * height)
            .map(|i| grey(i % width, i / width))
            .collect();
        let rgba = pixels.iter().flat_map(|&v| [v, v, v, 255]).collect();
        let png = encode(width, height, rgba);
        let rows = idat_rows(&png);
        let back = unfilter(&rows, width as usize, height as usize, 1).unwrap();
        assert_eq!(back, pixels);
        let level_6 = miniz_oxide::deflate::compress_to_vec_zlib(&rows, 6);
        (chunk_payload(&png, b"IDAT").len(), level_6.len())
    }

    /// 0 to 255, without a pattern.
    fn noise(x: u32, y: u32) -> u32 {
        let mixed = (x + (y << 16)).wrapping_mul(2_654_435_761);
        (mixed ^ (mixed >> 15)).wrapping_mul(2_246_822_519) >> 24
    }

    #[test]
    fn smooth_picture_is_smaller_than_at_level_6() {
        let (idat, level_6) =
            idat_and_level_6(256, 256, |x, y| (x / 3 + y / 4 + noise(x, y) % 4) as u8);
        assert!(idat < level_6, "{idat} bytes, level 6 {level_6}");
    }

    #[test]
    fn few_levels_and_flat_pictures_stay_at_level_6() {
        let bilevel = idat_and_level_6(256, 256, |x, y| if noise(x, y) < 128 { 255 } else { 0 });
        assert_eq!(bilevel.0, bilevel.1);
        let flat = idat_and_level_6(256, 256, |_, _| 90);
        assert_eq!(flat.0, flat.1);
    }

    #[test]
    fn encode_is_deterministic() {
        let first = encode(4, 4, (0..64).collect());
        let second = encode(4, 4, (0..64).collect());
        assert_eq!(first, second);
    }

    #[test]
    fn rejects_rgb8_buffer_with_an_extra_byte() {
        let buffer = ImageBuffer {
            width: 1,
            height: 1,
            format: PixelFormat::Rgb8,
            data: vec![1, 2, 3, 4],
        };
        let obj = Object::Image(Image::new(buffer));
        let err = PngEncoder
            .encode(&obj, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("image buffer: size mismatch")));
    }

    #[test]
    fn rgb8_is_written_like_opaque_rgba8() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Rgb8, vec![1, 2, 3]).unwrap();
        let obj = Object::Image(Image::new(buffer));
        let png = PngEncoder.encode(&obj, &EncodeOptions::default()).unwrap();
        assert_eq!(png, encode(1, 1, vec![1, 2, 3, 255]));
        assert_eq!(png[25], 2);
    }

    #[test]
    fn gray8_is_written_as_colour_type_0() {
        let buffer = ImageBuffer::new(2, 1, PixelFormat::Gray8, vec![5, 6]).unwrap();
        let obj = Object::Image(Image::new(buffer));
        let png = PngEncoder.encode(&obj, &EncodeOptions::default()).unwrap();
        assert_eq!(png[25], 0);
        assert_eq!(unfilter(&idat_rows(&png), 2, 1, 1).unwrap(), vec![5, 6]);
    }
}
