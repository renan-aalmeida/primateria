//! `EncodeOptions` quality, background and subsampling, checked through the
//! `image` crate oracle.
//!
//! `photo-like.png` (128x96) comes from
//! `ffmpeg -f lavfi -i "testsrc2=size=128x96:rate=1" -vf "gblur=sigma=0.6,noise=alls=10:all_seed=7,format=rgb24" -frames:v 1 -pix_fmt rgb24`.
//! `photo-like-q90.jpg` is that image through `JpegEncoder` with default options,
//! written before quality and background existed.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object,
    Subsampling,
};
use primateria_format_jpeg::{JpegDecoder, JpegEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn photo() -> (u32, u32, Vec<u8>) {
    let image = image::load_from_memory(&fixture("photo-like.png"))
        .expect("oracle decodes the png")
        .to_rgba8();
    (image.width(), image.height(), image.into_raw())
}

fn encode(width: u32, height: u32, rgba: Vec<u8>, opts: &EncodeOptions) -> Result<Vec<u8>, Error> {
    let buffer = ImageBuffer::rgba8(width, height, rgba).unwrap();
    JpegEncoder.encode(&Object::Image(Image::new(buffer)), opts)
}

fn photo_at(quality: u8) -> Vec<u8> {
    let (width, height, rgba) = photo();
    encode(
        width,
        height,
        rgba,
        &EncodeOptions::default().with_quality(quality),
    )
    .unwrap()
}

fn oracle_rgba(jpeg: &[u8]) -> Vec<u8> {
    image::load_from_memory(jpeg)
        .expect("oracle decodes our jpeg")
        .to_rgba8()
        .into_raw()
}

/// Mean absolute difference over the RGB channels.
fn mean_error(source: &[u8], decoded: &[u8]) -> f64 {
    assert_eq!(source.len(), decoded.len());
    let mut total = 0u64;
    for (a, b) in source
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.as_chunks::<4>().0)
    {
        for channel in 0..3 {
            total += u64::from(a[channel].abs_diff(b[channel]));
        }
    }
    total as f64 / (source.len() / 4 * 3) as f64
}

#[test]
fn opaque_default_output_is_unchanged() {
    let (width, height, rgba) = photo();
    let golden = fixture("photo-like-q90.jpg");
    let default = encode(width, height, rgba.clone(), &EncodeOptions::default()).unwrap();
    assert!(default == golden, "default output drifted from the fixture");
    // A custom background must not touch opaque pixels.
    let opts = EncodeOptions::default()
        .with_quality(90)
        .with_background([1, 2, 3]);
    assert!(encode(width, height, rgba, &opts).unwrap() == golden);
}

#[test]
fn lower_quality_is_smaller() {
    let q50 = photo_at(50).len();
    let q95 = photo_at(95).len();
    println!("photo-like.png: q50 {q50} bytes, q95 {q95} bytes");
    assert!(q50 < q95, "q50 {q50} bytes, q95 {q95} bytes");
}

#[test]
fn error_shrinks_as_quality_rises() {
    let (_, _, source) = photo();
    let mut previous = f64::INFINITY;
    for quality in [1u8, 10, 25, 50, 75, 90, 95, 100] {
        let jpeg = photo_at(quality);
        let error = mean_error(&source, &oracle_rgba(&jpeg));
        println!(
            "q{quality}: {} bytes, mean abs error {error:.3}",
            jpeg.len()
        );
        assert!(error < previous, "q{quality}: {error:.3} >= {previous:.3}");
        previous = error;
    }
}

#[test]
fn extreme_qualities_encode_and_decode() {
    let (width, height, _) = photo();
    for quality in [1u8, 100] {
        let jpeg = photo_at(quality);
        assert_eq!(oracle_rgba(&jpeg).len(), (width * height * 4) as usize);
        let ours = JpegDecoder
            .decode(&jpeg, &DecodeContext::new(&Limits::default()))
            .expect("our decoder reads it back");
        let image = ours.as_image().unwrap();
        assert_eq!((image.buffer.width, image.buffer.height), (width, height));
    }
}

#[test]
fn direct_call_rejects_quality_out_of_range() {
    for quality in [0u8, 101] {
        let opts = EncodeOptions::default().with_quality(quality);
        let err = encode(1, 1, vec![0, 0, 0, 255], &opts).unwrap_err();
        assert!(
            matches!(err, Error::InvalidOption("quality must be 1..=100")),
            "{err:?}"
        );
    }
}

/// A flat 16x16 image decodes to (nearly) its own colour.
fn flat_decoded(rgba: [u8; 4], opts: &EncodeOptions) -> [u8; 3] {
    let jpeg = encode(16, 16, rgba.repeat(16 * 16), opts).unwrap();
    let decoded = oracle_rgba(&jpeg);
    [decoded[0], decoded[1], decoded[2]]
}

fn assert_close(actual: [u8; 3], expected: [u8; 3]) {
    for channel in 0..3 {
        assert!(
            actual[channel].abs_diff(expected[channel]) <= 2,
            "{actual:?} vs {expected:?}"
        );
    }
}

#[test]
fn transparent_pixels_take_the_background() {
    let transparent = [200, 100, 50, 0];
    assert_close(
        flat_decoded(transparent, &EncodeOptions::default()),
        [255, 255, 255],
    );
    let opts = EncodeOptions::default().with_background([10, 20, 30]);
    assert_close(flat_decoded(transparent, &opts), [10, 20, 30]);
    // Half alpha: (c*128 + bg*127 + 127) / 255 per channel.
    assert_close(
        flat_decoded([200, 100, 50, 128], &EncodeOptions::default()),
        [227, 177, 152],
    );
}

const SUBSAMPLINGS: [(Subsampling, u8); 3] = [
    (Subsampling::Y444, 0x11),
    (Subsampling::Y422, 0x21),
    (Subsampling::Y420, 0x22),
];

fn subsampled(width: u32, height: u32, rgba: Vec<u8>, subsampling: Subsampling) -> Vec<u8> {
    let opts = EncodeOptions::default().with_subsampling(subsampling);
    encode(width, height, rgba, &opts).unwrap()
}

/// The `SOF0` component specs: id, sampling factors, quantisation table.
fn sof0_components(jpeg: &[u8]) -> &[u8] {
    let sof = jpeg
        .windows(2)
        .position(|window| window == [0xFF, 0xC0])
        .expect("SOF0");
    &jpeg[sof + 10..sof + 19]
}

#[test]
fn sof0_carries_the_subsampling_factors() {
    let (width, height, rgba) = photo();
    for (subsampling, luma) in SUBSAMPLINGS {
        let jpeg = subsampled(width, height, rgba.clone(), subsampling);
        assert_eq!(
            sof0_components(&jpeg),
            [1, luma, 0, 2, 0x11, 1, 3, 0x11, 1],
            "{subsampling:?}"
        );
    }
    let default = encode(width, height, rgba, &EncodeOptions::default()).unwrap();
    assert_eq!(sof0_components(&default)[1], 0x11, "default is 4:4:4");
}

/// Pillow 13 (libjpeg-turbo) at q90 on `photo-like.png`: 8787, 7081 and
/// 5999 bytes, mean abs error 3.616, 6.132 and 7.311 for 4:4:4, 4:2:2 and
/// 4:2:0. Primateria writes within 0.2% of those sizes and errors.
#[test]
fn subsampling_shrinks_the_file_and_stays_close() {
    let (width, height, rgba) = photo();
    let mut previous = usize::MAX;
    for ((subsampling, _), max_error) in SUBSAMPLINGS.into_iter().zip([3.7, 6.3, 7.5]) {
        let jpeg = subsampled(width, height, rgba.clone(), subsampling);
        let theirs = oracle_rgba(&jpeg);
        let error = mean_error(&rgba, &theirs);
        let ours = JpegDecoder
            .decode(&jpeg, &DecodeContext::new(&Limits::default()))
            .expect("our decoder reads it back");
        let ours = ours
            .as_image()
            .unwrap()
            .buffer
            .to_format(primateria_core::PixelFormat::Rgba8)
            .unwrap();
        let agreement = mean_error(&theirs, &ours.data);
        println!(
            "{subsampling:?}: {} bytes, mean abs error {error:.3}, ours vs image {agreement:.3}",
            jpeg.len()
        );
        assert!(
            jpeg.len() < previous,
            "{subsampling:?}: {} bytes",
            jpeg.len()
        );
        assert!(
            error < max_error,
            "{subsampling:?}: mean abs error {error:.3}"
        );
        // The decoders upsample chroma differently.
        assert!(
            agreement < 6.0,
            "{subsampling:?}: ours vs image {agreement:.3}"
        );
        previous = jpeg.len();
    }
}

#[test]
fn odd_sizes_subsample_the_edge_boxes() {
    for (width, height) in [(1u32, 1u32), (7, 5), (37, 21), (17, 2)] {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[(x * 7) as u8, (y * 11) as u8, ((x + y) * 5) as u8, 255]);
            }
        }
        for subsampling in [Subsampling::Y422, Subsampling::Y420] {
            let jpeg = subsampled(width, height, rgba.clone(), subsampling);
            let decoded = oracle_rgba(&jpeg);
            let error = mean_error(&rgba, &decoded);
            assert!(error < 2.5, "{width}x{height} {subsampling:?}: {error:.3}");
            assert!(
                jpeg == subsampled(width, height, rgba.clone(), subsampling),
                "deterministic"
            );
            println!("{width}x{height} {subsampling:?}: mean abs error {error:.3}");
        }
    }
}
