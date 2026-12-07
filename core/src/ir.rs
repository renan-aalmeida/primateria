use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Object {
    Image(Image),
}

impl Object {
    pub fn as_image(&self) -> Option<&Image> {
        match self {
            Object::Image(image) => Some(image),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub buffer: ImageBuffer,
    pub color: ColorSpace,
    pub meta: Metadata,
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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBuffer {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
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

    pub fn rgba8(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        Self::new(width, height, PixelFormat::Rgba8, data)
    }

    /// `None` on overflow of `width * height * bytes_per_pixel`.
    pub fn expected_len(width: u32, height: u32, format: PixelFormat) -> Option<usize> {
        let pixels = u64::from(width).checked_mul(u64::from(height))?;
        let bytes = pixels.checked_mul(format.bytes_per_pixel() as u64)?;
        usize::try_from(bytes).ok()
    }

    pub fn pixel_count(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Rgba8,
    Rgb8,
    Gray8,
    GrayAlpha8,
}

impl PixelFormat {
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Rgba8 => 4,
            PixelFormat::Rgb8 => 3,
            PixelFormat::Gray8 => 1,
            PixelFormat::GrayAlpha8 => 2,
        }
    }

    pub const fn channels(self) -> u8 {
        match self {
            PixelFormat::Rgba8 => 4,
            PixelFormat::Rgb8 => 3,
            PixelFormat::Gray8 => 1,
            PixelFormat::GrayAlpha8 => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    #[default]
    Srgb,
    LinearSrgb,
    Gray,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Metadata {
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    pub dpi: Option<(f32, f32)>,
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn pixel_count_multiplies_dimensions() {
        let buffer = ImageBuffer::rgba8(4, 3, vec![0; 4 * 3 * 4]).unwrap();
        assert_eq!(buffer.pixel_count(), 12);
    }
}
