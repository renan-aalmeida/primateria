use std::borrow::Cow;

use crate::{Audio, Class, Document, Error, Font, Result, Sequence, Value};

/// What a decoder produces and an encoder takes: one variant per [`Class`].
/// Data may borrow text from the decoder's input (`'a`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Object<'a> {
    /// A picture, or several: an animation or pages.
    Image(Image),
    /// Sampled audio.
    Audio(Audio),
    /// Structured data: JSON, YAML, TOML, CSV, XML, MessagePack, CBOR.
    Data(Value<'a>),
    /// A text document: Markdown or HTML.
    Document(Document),
    /// A font.
    Font(Font),
}

impl<'a> Object<'a> {
    /// The class of this object.
    pub fn class(&self) -> Class {
        match self {
            Object::Image(_) => Class::Image,
            Object::Audio(_) => Class::Audio,
            Object::Data(_) => Class::Data,
            Object::Document(_) => Class::Document,
            Object::Font(_) => Class::Font,
        }
    }

    /// The image, if this is one.
    pub fn as_image(&self) -> Option<&Image> {
        match self {
            Object::Image(image) => Some(image),
            _ => None,
        }
    }

    /// The audio, if this is audio.
    pub fn as_audio(&self) -> Option<&Audio> {
        match self {
            Object::Audio(audio) => Some(audio),
            _ => None,
        }
    }

    /// The value, if this is data.
    pub fn as_data(&self) -> Option<&Value<'a>> {
        match self {
            Object::Data(value) => Some(value),
            _ => None,
        }
    }

    /// The document, if this is one.
    pub fn as_document(&self) -> Option<&Document> {
        match self {
            Object::Document(document) => Some(document),
            _ => None,
        }
    }

    /// The font, if this is one.
    pub fn as_font(&self) -> Option<&Font> {
        match self {
            Object::Font(font) => Some(font),
            _ => None,
        }
    }

    /// For encoders: `ClassMismatch { from: self.class(), to: Image }` unless an image.
    pub fn image(&self) -> Result<&Image> {
        self.as_image().ok_or(self.mismatch(Class::Image))
    }

    /// For encoders: `ClassMismatch { from: self.class(), to: Audio }` unless audio.
    pub fn audio(&self) -> Result<&Audio> {
        self.as_audio().ok_or(self.mismatch(Class::Audio))
    }

    /// For encoders: `ClassMismatch { from: self.class(), to: Data }` unless data.
    pub fn data(&self) -> Result<&Value<'a>> {
        self.as_data().ok_or(self.mismatch(Class::Data))
    }

    /// For encoders: `ClassMismatch { from: self.class(), to: Document }` unless a document.
    pub fn document(&self) -> Result<&Document> {
        self.as_document().ok_or(self.mismatch(Class::Document))
    }

    /// For encoders: `ClassMismatch { from: self.class(), to: Font }` unless a font.
    pub fn font(&self) -> Result<&Font> {
        self.as_font().ok_or(self.mismatch(Class::Font))
    }

    /// The same object with no borrow from the input (see `Value::into_owned`).
    pub fn into_owned(self) -> Object<'static> {
        match self {
            Object::Image(image) => Object::Image(image),
            Object::Audio(audio) => Object::Audio(audio),
            Object::Data(value) => Object::Data(value.into_owned()),
            Object::Document(document) => Object::Document(document),
            Object::Font(font) => Object::Font(font),
        }
    }

    fn mismatch(&self, to: Class) -> Error {
        Error::ClassMismatch {
            from: self.class(),
            to,
        }
    }
}

/// A decoded image: its pixels, their colour space and the file's metadata.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Image {
    /// The pixels; of the first picture where there are several.
    pub buffer: ImageBuffer,
    /// How to read the pixel values.
    pub color: ColorSpace,
    /// ICC profile, EXIF, DPI and orientation from the source.
    pub meta: Metadata,
    /// The pictures that follow; `None` for a still image. Encoders whose format holds no
    /// such pictures write the first alone.
    pub sequence: Option<Sequence>,
    /// The file has more pictures than are here: the decoder was to stop at the first (see
    /// [`DecodeContext::stops_at_first`](crate::DecodeContext::stops_at_first)), or could
    /// not read the next.
    pub more: bool,
}

impl Image {
    /// Colour space inferred from the pixel format: `Gray8`/`GrayAlpha8` ⇒ `Gray`, else `Srgb`.
    /// `meta` is `Metadata::default()`.
    pub fn new(buffer: ImageBuffer) -> Self {
        let color = match buffer.format {
            PixelFormat::Gray8 | PixelFormat::GrayAlpha8 => ColorSpace::Gray,
            _ => ColorSpace::Srgb,
        };
        Image {
            buffer,
            color,
            meta: Metadata::default(),
            sequence: None,
            more: false,
        }
    }
}

/// Pixels row by row, top row first, channels interleaved, no padding between rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBuffer {
    /// Width in pixels, at least 1.
    pub width: u32,
    /// Height in pixels, at least 1.
    pub height: u32,
    /// The layout of each pixel.
    pub format: PixelFormat,
    /// `width * height * format.bytes_per_pixel()` bytes.
    pub data: Vec<u8>,
}

impl ImageBuffer {
    /// `Corrupt("image buffer: zero dimension")` if either dimension is 0.
    /// `Corrupt("image buffer: size mismatch")` unless `data.len() == expected_len(..)`.
    pub fn new(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("image buffer: zero dimension"));
        }
        match Self::expected_len(width, height, format) {
            Some(expected) if expected == data.len() => Ok(ImageBuffer {
                width,
                height,
                format,
                data,
            }),
            _ => Err(Error::Corrupt("image buffer: size mismatch")),
        }
    }

    /// [`ImageBuffer::new`] with [`PixelFormat::Rgba8`].
    pub fn rgba8(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        Self::new(width, height, PixelFormat::Rgba8, data)
    }

    /// `None` on overflow of `width * height * bytes_per_pixel`.
    pub fn expected_len(width: u32, height: u32, format: PixelFormat) -> Option<usize> {
        let pixels = u64::from(width).checked_mul(u64::from(height))?;
        let bytes = pixels.checked_mul(format.bytes_per_pixel() as u64)?;
        usize::try_from(bytes).ok()
    }

    /// `width * height`.
    pub fn pixel_count(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// The same pixels in `format`; `Borrowed` when `format` already matches.
    ///
    /// Gray → RGB replicates the value; RGB → gray is BT.601 integer luma
    /// `(299 R + 587 G + 114 B + 500) / 1000`; added alpha is 255; removed alpha
    /// is dropped.
    ///
    /// `Corrupt("image buffer: size mismatch")` unless `data.len()` matches
    /// `expected_len(width, height, self.format)`, even when nothing changes:
    /// the fields are public, so a buffer may not have come from `new`.
    pub fn to_format(&self, format: PixelFormat) -> Result<Cow<'_, ImageBuffer>> {
        if Self::expected_len(self.width, self.height, self.format) != Some(self.data.len()) {
            return Err(Error::Corrupt("image buffer: size mismatch"));
        }
        if self.format == format {
            return Ok(Cow::Borrowed(self));
        }
        let from = self.format.bytes_per_pixel();
        let mut data = Vec::with_capacity(self.data.len() / from * format.bytes_per_pixel());
        for pixel in self.data.chunks_exact(from) {
            let (r, g, b, a) = match self.format {
                PixelFormat::Rgba8 => (pixel[0], pixel[1], pixel[2], pixel[3]),
                PixelFormat::Rgb8 => (pixel[0], pixel[1], pixel[2], 255),
                PixelFormat::Gray8 => (pixel[0], pixel[0], pixel[0], 255),
                PixelFormat::GrayAlpha8 => (pixel[0], pixel[0], pixel[0], pixel[1]),
            };
            match format {
                PixelFormat::Rgba8 => data.extend_from_slice(&[r, g, b, a]),
                PixelFormat::Rgb8 => data.extend_from_slice(&[r, g, b]),
                PixelFormat::Gray8 => data.push(luma(r, g, b)),
                PixelFormat::GrayAlpha8 => data.extend_from_slice(&[luma(r, g, b), a]),
            }
        }
        Ok(Cow::Owned(ImageBuffer {
            width: self.width,
            height: self.height,
            format,
            data,
        }))
    }
}

/// BT.601 integer luma, rounded; exact when `r == g == b`, at most 255.
fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) + 500) / 1000) as u8
}

/// Channels per pixel, 8 bits each, in the order of the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PixelFormat {
    /// Red, green, blue and alpha.
    Rgba8,
    /// Red, green and blue.
    Rgb8,
    /// A grey level.
    Gray8,
    /// A grey level and alpha.
    GrayAlpha8,
}

impl PixelFormat {
    /// 4, 3, 1 or 2.
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Rgba8 => 4,
            PixelFormat::Rgb8 => 3,
            PixelFormat::Gray8 => 1,
            PixelFormat::GrayAlpha8 => 2,
        }
    }

    /// The same as `bytes_per_pixel`, at 8 bits per channel.
    pub const fn channels(self) -> u8 {
        match self {
            PixelFormat::Rgba8 => 4,
            PixelFormat::Rgb8 => 3,
            PixelFormat::Gray8 => 1,
            PixelFormat::GrayAlpha8 => 2,
        }
    }
}

/// How to read pixel values. Nothing converts between colour spaces; an ICC profile in [`Metadata`] may say more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ColorSpace {
    /// sRGB, gamma-encoded. The default.
    #[default]
    Srgb,
    /// sRGB primaries with linear values (QOI colorspace 1).
    LinearSrgb,
    /// Grey levels.
    Gray,
}

/// What an image file says besides its pixels. Each format reads and writes the fields it can hold.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct Metadata {
    /// The ICC profile as stored. It is passed through, never applied to the pixels.
    pub icc: Option<Vec<u8>>,
    /// TIFF-structured EXIF (`II`/`MM`, 42, IFD0), without any container prefix.
    pub exif: Option<Vec<u8>>,
    /// Horizontal and vertical dots per inch.
    pub dpi: Option<(f32, f32)>,
    /// EXIF/TIFF Orientation, 1..=8, as stored: decoders leave the pixels as
    /// stored and `apply_orientation` turns them upright.
    pub orientation: Option<u8>,
}

impl Metadata {
    /// The data colour space of the ICC profile, header bytes 16..20, such as
    /// `*b"RGB "` or `*b"GRAY"`. Encoders write a profile only when it matches
    /// the colour type they write.
    pub fn icc_colour_space(&self) -> Option<[u8; 4]> {
        self.icc.as_deref()?.get(16..20)?.try_into().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icc_colour_space_reads_header_bytes_16_to_20() {
        let mut meta = Metadata::default();
        assert_eq!(meta.icc_colour_space(), None);
        meta.icc = Some(vec![0; 19]);
        assert_eq!(meta.icc_colour_space(), None);
        let mut profile = vec![0; 128];
        profile[16..20].copy_from_slice(b"GRAY");
        meta.icc = Some(profile);
        assert_eq!(meta.icc_colour_space(), Some(*b"GRAY"));
    }

    #[test]
    fn bytes_per_pixel_matches_format() {
        assert_eq!(PixelFormat::Rgba8.bytes_per_pixel(), 4);
        assert_eq!(PixelFormat::Rgb8.bytes_per_pixel(), 3);
        assert_eq!(PixelFormat::Gray8.bytes_per_pixel(), 1);
        assert_eq!(PixelFormat::GrayAlpha8.bytes_per_pixel(), 2);
    }

    #[test]
    fn channels_match_format() {
        assert_eq!(PixelFormat::Rgba8.channels(), 4);
        assert_eq!(PixelFormat::Rgb8.channels(), 3);
        assert_eq!(PixelFormat::Gray8.channels(), 1);
        assert_eq!(PixelFormat::GrayAlpha8.channels(), 2);
    }

    #[test]
    fn expected_len_multiplies_dimensions() {
        assert_eq!(
            ImageBuffer::expected_len(4, 4, PixelFormat::Rgba8),
            Some(64)
        );
        assert_eq!(
            ImageBuffer::expected_len(16384, 16384, PixelFormat::Rgba8),
            Some(1_073_741_824)
        );
    }

    #[test]
    fn new_rejects_size_mismatch() {
        let err = ImageBuffer::new(2, 2, PixelFormat::Rgba8, vec![0; 15]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("image buffer: size mismatch")));
    }

    #[test]
    fn new_rejects_zero_dimension() {
        let err = ImageBuffer::new(0, 4, PixelFormat::Rgba8, vec![]).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("image buffer: zero dimension")
        ));
    }

    #[test]
    fn rgba8_constructor_sets_format() {
        let buffer = ImageBuffer::rgba8(2, 2, vec![7; 16]).unwrap();
        assert_eq!(buffer.format, PixelFormat::Rgba8);
        assert_eq!(buffer.width, 2);
        assert_eq!(buffer.height, 2);
        assert_eq!(buffer.data, vec![7; 16]);
    }

    #[test]
    fn image_new_infers_gray_color_space() {
        let gray = Image::new(ImageBuffer::new(1, 1, PixelFormat::Gray8, vec![0]).unwrap());
        assert_eq!(gray.color, ColorSpace::Gray);
        assert_eq!(gray.meta, Metadata::default());

        let rgba = Image::new(ImageBuffer::new(1, 1, PixelFormat::Rgba8, vec![0; 4]).unwrap());
        assert_eq!(rgba.color, ColorSpace::Srgb);
        assert_eq!(rgba.meta, Metadata::default());
    }

    /// Three pixels per source format. The RGB colours have hand-worked luma:
    /// (10, 200, 30) → (2990 + 117400 + 3420 + 500) / 1000 = 124;
    /// (0, 0, 5) → (570 + 500) / 1000 = 1 (rounds up);
    /// (255, 255, 255) → 255500 / 1000 = 255 (no overflow).
    fn source(format: PixelFormat) -> ImageBuffer {
        let data = match format {
            PixelFormat::Rgba8 => vec![10, 200, 30, 128, 0, 0, 5, 0, 255, 255, 255, 255],
            PixelFormat::Rgb8 => vec![10, 200, 30, 0, 0, 5, 255, 255, 255],
            PixelFormat::Gray8 => vec![77, 0, 255],
            PixelFormat::GrayAlpha8 => vec![77, 9, 0, 0, 255, 255],
        };
        ImageBuffer::new(3, 1, format, data).unwrap()
    }

    #[test]
    fn to_format_converts_all_sixteen_pairs() {
        use PixelFormat::{Gray8, GrayAlpha8, Rgb8, Rgba8};
        let cases: [(PixelFormat, PixelFormat, Vec<u8>); 16] = [
            (
                Rgba8,
                Rgba8,
                vec![10, 200, 30, 128, 0, 0, 5, 0, 255, 255, 255, 255],
            ),
            (Rgba8, Rgb8, vec![10, 200, 30, 0, 0, 5, 255, 255, 255]),
            (Rgba8, Gray8, vec![124, 1, 255]),
            (Rgba8, GrayAlpha8, vec![124, 128, 1, 0, 255, 255]),
            (
                Rgb8,
                Rgba8,
                vec![10, 200, 30, 255, 0, 0, 5, 255, 255, 255, 255, 255],
            ),
            (Rgb8, Rgb8, vec![10, 200, 30, 0, 0, 5, 255, 255, 255]),
            (Rgb8, Gray8, vec![124, 1, 255]),
            (Rgb8, GrayAlpha8, vec![124, 255, 1, 255, 255, 255]),
            (
                Gray8,
                Rgba8,
                vec![77, 77, 77, 255, 0, 0, 0, 255, 255, 255, 255, 255],
            ),
            (Gray8, Rgb8, vec![77, 77, 77, 0, 0, 0, 255, 255, 255]),
            (Gray8, Gray8, vec![77, 0, 255]),
            (Gray8, GrayAlpha8, vec![77, 255, 0, 255, 255, 255]),
            (
                GrayAlpha8,
                Rgba8,
                vec![77, 77, 77, 9, 0, 0, 0, 0, 255, 255, 255, 255],
            ),
            (GrayAlpha8, Rgb8, vec![77, 77, 77, 0, 0, 0, 255, 255, 255]),
            (GrayAlpha8, Gray8, vec![77, 0, 255]),
            (GrayAlpha8, GrayAlpha8, vec![77, 9, 0, 0, 255, 255]),
        ];
        for (from, to, expected) in cases {
            let input = source(from);
            let output = input.to_format(to).unwrap();
            assert_eq!(
                matches!(output, std::borrow::Cow::Borrowed(_)),
                from == to,
                "{from:?} -> {to:?} borrows only when nothing changes"
            );
            assert_eq!(
                *output,
                ImageBuffer::new(3, 1, to, expected).unwrap(),
                "{from:?} -> {to:?}"
            );
        }
    }

    #[test]
    fn to_format_rejects_a_length_mismatch_for_any_target() {
        // 3x1 Rgb8 needs 9 bytes.
        for len in [8, 10] {
            let buffer = ImageBuffer {
                width: 3,
                height: 1,
                format: PixelFormat::Rgb8,
                data: vec![0; len],
            };
            for target in [PixelFormat::Rgb8, PixelFormat::Rgba8] {
                assert!(
                    matches!(
                        buffer.to_format(target),
                        Err(Error::Corrupt("image buffer: size mismatch"))
                    ),
                    "{len} bytes to {target:?}"
                );
            }
        }
    }

    #[test]
    fn pixel_count_multiplies_dimensions() {
        let buffer = ImageBuffer::rgba8(4, 3, vec![0; 4 * 3 * 4]).unwrap();
        assert_eq!(buffer.pixel_count(), 12);
    }
}
