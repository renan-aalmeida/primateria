//! Pictures as objects of a PDF file. JPEG and most PNG files go in with their
//! compressed data as it is, which the format has filters for.

use miniz_oxide::deflate::compress_to_vec_zlib;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use primateria_core::{
    picture, DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
    PixelFormat,
};
use primateria_format_png::{PngDecoder, PngEncoder, PNG_SIGNATURE};

use crate::writer::File;

/// Larger colour profiles are left out.
const PROFILE: usize = 1 << 22;

pub(crate) struct Picture {
    /// In pixels, as stored.
    width: u32,
    height: u32,
    /// How to turn it upright, as EXIF has it.
    orientation: u8,
    bits: u8,
    /// Of the colours: 1 for gray, 3 for RGB, 4 for CMYK.
    components: u8,
    inverted: bool,
    /// Colours that the pixels are numbers of.
    palette: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
    filter: String,
    data: Vec<u8>,
    /// How opaque it is, as a gray picture.
    mask: Option<Box<Picture>>,
}

impl Picture {
    /// `None` for what is not a PNG or JPEG file, or a damaged one.
    pub(crate) fn read(bytes: &[u8]) -> Option<Picture> {
        match picture::kind(bytes)? {
            "jpeg" => jpeg(bytes),
            "png" => png(bytes),
            _ => None,
        }
    }

    /// Width and height once upright.
    pub(crate) fn size(&self) -> (u32, u32) {
        match self.orientation {
            5..=8 => (self.height, self.width),
            _ => (self.width, self.height),
        }
    }

    /// What puts the picture upright in a rectangle, given its lower left corner.
    pub(crate) fn matrix(&self, x: f64, y: f64, width: f64, height: f64) -> [f64; 6] {
        let (w, h, right, top) = (width, height, x + width, y + height);
        match self.orientation {
            2 => [-w, 0.0, 0.0, h, right, y],
            3 => [-w, 0.0, 0.0, -h, right, top],
            4 => [w, 0.0, 0.0, -h, x, top],
            5 => [0.0, -h, -w, 0.0, right, top],
            6 => [0.0, -h, w, 0.0, x, top],
            7 => [0.0, h, w, 0.0, x, y],
            8 => [0.0, h, -w, 0.0, right, y],
            _ => [w, 0.0, 0.0, h, x, y],
        }
    }

    /// How many objects `write` adds; the last one is the picture.
    pub(crate) fn objects(&self) -> usize {
        1 + usize::from(self.icc.is_some()) + self.mask.as_ref().map_or(0, |mask| mask.objects())
    }

    pub(crate) fn write(&self, file: &mut File) {
        let plain = match self.components {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        let mut space = plain.to_owned();
        if let Some(icc) = &self.icc {
            let dictionary = format!(
                "/N {} /Alternate {plain} /Filter /FlateDecode",
                self.components
            );
            let number = file.stream(&dictionary, &compress_to_vec_zlib(icc, 6));
            space = format!("[/ICCBased {number} 0 R]");
        }
        if let Some(palette) = &self.palette {
            let colours: String = palette.iter().map(|byte| format!("{byte:02X}")).collect();
            let last = palette.len() / 3 - 1;
            space = format!("[/Indexed {space} {last} <{colours}>]");
        }
        let mut dictionary = format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {space} \
             /BitsPerComponent {} {}",
            self.width, self.height, self.bits, self.filter
        );
        if self.inverted {
            dictionary += " /Decode [1 0 1 0 1 0 1 0]";
        }
        if let Some(mask) = &self.mask {
            mask.write(file);
            dictionary += &format!(" /SMask {} 0 R", file.last());
        }
        file.stream(&dictionary, &self.data);
    }
}

fn jpeg(bytes: &[u8]) -> Option<Picture> {
    let jpeg = picture::Jpeg::read(bytes)?;
    if jpeg.width == 0 || jpeg.height == 0 || !matches!(jpeg.components, 1 | 3 | 4) {
        return None;
    }
    Some(Picture {
        width: jpeg.width,
        height: jpeg.height,
        orientation: jpeg.orientation,
        bits: 8,
        components: jpeg.components,
        inverted: jpeg.adobe && jpeg.components == 4,
        palette: None,
        icc: jpeg.icc.filter(|icc| profile_of(icc) == jpeg.components),
        filter: "/Filter /DCTDecode".to_owned(),
        data: bytes.to_vec(),
        mask: None,
    })
}

/// The components of the colours that a profile is for.
fn profile_of(icc: &[u8]) -> u8 {
    match icc.get(16..20) {
        Some(b"RGB ") => 3,
        Some(b"GRAY") => 1,
        Some(b"CMYK") => 4,
        _ => 0,
    }
}

fn png(bytes: &[u8]) -> Option<Picture> {
    let mut rest = bytes.strip_prefix(&PNG_SIGNATURE)?;
    let (mut header, mut palette, mut icc, mut data) = (None, None, None, Vec::new());
    let mut clear = false;
    loop {
        let length = u32::from_be_bytes(*rest.first_chunk()?) as usize;
        let kind = rest.get(4..8)?;
        let body = rest.get(8..)?.get(..length)?;
        match kind {
            b"IHDR" => header = Some(*body.first_chunk::<13>()?),
            b"PLTE" => palette = Some(body.to_vec()),
            b"tRNS" => clear = true,
            // A name, a zero, the method, and the profile.
            b"iCCP" => {
                let name = body.iter().position(|&byte| byte == 0)?;
                let packed = body.get(name + 2..).unwrap_or_default();
                icc = decompress_to_vec_zlib_with_limit(packed, PROFILE).ok();
            }
            b"IDAT" => data.extend(body),
            b"IEND" => break,
            _ => {}
        }
        // The checksum comes after.
        rest = rest.get(length + 12..)?;
    }
    let [w0, w1, w2, w3, h0, h1, h2, h3, bits, colour, _, _, interlaced] = header?;
    if clear || interlaced != 0 || bits > 8 || !matches!(colour, 0 | 2 | 3) {
        return decoded(bytes);
    }
    let (width, height) = (
        u32::from_be_bytes([w0, w1, w2, w3]),
        u32::from_be_bytes([h0, h1, h2, h3]),
    );
    let palette = palette.filter(|_| colour == 3);
    let whole = |palette: &Vec<u8>| palette.len() >= 3 && palette.len() % 3 == 0;
    if width == 0 || height == 0 || data.is_empty() || palette.is_some() != (colour == 3) {
        return None;
    }
    if !palette.as_ref().is_none_or(whole) {
        return None;
    }
    let components = if colour == 0 { 1 } else { 3 };
    let samples = if colour == 2 { 3 } else { 1 };
    Some(Picture {
        width,
        height,
        orientation: 1,
        bits,
        components,
        inverted: false,
        palette,
        icc: icc.filter(|icc| profile_of(icc) == components),
        filter: format!(
            "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors {samples} \
             /BitsPerComponent {bits} /Columns {width} >>"
        ),
        data,
        mask: None,
    })
}

/// A PNG file that the format has no filter for, such as one with transparency: its
/// colours, and how opaque they are, each made into one that it has.
fn decoded(bytes: &[u8]) -> Option<Picture> {
    let limits = Limits::default();
    let decoded = PngDecoder.decode(bytes, &DecodeContext::new(&limits));
    let Ok(Object::Image(image)) = decoded else {
        return None;
    };
    let pixels = image.buffer.to_format(PixelFormat::Rgba8).ok()?;
    let plane = |format: PixelFormat, data: Vec<u8>, icc: Option<Vec<u8>>| {
        let buffer = ImageBuffer::new(pixels.width, pixels.height, format, data).ok()?;
        let mut plane = Image::new(buffer);
        plane.meta.icc = icc;
        let file = PngEncoder.encode(&Object::Image(plane), &EncodeOptions::default());
        png(&file.ok()?)
    };
    let mut picture = plane(
        PixelFormat::Rgb8,
        pixels.to_format(PixelFormat::Rgb8).ok()?.into_owned().data,
        image.meta.icc,
    )?;
    let alpha: Vec<u8> = pixels.data.chunks_exact(4).map(|pixel| pixel[3]).collect();
    if alpha.iter().any(|&alpha| alpha != 255) {
        picture.mask = Some(Box::new(plane(PixelFormat::Gray8, alpha, None)?));
    }
    Some(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Vec<u8> {
        let mut image = Image::new(ImageBuffer::new(width, height, format, data).unwrap());
        let mut icc = vec![0; 128];
        icc[16..20].copy_from_slice(b"RGB ");
        image.meta.icc = Some(icc);
        let options = EncodeOptions::default();
        PngEncoder.encode(&Object::Image(image), &options).unwrap()
    }

    /// `png` with a chunk before its data.
    fn with_chunk(png: &[u8], kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap() - 4;
        let mut out = png[..at].to_vec();
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(body);
        out.extend([0; 4]);
        out.extend(&png[at..]);
        out
    }

    #[test]
    fn a_plain_png_goes_in_as_it_is() {
        let file = encoded(2, 1, PixelFormat::Rgb8, vec![255, 0, 0, 0, 0, 255]);
        let picture = png(&file).unwrap();
        assert!(file.windows(picture.data.len()).any(|w| w == picture.data));
        assert_eq!((picture.size(), picture.components), ((2, 1), 3));
        assert_eq!((picture.icc.is_some(), picture.objects()), (true, 2));
        assert!(picture
            .filter
            .contains("/Colors 3 /BitsPerComponent 8 /Columns 2"));
        // Cut anywhere, it has no end.
        for end in 0..file.len() - 4 {
            assert!(png(&file[..end]).is_none(), "{end}");
        }
    }

    #[test]
    fn a_palette_is_a_colour_space() {
        let mut file = encoded(2, 1, PixelFormat::Rgb8, vec![255, 0, 0, 0, 0, 255]);
        file[25] = 3;
        assert!(png(&file).is_none(), "no palette");
        assert!(png(&with_chunk(&file, b"PLTE", &[1, 2])).is_none());
        let picture = png(&with_chunk(&file, b"PLTE", &[1, 2, 3, 255, 0, 10])).unwrap();
        let mut out = File::new();
        picture.write(&mut out);
        let out = String::from_utf8_lossy(&out.finish()).into_owned();
        let space = "/ColorSpace [/Indexed [/ICCBased 1 0 R] 1 <010203FF000A>]";
        assert!(out.contains(space), "{out}");
        assert!(out.contains("/Colors 1 "));
    }

    #[test]
    fn transparency_is_a_picture_of_its_own() {
        let rgba = vec![255, 0, 0, 128, 0, 0, 255, 255];
        let picture = png(&encoded(2, 1, PixelFormat::Rgba8, rgba)).unwrap();
        assert_eq!((picture.components, picture.objects()), (3, 3));
        let mask = picture.mask.as_ref().unwrap();
        assert_eq!((mask.components, mask.size()), (1, (2, 1)));
        let mut out = File::new();
        picture.write(&mut out);
        assert_eq!(out.last(), 3);
        assert!(String::from_utf8_lossy(&out.finish()).contains("/SMask 2 0 R"));
    }

    /// Where the corners of a stored picture go in EXIF's eight orientations.
    #[test]
    fn matrices_turn_pictures_upright() {
        let mut picture = png(&encoded(2, 1, PixelFormat::Gray8, vec![0, 9])).unwrap();
        // The stored top left and top right corners, in a place 1 to 11 across and
        // 2 to 22 up.
        let expected = [
            ((1.0, 22.0), (11.0, 22.0)),
            ((11.0, 22.0), (1.0, 22.0)),
            ((11.0, 2.0), (1.0, 2.0)),
            ((1.0, 2.0), (11.0, 2.0)),
            ((1.0, 22.0), (1.0, 2.0)),
            ((11.0, 22.0), (11.0, 2.0)),
            ((11.0, 2.0), (11.0, 22.0)),
            ((1.0, 2.0), (1.0, 22.0)),
        ];
        for (orientation, corners) in (1..).zip(expected) {
            picture.orientation = orientation;
            let [a, b, c, d, e, f] = picture.matrix(1.0, 2.0, 10.0, 20.0);
            let at = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
            assert_eq!((at(0.0, 1.0), at(1.0, 1.0)), corners, "{orientation}");
            let (w, h) = if orientation > 4 { (1, 2) } else { (2, 1) };
            assert_eq!(picture.size(), (w, h));
        }
    }
}
