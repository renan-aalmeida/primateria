//! Test-only fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-bmp --lib -- --ignored regenerate_fixtures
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
            let a = (x * 255 / (width - 1)) as u8;
            data.extend_from_slice(&[r, g, b, a]);
        }
    }
    data
}

fn gray_ramp(width: u32, height: u32) -> Vec<u8> {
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

    // 32-bpp V4 BI_BITFIELDS with alpha.
    let rgba = gradient_rgba(64, 48);
    let mut buffer = Vec::new();
    image::codecs::bmp::BmpEncoder::new(&mut buffer)
        .encode(&rgba, 64, 48, image::ExtendedColorType::Rgba8)
        .expect("encode rgba32 fixture");
    std::fs::write(dir.join("bmp-rgba32.bmp"), &buffer).expect("write rgba32 fixture");

    // 24-bpp BI_RGB; the odd width gives one pad byte per row.
    let rgba = gradient_rgba(61, 37);
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut buffer = Vec::new();
    image::codecs::bmp::BmpEncoder::new(&mut buffer)
        .encode(&rgb, 61, 37, image::ExtendedColorType::Rgb8)
        .expect("encode rgb24 fixture");
    std::fs::write(dir.join("bmp-rgb24.bmp"), &buffer).expect("write rgb24 fixture");

    // 8-bpp with a 256-entry grayscale palette.
    let gray = gray_ramp(48, 32);
    let palette: Vec<[u8; 3]> = (0..=255u8).map(|value| [value, value, value]).collect();
    let mut buffer = Vec::new();
    image::codecs::bmp::BmpEncoder::new(&mut buffer)
        .encode_with_palette(&gray, 48, 32, image::ExtendedColorType::L8, Some(&palette))
        .expect("encode palette8 fixture");
    std::fs::write(dir.join("bmp-palette8.bmp"), &buffer).expect("write palette8 fixture");
}
