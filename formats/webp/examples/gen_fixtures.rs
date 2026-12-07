//! Regenerates the committed fixtures. Run:
//!   cargo run -p midas-format-webp --example gen_fixtures

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use image::codecs::webp::WebPEncoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    std::fs::create_dir_all(&dir)?;

    // 64×48: gradients, a partial-alpha corner and a flat band (LZ77 + cache).
    let (width, height) = (64u32, 48u32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            if (16..24).contains(&y) {
                rgba.extend_from_slice(&[200, 30, 40, 255]);
            } else {
                let alpha = if x < 8 && y < 8 { 128 } else { 255 };
                rgba.extend_from_slice(&[(x * 4) as u8, (y * 5) as u8, ((x + y) * 3) as u8, alpha]);
            }
        }
    }
    write_lossless(&dir.join("lossless.webp"), &rgba, width, height)?;

    // 16×16: four flat quadrants → colour-indexing transform.
    let (width, height) = (16u32, 16u32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let colour = match (x < 8, y < 8) {
                (true, true) => [0, 0, 0, 255],
                (false, true) => [255, 0, 0, 255],
                (true, false) => [0, 255, 0, 255],
                (false, false) => [0, 0, 255, 128],
            };
            rgba.extend_from_slice(&colour);
        }
    }
    write_lossless(&dir.join("palette.webp"), &rgba, width, height)?;

    Ok(())
}

fn write_lossless(
    path: &Path,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    {
        let mut file = File::create(path)?;
        let encoder = WebPEncoder::new_lossless(&mut file);
        encoder.encode(rgba, width, height, image::ExtendedColorType::Rgba8)?;
        file.flush()?;
    }

    let bytes = std::fs::read(path)?;
    if bytes.len() < 16 || &bytes[12..16] != b"VP8L" {
        return Err(format!("{}: encoder produced a non-VP8L container", path.display()).into());
    }
    Ok(())
}
