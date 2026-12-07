//! Test-only fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p midas-format-jpeg --lib -- --ignored regenerate_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem.

use std::path::PathBuf;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn gradient_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let r = (x * 255 / (width - 1)) as u8;
            let g = (y * 255 / (height - 1)) as u8;
            let b = (((x + y) * 255) / (width + height - 2)) as u8;
            data.extend_from_slice(&[r, g, b, 255]);
        }
    }
    data
}

fn luma_gradient(width: u32, height: u32) -> Vec<u8> {
    (0..width * height)
        .map(|index| {
            let x = index % width;
            let y = index / width;
            ((x * 255 / (width - 1) + y * 255 / (height - 1)) / 2) as u8
        })
        .collect()
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    let dir = fixtures_dir();
    std::fs::create_dir_all(&dir).expect("create fixtures dir");

    // 4:4:4 and grayscale come from the `image` crate's encoder at quality 90.
    let rgba = gradient_rgba(64, 64);
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut buffer = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, 90)
        .encode(&rgb, 64, 64, image::ExtendedColorType::Rgb8)
        .expect("encode 4:4:4 fixture");
    std::fs::write(dir.join("baseline-444.jpg"), &buffer).expect("write 4:4:4 fixture");

    let gray = luma_gradient(32, 32);
    let mut buffer = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, 90)
        .encode(&gray, 32, 32, image::ExtendedColorType::L8)
        .expect("encode grayscale fixture");
    std::fs::write(dir.join("gray.jpg"), &buffer).expect("write grayscale fixture");

    // 4:2:0 uses the crate's test-only encoder path.
    let rgba = gradient_rgba(64, 64);
    let buffer = crate::encoder::encode_420_fixture(64, 64, &rgba);
    std::fs::write(dir.join("baseline-420.jpg"), &buffer).expect("write 4:2:0 fixture");
}
