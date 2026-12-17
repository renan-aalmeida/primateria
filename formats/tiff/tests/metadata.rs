//! ICC and DPI through `TiffEncoder` and `TiffDecoder`, with the `image`
//! crate as the oracle for the profile.

use image::ImageDecoder;
use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Metadata, Object,
    PixelFormat,
};
use primateria_format_tiff::{TiffDecoder, TiffEncoder};

/// A stand-in profile of odd length: only the header fields the encoder looks at are real.
fn profile(space: &[u8; 4]) -> Vec<u8> {
    let mut profile: Vec<u8> = (0..3001).map(|i| (i * 7) as u8).collect();
    profile[..4].copy_from_slice(&3001u32.to_be_bytes());
    profile[16..20].copy_from_slice(space);
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

fn meta(space: &[u8; 4]) -> Metadata {
    let mut meta = Metadata::default();
    meta.icc = Some(profile(space));
    meta.dpi = Some((300.0, 150.0));
    meta.exif = Some(b"II*\0\x08\0\0\0\0\0\0\0\0\0".to_vec());
    meta
}

fn encode(format: PixelFormat, meta: &Metadata) -> Vec<u8> {
    let data = vec![77; 3 * 2 * format.bytes_per_pixel()];
    let mut image = Image::new(ImageBuffer::new(3, 2, format, data).unwrap());
    image.meta = meta.clone();
    TiffEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap()
}

fn decode(tiff: &[u8]) -> Image {
    let object = TiffDecoder
        .decode(tiff, &DecodeContext::new(&Limits::default()))
        .unwrap();
    object.as_image().unwrap().clone()
}

#[test]
fn icc_and_dpi_round_trip() {
    for format in [PixelFormat::Rgb8, PixelFormat::Rgba8] {
        let meta = meta(b"RGB ");
        let tiff = encode(format, &meta);
        let mut oracle =
            image::codecs::tiff::TiffDecoder::new(std::io::Cursor::new(&tiff)).unwrap();
        assert_eq!(oracle.icc_profile().unwrap(), meta.icc, "{format:?}");
        // The pixels still start where StripOffsets says, after the profile.
        let alpha = if format == PixelFormat::Rgb8 { 255 } else { 77 };
        let pixels = image::load_from_memory(&tiff).unwrap().to_rgba8();
        assert!(pixels.as_raw().chunks(4).all(|p| p == [77, 77, 77, alpha]));

        let image = decode(&tiff);
        assert_eq!(image.meta.icc, meta.icc);
        assert_eq!(image.meta.dpi, meta.dpi);
        assert_eq!(image.meta.exif, None, "EXIF is not written to TIFF");
        assert!(encode(format, &image.meta) == encode(format, &meta));
    }
}

#[test]
fn no_metadata_and_foreign_profiles_add_no_tags() {
    let plain = encode(PixelFormat::Rgb8, &Metadata::default());
    assert_eq!(decode(&plain).meta, Metadata::default());
    let mut grey = meta(b"GRAY");
    grey.dpi = None;
    grey.exif = None;
    assert!(
        encode(PixelFormat::Rgb8, &grey) == plain,
        "a grey profile cannot describe RGB"
    );
}
