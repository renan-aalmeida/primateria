//! PNG decoder: 8-bit, all colour types, non-interlaced.

use midas_core::{Decoder, Error, Image, ImageBuffer, Limits, Object, Result};

use crate::encoder::PNG_SIGNATURE;
use crate::reader::ChunkReader;
use crate::unfilter::unfilter;

/// Decodes non-interlaced, 8-bit PNGs of every colour type into `Rgba8`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PngDecoder;

impl Decoder for PngDecoder {
    fn decode(&self, input: &[u8], limits: &Limits) -> Result<Object> {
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
        state.finish()
    }
}

struct Header {
    width: u32,
    height: u32,
    colour_type: u8,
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
        if data[12] != 0 {
            return Err(Error::UnsupportedFeature("png: interlace"));
        }
        match bit_depth {
            8 => {}
            16 => return Err(Error::UnsupportedFeature("png: bit depth 16")),
            1 => return Err(Error::UnsupportedFeature("png: bit depth 1")),
            2 => return Err(Error::UnsupportedFeature("png: bit depth 2")),
            4 => return Err(Error::UnsupportedFeature("png: bit depth 4")),
            _ => return Err(Error::Corrupt("png: invalid bit depth")),
        }
        match colour_type {
            0 | 2 | 3 | 4 | 6 => {}
            _ => return Err(Error::Corrupt("png: invalid colour type")),
        }
        Ok(Header {
            width,
            height,
            colour_type,
        })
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

struct State {
    header: Header,
    palette: Option<Vec<u8>>,
    transparency: Option<Vec<u8>>,
    idat: Vec<u8>,
    saw_idat: bool,
    idat_ended: bool,
    saw_iend: bool,
}

impl State {
    fn new(header: Header) -> Self {
        State {
            header,
            palette: None,
            transparency: None,
            idat: Vec::new(),
            saw_idat: false,
            idat_ended: false,
            saw_iend: false,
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
            0 => {
                if data.len() != 2 || data[0] != 0 {
                    return Err(Error::Corrupt("png: invalid trns"));
                }
            }
            2 => {
                if data.len() != 6 || data[0] != 0 || data[2] != 0 || data[4] != 0 {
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

    fn finish(self) -> Result<Object> {
        if !self.saw_idat {
            return Err(Error::Corrupt("png: missing IDAT"));
        }
        if self.header.colour_type == 3 && self.palette.is_none() {
            return Err(Error::Corrupt("png: missing palette"));
        }

        let width = self.header.width as usize;
        let height = self.header.height as usize;
        let channels = self.header.channels();
        let row_len = width
            .checked_mul(channels)
            .ok_or(Error::Corrupt("png: image too large"))?;
        let expected = row_len
            .checked_add(1)
            .and_then(|stride| stride.checked_mul(height))
            .ok_or(Error::Corrupt("png: image too large"))?;

        let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&self.idat, expected)
            .map_err(|_| Error::Corrupt("png: corrupt deflate stream"))?;
        if raw.len() != expected {
            return Err(Error::Corrupt("png: unexpected decompressed size"));
        }

        let pixels = unfilter(&raw, width, height, channels)?;
        let pixel_count = width
            .checked_mul(height)
            .ok_or(Error::Corrupt("png: image too large"))?;
        let rgba = self.expand(&pixels, channels, pixel_count)?;

        let buffer = ImageBuffer::rgba8(self.header.width, self.header.height, rgba)?;
        Ok(Object::Image(Image::new(buffer)))
    }

    fn expand(&self, pixels: &[u8], channels: usize, pixel_count: usize) -> Result<Vec<u8>> {
        let capacity = pixel_count
            .checked_mul(4)
            .ok_or(Error::Corrupt("png: image too large"))?;
        let mut rgba = Vec::with_capacity(capacity);
        let palette = self.palette.as_deref();
        let transparency = self.transparency.as_deref();

        for pixel in pixels.chunks_exact(channels) {
            match self.header.colour_type {
                0 => {
                    let value = pixel[0];
                    let alpha = if transparency.and_then(|t| t.get(1)).copied() == Some(value) {
                        0
                    } else {
                        255
                    };
                    rgba.extend_from_slice(&[value, value, value, alpha]);
                }
                2 => {
                    let matches_key = transparency.is_some_and(|t| {
                        t.len() == 6 && t[1] == pixel[0] && t[3] == pixel[1] && t[5] == pixel[2]
                    });
                    let alpha = if matches_key { 0 } else { 255 };
                    rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], alpha]);
                }
                3 => {
                    let index = pixel[0] as usize;
                    let palette = palette.ok_or(Error::Corrupt("png: missing palette"))?;
                    let start = index * 3;
                    let entry = palette
                        .get(start..start + 3)
                        .ok_or(Error::Corrupt("png: palette index out of range"))?;
                    let alpha = transparency
                        .and_then(|t| t.get(index))
                        .copied()
                        .unwrap_or(255);
                    rgba.extend_from_slice(&[entry[0], entry[1], entry[2], alpha]);
                }
                4 => {
                    rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
                }
                _ => rgba.extend_from_slice(pixel),
            }
        }
        Ok(rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::write_chunk;
    use midas_core::Decoder;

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
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(raw, 6);
        let mut chunks: Vec<(&[u8; 4], &[u8])> = Vec::new();
        if let Some(palette) = palette {
            chunks.push((b"PLTE", palette));
        }
        if let Some(trns) = trns {
            chunks.push((b"tRNS", trns));
        }
        chunks.push((b"IDAT", &compressed));
        chunks.push((b"IEND", &[]));
        assemble(width, height, 8, colour_type, 0, &chunks)
    }

    fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = PngDecoder.decode(png, &Limits::default()).expect("decode");
        let image = object.as_image().expect("image object");
        (
            image.buffer.width,
            image.buffer.height,
            image.buffer.data.clone(),
        )
    }

    fn error(png: &[u8]) -> Error {
        PngDecoder
            .decode(png, &Limits::default())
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

    #[test]
    fn forbidden_bit_depths_are_unsupported() {
        for (depth, message) in [
            (16u8, "png: bit depth 16"),
            (4, "png: bit depth 4"),
            (2, "png: bit depth 2"),
            (1, "png: bit depth 1"),
        ] {
            let png = assemble(1, 1, depth, 0, 0, &[(b"IDAT", &[]), (b"IEND", &[])]);
            match error(&png) {
                Error::UnsupportedFeature(feature) => assert_eq!(feature, message),
                other => panic!("expected UnsupportedFeature({message}), got {other:?}"),
            }
        }
    }

    #[test]
    fn interlace_is_unsupported() {
        let png = assemble(1, 1, 8, 0, 1, &[(b"IDAT", &[]), (b"IEND", &[])]);
        assert!(matches!(
            error(&png),
            Error::UnsupportedFeature("png: interlace")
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
