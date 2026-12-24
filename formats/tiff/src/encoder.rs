//! Encoder: one deterministic shape, baseline little-endian uncompressed TIFF, with an IFD
//! for each page.

use primateria_core::{
    EncodeOptions, Encoder, Error, Image, ImageBuffer, Metadata, Object, PixelFormat, Result,
    Sequence,
};

const TAG_IMAGE_WIDTH: u16 = 256;
const TAG_IMAGE_LENGTH: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
const TAG_PLANAR_CONFIGURATION: u16 = 284;
const TAG_RESOLUTION_UNIT: u16 = 296;
const TAG_EXTRA_SAMPLES: u16 = 338;
const TAG_ICC_PROFILE: u16 = 34675;

const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;
const TYPE_UNDEFINED: u16 = 7;

#[derive(Debug, Default, Clone, Copy)]
pub struct TiffEncoder;

impl Encoder for TiffEncoder {
    /// Gray input is converted to `Rgb8` (`GrayAlpha8` to `Rgba8`). Any
    /// other `PixelFormat` is
    /// `UnsupportedFeature("tiff: only Rgb8 and Rgba8 input is supported")`,
    /// and a non-image object is `ClassMismatch`.
    ///
    /// `meta.dpi` becomes `XResolution`/`YResolution` in inches and an RGB
    /// `meta.icc` the `ICCProfile` tag; `meta.exif` is not written.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let pages: &[Image] = match &image.sequence {
            Some(Sequence::Pages(pages)) => pages,
            _ => &[],
        };
        let mut out = b"II\x2A\0".to_vec();
        // Where the offset of the next IFD goes.
        let mut link = out.len();
        push_u32(&mut out, 0);
        for image in [image].into_iter().chain(pages) {
            let format = match image.buffer.format {
                PixelFormat::Gray8 => PixelFormat::Rgb8,
                PixelFormat::GrayAlpha8 => PixelFormat::Rgba8,
                other => other,
            };
            let buffer = image.buffer.to_format(format)?;
            if out.len() % 2 == 1 {
                out.push(0);
            }
            let start = u32::try_from(out.len()).map_err(|_| TOO_LARGE)?;
            out[link..link + 4].copy_from_slice(&start.to_le_bytes());
            link = push_page(
                &mut out,
                buffer.width,
                buffer.height,
                buffer.format,
                &buffer.data,
                &image.meta,
            )?;
        }
        Ok(out)
    }
}

const TOO_LARGE: Error = Error::Corrupt("tiff: image too large");

/// Writes an IFD, its data and the pixels at the end of `out`, whose length is even, and
/// gives back where the offset of the next IFD goes.
///
/// `Corrupt("dimensions: zero")`, `Corrupt("tiff: image too large")` or
/// `Corrupt("tiff: pixel data size mismatch")`.
fn push_page(
    out: &mut Vec<u8>,
    width: u32,
    height: u32,
    format: PixelFormat,
    data: &[u8],
    meta: &Metadata,
) -> Result<usize> {
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    let samples = match format {
        PixelFormat::Rgb8 => 3u32,
        PixelFormat::Rgba8 => 4,
        _ => {
            return Err(Error::UnsupportedFeature(
                "tiff: only Rgb8 and Rgba8 input is supported",
            ))
        }
    };
    let pixel_count = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(u64::from(samples)))
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    if pixel_count > u64::from(u32::MAX) {
        return Err(Error::Corrupt("tiff: image too large"));
    }
    let expected = ImageBuffer::expected_len(width, height, format)
        .ok_or(Error::Corrupt("tiff: pixel data size mismatch"))?;
    if data.len() != expected {
        return Err(Error::Corrupt("tiff: pixel data size mismatch"));
    }
    let width_short = u16::try_from(width).map_err(|_| Error::Corrupt("tiff: image too large"))?;
    let height_short =
        u16::try_from(height).map_err(|_| Error::Corrupt("tiff: image too large"))?;
    let pixel_bytes = pixel_count as u32;

    let bits: Vec<u8> = (0..samples).flat_map(|_| 8u16.to_le_bytes()).collect();
    let mut fields = vec![
        Field::inline(TAG_IMAGE_WIDTH, TYPE_SHORT, u32::from(width_short)),
        Field::inline(TAG_IMAGE_LENGTH, TYPE_SHORT, u32::from(height_short)),
        Field::data(TAG_BITS_PER_SAMPLE, TYPE_SHORT, samples, bits),
        Field::inline(TAG_COMPRESSION, TYPE_SHORT, 1),
        Field::inline(TAG_PHOTOMETRIC, TYPE_SHORT, 2),
        // The strip offset is set once the size of the IFD and its data is known.
        Field::inline(TAG_STRIP_OFFSETS, TYPE_LONG, 0),
        Field::inline(TAG_SAMPLES_PER_PIXEL, TYPE_SHORT, samples),
        Field::inline(TAG_ROWS_PER_STRIP, TYPE_LONG, u32::from(height_short)),
        Field::inline(TAG_STRIP_BYTE_COUNTS, TYPE_LONG, pixel_bytes),
    ];
    let dpi = meta.dpi.filter(|&(x, y)| x >= 0.005 && y >= 0.005);
    if let Some((x, y)) = dpi {
        fields.push(Field::data(TAG_X_RESOLUTION, TYPE_RATIONAL, 1, rational(x)));
        fields.push(Field::data(TAG_Y_RESOLUTION, TYPE_RATIONAL, 1, rational(y)));
    }
    fields.push(Field::inline(TAG_PLANAR_CONFIGURATION, TYPE_SHORT, 1));
    if dpi.is_some() {
        fields.push(Field::inline(TAG_RESOLUTION_UNIT, TYPE_SHORT, 2)); // inch
    }
    if samples == 4 {
        fields.push(Field::inline(TAG_EXTRA_SAMPLES, TYPE_SHORT, 2));
    }
    // Photometric 2 is RGB, so only an RGB profile describes it.
    if let Some(profile) = meta
        .icc
        .as_deref()
        .filter(|_| meta.icc_colour_space() == Some(*b"RGB "))
    {
        let count =
            u32::try_from(profile.len()).map_err(|_| Error::Corrupt("tiff: image too large"))?;
        fields.push(Field::data(
            TAG_ICC_PROFILE,
            TYPE_UNDEFINED,
            count,
            profile.to_vec(),
        ));
    }

    // The IFD, then each out-of-line value on a word boundary, then the pixels.
    let too_large = || TOO_LARGE;
    let start = u32::try_from(out.len()).map_err(|_| TOO_LARGE)?;
    let ifd_end = start.checked_add(2 + 12 * fields.len() as u32 + 4);
    let mut data_end = ifd_end.ok_or(TOO_LARGE)?;
    for field in &mut fields {
        if let Some(data) = &field.data {
            field.value = data_end;
            let len = u32::try_from(data.len().next_multiple_of(2)).map_err(|_| too_large())?;
            data_end = data_end.checked_add(len).ok_or_else(too_large)?;
        }
    }
    fields[5].value = data_end;
    let total = data_end.checked_add(pixel_bytes).ok_or_else(too_large)?;
    out.reserve_exact((total - start) as usize);

    push_u16(out, fields.len() as u16);
    for field in &fields {
        push_u16(out, field.tag);
        push_u16(out, field.field_type);
        push_u32(out, field.count);
        push_u32(out, field.value);
    }
    let link = out.len();
    push_u32(out, 0);
    for data in fields.iter().filter_map(|field| field.data.as_deref()) {
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }
    out.extend_from_slice(data);

    debug_assert_eq!(out.len(), total as usize);
    Ok(link)
}

/// One IFD entry; `data` is a value too long for the 4-byte field, and
/// `value` then becomes its offset.
struct Field {
    tag: u16,
    field_type: u16,
    count: u32,
    value: u32,
    data: Option<Vec<u8>>,
}

impl Field {
    fn inline(tag: u16, field_type: u16, value: u32) -> Self {
        Field {
            tag,
            field_type,
            count: 1,
            value,
            data: None,
        }
    }

    fn data(tag: u16, field_type: u16, count: u32, data: Vec<u8>) -> Self {
        Field {
            tag,
            field_type,
            count,
            value: 0,
            data: Some(data),
        }
    }
}

/// `dpi` as a RATIONAL in hundredths.
fn rational(dpi: f32) -> Vec<u8> {
    let hundredths = (f64::from(dpi) * 100.0).round().min(f64::from(u32::MAX)) as u32;
    [hundredths.to_le_bytes(), 100u32.to_le_bytes()].concat()
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::TiffDecoder;
    use primateria_core::{DecodeContext, Decoder, Image, Limits};

    fn encode_image(
        width: u32,
        height: u32,
        format: PixelFormat,
        data: &[u8],
        meta: &Metadata,
    ) -> Result<usize> {
        push_page(&mut Vec::new(), width, height, format, data, meta)
    }

    fn encode_object(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::new(width, height, format, data).expect("buffer");
        let object = Object::Image(Image::new(buffer));
        TiffEncoder
            .encode(&object, &EncodeOptions::default())
            .expect("encode")
    }

    fn entry_value(bytes: &[u8], tag: u16) -> Option<u32> {
        let count = u16::from_le_bytes([bytes[8], bytes[9]]);
        for index in 0..usize::from(count) {
            let base = 10 + index * 12;
            let candidate = u16::from_le_bytes([bytes[base], bytes[base + 1]]);
            if candidate == tag {
                return Some(u32::from_le_bytes([
                    bytes[base + 8],
                    bytes[base + 9],
                    bytes[base + 10],
                    bytes[base + 11],
                ]));
            }
        }
        None
    }

    fn entry_tags(bytes: &[u8]) -> Vec<u16> {
        let count = u16::from_le_bytes([bytes[8], bytes[9]]);
        (0..usize::from(count))
            .map(|index| {
                let base = 10 + index * 12;
                u16::from_le_bytes([bytes[base], bytes[base + 1]])
            })
            .collect()
    }

    /// Independent byte-for-byte picture of the pinned IFD layout.
    fn expected_ifd(entries: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(tag, field_type, count, value) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&field_type.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn expected_rgb8_ifd() -> Vec<u8> {
        expected_ifd(&[
            (256, 3, 1, 2),
            (257, 3, 1, 2),
            (258, 3, 3, 134),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 140),
            (277, 3, 1, 3),
            (278, 4, 1, 2),
            (279, 4, 1, 12),
            (284, 3, 1, 1),
        ])
    }

    fn expected_rgba8_ifd() -> Vec<u8> {
        expected_ifd(&[
            (256, 3, 1, 2),
            (257, 3, 1, 2),
            (258, 3, 4, 146),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 154),
            (277, 3, 1, 4),
            (278, 4, 1, 2),
            (279, 4, 1, 16),
            (284, 3, 1, 1),
            (338, 3, 1, 2),
        ])
    }

    #[test]
    fn writes_exact_rgb8_header_and_ifd() {
        let bytes = encode_object(2, 2, PixelFormat::Rgb8, vec![0; 12]);
        let expected = expected_rgb8_ifd();
        assert_eq!(expected.len(), 134);
        assert_eq!(&bytes[..134], expected.as_slice());
        assert_eq!(&bytes[134..140], &[8, 0, 8, 0, 8, 0]);
        assert_eq!(entry_value(&bytes, TAG_IMAGE_WIDTH), Some(2));
        assert_eq!(entry_value(&bytes, TAG_IMAGE_LENGTH), Some(2));
        assert_eq!(entry_value(&bytes, TAG_COMPRESSION), Some(1));
        assert_eq!(entry_value(&bytes, TAG_PHOTOMETRIC), Some(2));
        assert_eq!(entry_value(&bytes, TAG_PLANAR_CONFIGURATION), Some(1));
        assert_eq!(u32::from_le_bytes(bytes[130..134].try_into().unwrap()), 0);
    }

    #[test]
    fn rgb8_places_bits_at_134_and_pixels_at_140() {
        let pixels: Vec<u8> = (0..12).collect();
        let bytes = encode_object(2, 2, PixelFormat::Rgb8, pixels.clone());
        assert_eq!(entry_value(&bytes, TAG_BITS_PER_SAMPLE), Some(134));
        assert_eq!(entry_value(&bytes, TAG_STRIP_OFFSETS), Some(140));
        assert_eq!(entry_value(&bytes, TAG_STRIP_BYTE_COUNTS), Some(12));
        assert_eq!(bytes.len(), 140 + 12);
        assert_eq!(&bytes[140..], pixels.as_slice());
    }

    #[test]
    fn writes_exact_rgba8_header_and_ifd() {
        let pixels: Vec<u8> = (0..16).collect();
        let bytes = encode_object(2, 2, PixelFormat::Rgba8, pixels.clone());
        let expected = expected_rgba8_ifd();
        assert_eq!(expected.len(), 146);
        assert_eq!(&bytes[..146], expected.as_slice());
        assert_eq!(&bytes[146..154], &[8, 0, 8, 0, 8, 0, 8, 0]);
        assert_eq!(u16::from_le_bytes(bytes[8..10].try_into().unwrap()), 11);
        assert_eq!(entry_value(&bytes, TAG_BITS_PER_SAMPLE), Some(146));
        assert_eq!(entry_value(&bytes, TAG_STRIP_OFFSETS), Some(154));
        assert_eq!(entry_value(&bytes, TAG_SAMPLES_PER_PIXEL), Some(4));
        assert_eq!(entry_value(&bytes, TAG_EXTRA_SAMPLES), Some(2));
        assert_eq!(entry_value(&bytes, TAG_STRIP_BYTE_COUNTS), Some(16));
        assert_eq!(bytes.len(), 154 + 16);
        assert_eq!(&bytes[154..], pixels.as_slice());
    }

    #[test]
    fn entry_tags_are_ascending() {
        let rgb = encode_object(1, 1, PixelFormat::Rgb8, vec![0; 3]);
        assert_eq!(
            entry_tags(&rgb),
            vec![256, 257, 258, 259, 262, 273, 277, 278, 279, 284]
        );
        let rgba = encode_object(1, 1, PixelFormat::Rgba8, vec![0; 4]);
        assert_eq!(
            entry_tags(&rgba),
            vec![256, 257, 258, 259, 262, 273, 277, 278, 279, 284, 338]
        );
    }

    #[test]
    fn rows_are_top_down() {
        let pixels = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let bytes = encode_object(2, 2, PixelFormat::Rgb8, pixels.clone());
        assert_eq!(&bytes[140..], pixels.as_slice());
    }

    #[test]
    fn is_deterministic() {
        let first = encode_object(3, 3, PixelFormat::Rgba8, (0..36).collect());
        let second = encode_object(3, 3, PixelFormat::Rgba8, (0..36).collect());
        assert_eq!(first, second);
    }

    #[test]
    fn gray8_is_written_as_rgb8() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Gray8, vec![7]).expect("buffer");
        let object = Object::Image(Image::new(buffer));
        let bytes = TiffEncoder
            .encode(&object, &EncodeOptions::default())
            .expect("gray encodes");
        assert_eq!(bytes, encode_object(1, 1, PixelFormat::Rgb8, vec![7, 7, 7]));
    }

    #[test]
    fn rejects_zero_dimensions() {
        assert!(matches!(
            encode_image(0, 1, PixelFormat::Rgb8, &[], &Metadata::default()),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn rejects_pixel_count_above_u32() {
        assert!(matches!(
            encode_image(65536, 65536, PixelFormat::Rgba8, &[], &Metadata::default()),
            Err(Error::Corrupt("tiff: image too large"))
        ));
    }

    #[test]
    fn rejects_size_mismatch() {
        assert!(matches!(
            encode_image(2, 2, PixelFormat::Rgb8, &[0; 11], &Metadata::default()),
            Err(Error::Corrupt("tiff: pixel data size mismatch"))
        ));
    }

    #[test]
    fn round_trips_rgb8_through_the_decoder() {
        let (width, height) = (3u32, 5u32);
        let mut source = Vec::new();
        for y in 0..height {
            for x in 0..width {
                source.extend_from_slice(&[
                    (x * 40 + y * 3) as u8,
                    (y * 50 + x * 2) as u8,
                    ((x + y) * 30) as u8,
                ]);
            }
        }
        let bytes = encode_object(width, height, PixelFormat::Rgb8, source.clone());
        let object = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode our tiff");
        let image = object.as_image().expect("image");
        assert_eq!((image.buffer.width, image.buffer.height), (width, height));
        let expected: Vec<u8> = source
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect();
        assert_eq!(image.buffer.data, expected);
    }

    #[test]
    fn round_trips_rgba8_through_the_decoder() {
        let (width, height) = (3u32, 5u32);
        let source: Vec<u8> = (0..width * height * 4)
            .map(|value| (value % 251) as u8)
            .collect();
        let bytes = encode_object(width, height, PixelFormat::Rgba8, source.clone());
        let object = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode our tiff");
        assert_eq!(object.as_image().expect("image").buffer.data, source);
    }
}
