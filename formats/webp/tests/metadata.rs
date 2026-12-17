//! ICC and EXIF through `WebpEncoder` and `WebpDecoder`, with the `image`
//! crate as the oracle for what was written.

use image::ImageDecoder;
use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Metadata, Object,
};
use primateria_format_webp::{WebpDecoder, WebpEncoder};

/// A stand-in profile of odd length: only the header fields the encoder looks at are real.
fn profile(space: &[u8; 4]) -> Vec<u8> {
    let mut profile: Vec<u8> = (0..3001).map(|i| (i * 7) as u8).collect();
    profile[..4].copy_from_slice(&3001u32.to_be_bytes());
    profile[16..20].copy_from_slice(space);
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

/// Little-endian EXIF with IFD0 holding Orientation = 6.
fn exif() -> Vec<u8> {
    let mut exif = b"II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    exif
}

const OPAQUE: [u8; 8] = [10, 20, 30, 255, 40, 50, 60, 255];
const TRANSLUCENT: [u8; 8] = [10, 20, 30, 128, 40, 50, 60, 255];

fn encode(rgba: &[u8], meta: &Metadata) -> Vec<u8> {
    let mut image = Image::new(ImageBuffer::rgba8(2, 1, rgba.to_vec()).unwrap());
    image.meta = meta.clone();
    WebpEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap()
}

fn decode(webp: &[u8]) -> Image {
    let object = WebpDecoder
        .decode(webp, &DecodeContext::new(&Limits::default()))
        .unwrap();
    object.as_image().unwrap().clone()
}

/// Chunk names after `RIFF size WEBP`, and the VP8X flags byte.
fn chunks(webp: &[u8]) -> (Vec<String>, Option<u8>) {
    let mut names = Vec::new();
    let mut pos = 12;
    while pos + 8 <= webp.len() {
        let len = u32::from_le_bytes(webp[pos + 4..pos + 8].try_into().unwrap()) as usize;
        names.push(String::from_utf8_lossy(&webp[pos..pos + 4]).into_owned());
        pos += 8 + len.next_multiple_of(2);
    }
    let flags = (&webp[12..16] == b"VP8X").then(|| webp[20]);
    (names, flags)
}

fn full_meta(space: &[u8; 4]) -> Metadata {
    let mut meta = Metadata::default();
    meta.icc = Some(profile(space));
    meta.exif = Some(exif());
    meta
}

#[test]
fn icc_and_exif_round_trip() {
    for (pixels, alpha_flag) in [(OPAQUE, 0), (TRANSLUCENT, 0x10)] {
        let meta = full_meta(b"RGB ");
        let webp = encode(&pixels, &meta);
        assert_eq!(
            chunks(&webp),
            (
                ["VP8X", "ICCP", "VP8L", "EXIF"].map(String::from).to_vec(),
                Some(0x28 | alpha_flag)
            )
        );
        let mut oracle =
            image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(&webp)).unwrap();
        assert_eq!(
            oracle.icc_profile().unwrap(),
            meta.icc,
            "image reads the ICCP"
        );
        assert_eq!(
            oracle.exif_metadata().unwrap(),
            meta.exif,
            "image reads the EXIF"
        );
        let theirs = image::load_from_memory(&webp).unwrap().to_rgba8();
        assert_eq!(theirs.as_raw(), &pixels);

        let image = decode(&webp);
        assert_eq!(image.buffer.data, pixels);
        assert_eq!(image.meta.icc, meta.icc);
        assert_eq!(image.meta.exif, meta.exif);
        assert_eq!(image.meta.orientation, Some(6));
        assert!(encode(&pixels, &image.meta) == webp);
    }
}

#[test]
fn only_what_fits_goes_into_vp8x() {
    let plain = encode(&OPAQUE, &Metadata::default());
    assert_eq!(chunks(&plain), (vec!["VP8L".to_string()], None));
    assert_eq!(decode(&plain).meta, Metadata::default());
    // A grey profile cannot describe RGB; the EXIF alone still needs VP8X.
    let webp = encode(&OPAQUE, &full_meta(b"GRAY"));
    assert_eq!(
        chunks(&webp),
        (
            ["VP8X", "VP8L", "EXIF"].map(String::from).to_vec(),
            Some(0x08)
        )
    );
    assert_eq!(decode(&webp).meta.icc, None);
}
