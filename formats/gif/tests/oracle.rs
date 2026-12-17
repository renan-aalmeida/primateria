//! Differential tests against the `image` crate's GIF codec.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
};
use primateria_format_gif::{GifDecoder, GifEncoder};

const FIXTURES: [&str; 6] = [
    "gif87a-static.gif",
    "gif89a-transparent.gif",
    "gif89a-interlaced.gif",
    "gif89a-local-table.gif",
    "gif-subrect.gif",
    "gif-animated.gif",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = GifDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("our decoder accepts the file");
    let image = object.as_image().expect("image object");
    (
        image.buffer.width,
        image.buffer.height,
        image.buffer.data.clone(),
    )
}

fn oracle_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = image::load_from_memory(bytes)
        .expect("oracle decodes the file")
        .to_rgba8();
    (image.width(), image.height(), image.as_raw().clone())
}

fn assert_same_as_oracle(name: &str) {
    let bytes = fixture(name);
    let (width, height, ours) = our_rgba(&bytes);
    let (oracle_width, oracle_height, oracle) = oracle_rgba(&bytes);
    assert_eq!(width, oracle_width, "{name}: width");
    assert_eq!(height, oracle_height, "{name}: height");
    assert_eq!(ours, oracle, "{name}: RGBA bytes");
}

fn image_object(width: u32, height: u32, rgba: Vec<u8>) -> Object<'static> {
    let buffer = ImageBuffer::rgba8(width, height, rgba).expect("valid buffer");
    Object::Image(Image::new(buffer))
}

fn gradient_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[
                (x * 255 / (width - 1)) as u8,
                (y * 255 / (height - 1)) as u8,
                (((x + y) * 255) / (width + height - 2)) as u8,
                255,
            ]);
        }
    }
    data
}

fn encode_gradient(source: &[u8], width: u32, height: u32) -> Vec<u8> {
    GifEncoder
        .encode(
            &image_object(width, height, source.to_vec()),
            &EncodeOptions::default(),
        )
        .expect("encode gradient")
}

fn mean_rgb_error(decoded: &[u8], source: &[u8]) -> f64 {
    let mut total = 0u64;
    let mut count = 0u64;
    for (a, b) in decoded
        .as_chunks::<4>()
        .0
        .iter()
        .zip(source.as_chunks::<4>().0.iter())
    {
        for channel in 0..3 {
            total += u64::from(a[channel].abs_diff(b[channel]));
            count += 1;
        }
    }
    total as f64 / count as f64
}

#[test]
fn decodes_gif87a_static_fixture_like_oracle() {
    assert_same_as_oracle("gif87a-static.gif");
}

#[test]
fn decodes_gif89a_transparent_fixture_like_oracle() {
    assert_same_as_oracle("gif89a-transparent.gif");
}

#[test]
fn decodes_gif89a_interlaced_fixture_like_oracle() {
    assert_same_as_oracle("gif89a-interlaced.gif");
}

#[test]
fn decodes_gif89a_local_table_fixture_like_oracle() {
    assert_same_as_oracle("gif89a-local-table.gif");
}

#[test]
fn decodes_gif_subrect_fixture_like_oracle() {
    assert_same_as_oracle("gif-subrect.gif");
}

#[test]
fn decodes_gif_animated_fixture_like_oracle() {
    assert_same_as_oracle("gif-animated.gif");
    let (width, height, rgba) = our_rgba(&fixture("gif-animated.gif"));
    assert_eq!((width, height), (6, 4));
    assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);
}

#[test]
fn decodes_gif87a_static_keeps_alpha_opaque() {
    let (_, _, rgba) = our_rgba(&fixture("gif87a-static.gif"));
    assert!(rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
}

#[test]
fn encodes_exact_palette_that_image_round_trips() {
    // 16 distinct opaque colours, alpha 0/255 only, 4x4.
    let mut source = Vec::new();
    for i in 0..16u32 {
        source.extend_from_slice(&[
            (i * 16) as u8,
            (255 - i * 16) as u8,
            128,
            if i % 2 == 0 { 255 } else { 0 },
        ]);
    }
    let object = image_object(4, 4, source.clone());
    let gif = GifEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode");
    assert_eq!(&gif[..6], b"GIF89a");
    let decoded = image::load_from_memory(&gif)
        .expect("oracle decodes our gif")
        .to_rgba8();
    assert_eq!(decoded.width(), 4);
    assert_eq!(decoded.height(), 4);

    let mut expected = source;
    for pixel in expected.as_chunks_mut::<4>().0 {
        if pixel[3] < 128 {
            pixel.copy_from_slice(&[0, 0, 0, 0]);
        }
    }
    assert_eq!(decoded.as_raw().as_slice(), expected.as_slice());
}

#[test]
fn encodes_quantised_gradient_bounded() {
    let (width, height) = (64u32, 64u32);
    let source = gradient_rgba(width, height); // 4096 distinct colours, alpha 255
    let gif = encode_gradient(&source, width, height);
    let decoded = image::load_from_memory(&gif)
        .expect("oracle decodes our gif")
        .to_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (width, height));
    assert!(mean_rgb_error(decoded.as_raw(), &source) <= 12.0);
}

#[test]
fn encode_is_byte_deterministic() {
    let source = gradient_rgba(48, 40);
    let first = encode_gradient(&source, 48, 40);
    let second = encode_gradient(&source, 48, 40);
    assert_eq!(first, second);
}

#[test]
fn our_encode_round_trips_through_our_decoder() {
    let source: Vec<u8> = (0..32u32)
        .flat_map(|i| [(i * 7) as u8, (i * 3) as u8, 200, 255])
        .collect();
    let gif = GifEncoder
        .encode(
            &image_object(8, 4, source.clone()),
            &EncodeOptions::default(),
        )
        .expect("encode");
    let (width, height, decoded) = our_rgba(&gif);
    assert_eq!((width, height), (8, 4));
    assert_eq!(decoded, source);
}

#[test]
fn truncated_fixtures_never_panic() {
    for name in FIXTURES {
        let bytes = fixture(name);
        for end in 0..bytes.len().min(512) {
            let _ = GifDecoder.decode(&bytes[..end], &DecodeContext::new(&Limits::default()));
        }
    }
}

#[test]
fn random_gif_prefixed_buffers_never_panic() {
    let limits = Limits {
        max_input_bytes: 2048,
        max_dimension: 64,
        max_pixels: 4096,
        ..Limits::default()
    };
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    for _ in 0..1_000 {
        let length = 6 + (next() % 128) as usize;
        let mut buffer = vec![0u8; length];
        buffer[..6].copy_from_slice(b"GIF89a");
        for byte in &mut buffer[6..] {
            *byte = next() as u8;
        }
        let _ = GifDecoder.decode(&buffer, &DecodeContext::new(&limits));
    }
}
