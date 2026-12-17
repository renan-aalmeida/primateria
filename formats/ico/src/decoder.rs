//! ICO/CUR decoder: picks one directory entry and decodes its PNG or DIB.

use primateria_core::{
    ColorSpace, DecodeContext, Decoder, Error, FormatId, Image, ImageBuffer, Limits, Object,
    PixelFormat, Result,
};

use crate::dir::{self, Entry};

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// `BITMAPINFOHEADER`.
const DIB_HEADER_LEN: usize = 40;
const TRUNCATED: Error = Error::Corrupt("ico: truncated data");

/// Decodes the best entry of an ICO or CUR file into `Rgba8`.
///
/// The best entry has the largest area (a stored 0 means 256), then the
/// highest bit depth, then comes first. A cursor's hotspot is ignored. A PNG
/// payload goes to the registered PNG decoder (`UnsupportedFeature("nested
/// image")` without one); anything else is a `BI_RGB` DIB of 1, 4, 8, 24 or
/// 32 bpp with an AND mask, which a 32-bpp DIB whose alpha channel is not all
/// 0 may leave out or cut short.
#[derive(Debug, Default, Clone, Copy)]
pub struct IcoDecoder;

impl Decoder for IcoDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        let (kind, count) = dir::header(input).ok_or(Error::Corrupt("ico: bad header"))?;
        let entry = dir::entries(input, kind, count)
            .ok_or(Error::Corrupt("ico: truncated directory"))?
            .reduce(|best, entry| {
                if key(&entry) > key(&best) {
                    entry
                } else {
                    best
                }
            })
            .ok_or(Error::Corrupt("ico: bad header"))?;
        let payload = entry.payload(input).ok_or(TRUNCATED)?;
        if payload.starts_with(PNG_SIGNATURE) {
            decode_png(payload, ctx)
        } else {
            decode_dib(payload, ctx.limits())
        }
    }
}

fn key(entry: &Entry) -> (u32, u16) {
    (entry.area(), entry.bit_count)
}

/// The nested decoder's object, its image converted to `Rgba8`.
fn decode_png<'a>(payload: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
    let mut object = ctx.decode_nested(FormatId::Png, payload)?;
    if let Object::Image(image) = &mut object {
        if image.buffer.format != PixelFormat::Rgba8 {
            image.buffer = image.buffer.to_format(PixelFormat::Rgba8)?.into_owned();
            if image.color == ColorSpace::Gray {
                image.color = ColorSpace::Srgb;
            }
        }
    }
    Ok(object)
}

/// A `BITMAPINFOHEADER` whose height counts the XOR and AND bitmaps, the
/// palette, bottom-up XOR rows and the 1-bpp AND mask, rows padded to 4 bytes.
fn decode_dib(dib: &[u8], limits: &Limits) -> Result<Object<'static>> {
    let header = dib.get(..DIB_HEADER_LEN).ok_or(TRUNCATED)?;
    let header_len = le32(header, 0);
    let width = u32::try_from(le32(header, 4) as i32);
    let height = u32::try_from(le32(header, 8) as i32).map(|height| height / 2);
    let (Ok(width), Ok(height)) = (width, height) else {
        return Err(Error::Corrupt("ico: negative DIB size"));
    };
    let planes = u16::from_le_bytes([header[12], header[13]]);
    let bit_count = u16::from_le_bytes([header[14], header[15]]);
    let compression = le32(header, 16);
    let colors_used = le32(header, 32);

    if (header_len as usize) < DIB_HEADER_LEN {
        return Err(Error::Corrupt("ico: invalid DIB header size"));
    }
    if planes != 1 {
        return Err(Error::Corrupt("ico: invalid planes"));
    }
    if compression != 0 {
        return Err(Error::UnsupportedFeature("ico: DIB compression"));
    }
    match bit_count {
        1 | 4 | 8 | 24 | 32 => {}
        2 | 16 => return Err(Error::UnsupportedFeature("ico: DIB bit depth")),
        _ => return Err(Error::Corrupt("ico: invalid bit depth")),
    }
    limits.check_dimensions(width, height)?;

    let palette_len = match (bit_count, colors_used) {
        (24 | 32, _) => 0,
        (_, 0) => 1 << bit_count,
        (_, used) if used <= 1 << bit_count => used as usize,
        _ => return Err(Error::Corrupt("ico: invalid palette size")),
    };
    let (w, h) = (width as usize, height as usize);
    let xor_stride = w
        .checked_mul(usize::from(bit_count))
        .ok_or(TRUNCATED)?
        .div_ceil(32)
        * 4;
    let mask_stride = w.div_ceil(32) * 4;
    let mut rest = dib.get(header_len as usize..).ok_or(TRUNCATED)?;
    let palette = take(&mut rest, Some(palette_len * 4))?;
    let xor = take(&mut rest, xor_stride.checked_mul(h))?;
    // Checked only where it is used: 32-bpp alpha can stand in for it.
    let mask = take(&mut rest, mask_stride.checked_mul(h));

    let total = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8).ok_or(TRUNCATED)?;
    let mut rgba = vec![0u8; total];
    for (dest, src) in rgba
        .chunks_exact_mut(w * 4)
        .rev()
        .zip(xor.chunks_exact(xor_stride))
    {
        for (x, pixel) in dest.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = match bit_count {
                24 => [src[x * 3 + 2], src[x * 3 + 1], src[x * 3], 255],
                32 => [src[x * 4 + 2], src[x * 4 + 1], src[x * 4], src[x * 4 + 3]],
                bits => {
                    let bits = usize::from(bits);
                    let bit = x * bits;
                    let index = (src[bit / 8] >> (8 - bits - bit % 8)) & ((1u16 << bits) - 1) as u8;
                    let start = usize::from(index) * 4;
                    let bgr = palette
                        .get(start..start + 3)
                        .ok_or(Error::Corrupt("ico: palette index out of range"))?;
                    [bgr[2], bgr[1], bgr[0], 255]
                }
            };
        }
    }

    // A 32-bpp DIB with an all-zero alpha channel predates alpha: use the mask.
    if bit_count != 32 || rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
        let mask = mask?;
        for (dest, bits) in rgba
            .chunks_exact_mut(w * 4)
            .rev()
            .zip(mask.chunks_exact(mask_stride))
        {
            for (x, pixel) in dest.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let transparent = (bits[x / 8] >> (7 - x % 8)) & 1 == 1;
                pixel[3] = if transparent { 0 } else { 255 };
            }
        }
    }

    let buffer = ImageBuffer::rgba8(width, height, rgba)?;
    Ok(Object::Image(Image::new(buffer)))
}

/// Splits `len` bytes off the front of `rest`; `TRUNCATED` when there are fewer
/// or `len` overflowed.
fn take<'a>(rest: &mut &'a [u8], len: Option<usize>) -> Result<&'a [u8]> {
    let (head, tail) = len
        .and_then(|len| rest.split_at_checked(len))
        .ok_or(TRUNCATED)?;
    *rest = tail;
    Ok(head)
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture_gen::{container, dib};

    fn decode_with(bytes: &[u8], limits: &Limits) -> Result<ImageBuffer> {
        let object = IcoDecoder.decode(bytes, &DecodeContext::new(limits))?;
        Ok(object.as_image().expect("image").buffer.clone())
    }

    fn decode(bytes: &[u8]) -> Result<ImageBuffer> {
        decode_with(bytes, &Limits::default())
    }

    /// A 1x1 opaque 32-bpp DIB of `0xRRGGBB`.
    fn dot(rgb: u32) -> Vec<u8> {
        dib(1, 1, 32, &[], |_, _| 0xFF00_0000 | rgb, |_, _| false)
    }

    /// The colour of the entry the decoder picked from `(width, height, bit
    /// count, colour)` directory entries, each with a 1x1 payload.
    fn picked(kind: u16, entries: &[(u8, u8, u16, u32)]) -> [u8; 4] {
        let payloads: Vec<Vec<u8>> = entries.iter().map(|entry| dot(entry.3)).collect();
        let directory: Vec<_> = entries
            .iter()
            .zip(&payloads)
            .map(|(&(w, h, bits, _), payload)| (w, h, [1, bits], payload.as_slice()))
            .collect();
        let buffer = decode(&container(kind, &directory)).expect("decode");
        buffer.data[..4].try_into().unwrap()
    }

    const RED: u32 = 0xFF0000;
    const GREEN: u32 = 0x00FF00;

    #[test]
    fn picks_the_largest_area_over_a_higher_bit_depth() {
        assert_eq!(
            picked(1, &[(16, 16, 32, RED), (32, 32, 1, GREEN)]),
            [0, 255, 0, 255]
        );
        assert_eq!(
            picked(1, &[(32, 32, 1, GREEN), (16, 16, 32, RED)]),
            [0, 255, 0, 255]
        );
    }

    #[test]
    fn zero_in_the_directory_means_256() {
        assert_eq!(
            picked(1, &[(255, 255, 32, RED), (0, 0, 32, GREEN)]),
            [0, 255, 0, 255]
        );
        assert_eq!(
            picked(1, &[(0, 255, 32, GREEN), (255, 255, 32, RED)]),
            [0, 255, 0, 255]
        );
    }

    #[test]
    fn equal_areas_pick_the_higher_bit_depth_then_the_first() {
        assert_eq!(
            picked(1, &[(32, 16, 24, RED), (16, 32, 32, GREEN)]),
            [0, 255, 0, 255]
        );
        assert_eq!(
            picked(1, &[(32, 32, 32, RED), (32, 32, 32, GREEN)]),
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn cursor_hotspot_is_not_a_bit_depth() {
        // The second entry's hotspot y (in the bit-count field) is larger.
        assert_eq!(
            picked(2, &[(32, 32, 1, RED), (32, 32, 30, GREEN)]),
            [255, 0, 0, 255]
        );
    }

    fn two_pixels(bit_count: u16, alpha: [u32; 2], mask: [bool; 2]) -> Vec<u8> {
        let payload = dib(
            2,
            1,
            bit_count,
            &[],
            |x, _| alpha[x as usize] << 24 | 0x102030,
            |x, _| mask[x as usize],
        );
        container(1, &[(2, 1, [1, bit_count], &payload)])
    }

    fn alphas(bytes: &[u8]) -> [u8; 2] {
        let buffer = decode(bytes).expect("decode");
        [buffer.data[3], buffer.data[7]]
    }

    #[test]
    fn alpha_channel_wins_over_the_mask_at_32_bpp() {
        assert_eq!(alphas(&two_pixels(32, [10, 200], [true, false])), [10, 200]);
    }

    #[test]
    fn all_zero_alpha_at_32_bpp_falls_back_to_the_mask() {
        let bytes = two_pixels(32, [0, 0], [true, false]);
        assert_eq!(alphas(&bytes), [0, 255]);
        assert_eq!(&decode(&bytes).unwrap().data[4..7], &[0x10, 0x20, 0x30]);
    }

    #[test]
    fn mask_sets_alpha_below_32_bpp() {
        assert_eq!(alphas(&two_pixels(24, [0, 0], [true, false])), [0, 255]);
        assert_eq!(alphas(&two_pixels(24, [0, 0], [false, true])), [255, 0]);
    }

    #[test]
    fn rows_are_bottom_up() {
        let payload = dib(
            1,
            2,
            24,
            &[],
            |_, y| if y == 0 { RED } else { GREEN },
            |_, y| y == 1,
        );
        let buffer = decode(&container(1, &[(1, 2, [1, 24], &payload)])).unwrap();
        assert_eq!(buffer.data, [255, 0, 0, 255, 0, 255, 0, 0]);
    }

    /// One 2x1 entry whose DIB is patched by `edit` after it is built.
    fn patched(bit_count: u16, edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let palette = [[1, 2, 3], [4, 5, 6]];
        let used = if bit_count <= 8 { &palette[..] } else { &[] };
        let mut payload = dib(2, 1, bit_count, used, |x, _| x, |_, _| false);
        edit(&mut payload);
        container(1, &[(2, 1, [1, bit_count], &payload)])
    }

    #[test]
    fn compressed_dib_is_unsupported() {
        for compression in [1u8, 2, 3, 4, 5] {
            let bytes = patched(8, |dib| dib[16] = compression);
            assert!(matches!(
                decode(&bytes),
                Err(Error::UnsupportedFeature("ico: DIB compression"))
            ));
        }
    }

    #[test]
    fn rare_bit_depths_are_unsupported_and_others_corrupt() {
        for bits in [2u8, 16] {
            assert!(matches!(
                decode(&patched(8, |dib| dib[14] = bits)),
                Err(Error::UnsupportedFeature("ico: DIB bit depth"))
            ));
        }
        for bits in [0u8, 3, 7, 33] {
            assert!(matches!(
                decode(&patched(8, |dib| dib[14] = bits)),
                Err(Error::Corrupt("ico: invalid bit depth"))
            ));
        }
    }

    type Edit = fn(&mut Vec<u8>);

    #[test]
    fn malformed_dib_headers_are_corrupt() {
        let cases: [(Edit, &str); 5] = [
            (|dib| dib[0] = 39, "ico: invalid DIB header size"),
            (|dib| dib[12] = 2, "ico: invalid planes"),
            (|dib| dib[7] = 0x80, "ico: negative DIB size"),
            (|dib| dib[11] = 0x80, "ico: negative DIB size"),
            (|dib| dib[32] = 3, "ico: invalid palette size"),
        ];
        for (edit, message) in cases {
            match decode(&patched(1, edit)) {
                Err(Error::Corrupt(found)) => assert_eq!(found, message),
                other => panic!("expected Corrupt({message}), got {other:?}"),
            }
        }
    }

    #[test]
    fn palette_index_past_the_palette_is_corrupt() {
        let payload = dib(2, 1, 8, &[[1, 2, 3], [4, 5, 6]], |x, _| x * 2, |_, _| false);
        let bytes = container(1, &[(2, 1, [1, 8], &payload)]);
        assert!(matches!(
            decode(&bytes),
            Err(Error::Corrupt("ico: palette index out of range"))
        ));
    }

    /// `two_pixels` with pixel 0 masked, its 4-byte AND mask row cut to `kept`
    /// bytes inside the payload, so the directory still matches.
    fn short_mask(bit_count: u16, alpha: [u32; 2], kept: usize) -> Vec<u8> {
        let pixel = |x: u32, _| alpha[x as usize] << 24 | 0x102030;
        let mut payload = dib(2, 1, bit_count, &[], pixel, |x, _| x == 0);
        payload.truncate(payload.len() - 4 + kept);
        container(1, &[(2, 1, [1, bit_count], &payload)])
    }

    fn is_truncated(bytes: &[u8]) -> bool {
        matches!(decode(bytes), Err(Error::Corrupt("ico: truncated data")))
    }

    #[test]
    fn mask_is_optional_when_32_bpp_alpha_is_present() {
        for kept in [0, 2, 4] {
            let bytes = short_mask(32, [10, 200], kept);
            assert_eq!(alphas(&bytes), [10, 200], "{kept} mask bytes");
        }
    }

    #[test]
    fn mask_is_required_when_32_bpp_alpha_is_all_zero() {
        for kept in [0, 2] {
            assert!(
                is_truncated(&short_mask(32, [0, 0], kept)),
                "{kept} mask bytes"
            );
        }
        assert_eq!(alphas(&short_mask(32, [0, 0], 4)), [0, 255]);
    }

    #[test]
    fn mask_is_required_below_32_bpp() {
        for kept in [0, 2] {
            assert!(
                is_truncated(&short_mask(24, [0, 0], kept)),
                "{kept} mask bytes"
            );
        }
        assert_eq!(alphas(&short_mask(24, [0, 0], 4)), [0, 255]);
    }

    #[test]
    fn missing_pixels_or_header_is_truncated() {
        // Drop the 4-byte mask row and one pixel byte, then cut into the header.
        assert!(is_truncated(&patched(32, |dib| dib.truncate(dib.len() - 5))));
        assert!(is_truncated(&patched(32, |dib| dib.truncate(39))));
    }

    #[test]
    fn bad_container_is_corrupt() {
        assert!(matches!(
            decode(&[0, 0, 3, 0, 1, 0]),
            Err(Error::Corrupt("ico: bad header"))
        ));
        assert!(matches!(
            decode(&[0, 0, 1, 0, 1, 0]),
            Err(Error::Corrupt("ico: truncated directory"))
        ));
        let mut bytes = patched(32, |_| {});
        bytes.pop();
        assert!(matches!(
            decode(&bytes),
            Err(Error::Corrupt("ico: truncated data"))
        ));
    }

    /// A 40-byte DIB header claiming `width` x `height`, with no pixel data.
    fn header_only(width: u32, height: u32) -> Vec<u8> {
        let mut payload = dib(1, 1, 1, &[[0, 0, 0], [9, 9, 9]], |_, _| 0, |_, _| false);
        payload.truncate(40);
        payload[4..8].copy_from_slice(&width.to_le_bytes());
        payload[8..12].copy_from_slice(&(height * 2).to_le_bytes());
        container(1, &[(0, 0, [1, 1], &payload)])
    }

    #[test]
    fn dimensions_are_checked_before_the_data_or_any_allocation() {
        // 20000 x 20000 with no pixel data: the limit, not truncation, fails.
        assert!(matches!(
            decode(&header_only(20_000, 20_000)),
            Err(Error::LimitExceeded("dimension"))
        ));
        let limits = Limits {
            max_pixels: 99,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with(&header_only(10, 10), &limits),
            Err(Error::LimitExceeded("pixels"))
        ));
        assert!(matches!(
            decode(&header_only(0, 1)),
            Err(Error::Corrupt("dimensions: zero"))
        ));
        // A DIB height of 1 holds no image rows once halved.
        assert!(matches!(
            decode(&patched(32, |dib| dib[8] = 1)),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn input_length_is_checked_first() {
        let limits = Limits {
            max_input_bytes: 5,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with(&patched(32, |_| {}), &limits),
            Err(Error::LimitExceeded("input bytes"))
        ));
    }

    #[test]
    fn png_payload_needs_a_registry() {
        let mut payload = PNG_SIGNATURE.to_vec();
        payload.extend_from_slice(&[0; 8]);
        let bytes = container(1, &[(1, 1, [1, 32], &payload)]);
        assert!(matches!(
            decode(&bytes),
            Err(Error::UnsupportedFeature("nested image"))
        ));
    }
}
