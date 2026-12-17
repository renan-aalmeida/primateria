//! Regenerates the committed fixtures. Run:
//!   cargo run -p primateria-format-webp --example gen_fixtures
//!
//! The lossy `webp-*.webp` fixtures need `ffmpeg` built with libwebp on `PATH`.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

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

    // Lossy: (name, lavfi source, filters, quality, extra libwebp options).
    // Qualities and presets vary segment quantisers, filter levels and sharpness;
    // scaling the 64x64 test pattern lets libwebp encode odd sizes; the flat image
    // at method 2 makes libwebp code skipped macroblocks. Sources are deterministic
    // (`gradients` is not), so reruns reproduce the committed bytes.
    const SRC: &str = "testsrc2=size=64x64";
    let lossy: [(&str, &str, &str, u32, &[&str]); 15] = [
        ("webp-lossy-q75-64x64.webp", SRC, "scale=64:64", 75, &[]),
        ("webp-lossy-q5-48x40.webp", SRC, "scale=48:40", 5, &[]),
        ("webp-lossy-q95-37x29.webp", SRC, "scale=37:29", 95, &[]),
        ("webp-lossy-q100-63x17.webp", SRC, "scale=63:17", 100, &[]),
        ("webp-lossy-photo-q50-33x47.webp", SRC, "scale=33:47", 50, &["-preset", "photo"]),
        ("webp-lossy-drawing-q30-50x50.webp", SRC, "scale=50:50", 30, &["-preset", "drawing"]),
        ("webp-lossy-icon-q60-31x31.webp", SRC, "scale=31:31", 60, &["-preset", "icon"]),
        ("webp-lossy-text-q40-64x24.webp", SRC, "scale=64:24", 40, &["-preset", "text"]),
        ("webp-lossy-m0-q70-40x40.webp", SRC, "scale=40:40", 70, &["-compression_level", "0"]),
        ("webp-lossy-m6-q20-41x23.webp", SRC, "scale=41:23", 20, &["-compression_level", "6"]),
        ("webp-lossy-q50-1x1.webp", SRC, "scale=1:1", 50, &[]),
        // Column ramps, row ramps and a plane: V_PRED, H_PRED and TM_PRED macroblocks.
        (
            "webp-lossy-ramps-q60-48x48.webp",
            "color=c=black:size=48x48",
            "geq=r='if(lt(Y\\,16)\\,X*5\\,if(lt(X\\,24)\\,40+Y*4\\,(X+Y)*2))'\
             :g='if(lt(Y\\,16)\\,200-X*3\\,if(lt(X\\,24)\\,Y*3\\,250-(X+Y)*2))':b='128'",
            60,
            &[],
        ),
        (
            "webp-lossy-flat-m2-q30-64x48.webp",
            "color=c=0x3366cc:size=64x48",
            "drawbox=x=40:y=8:w=17:h=21:color=0xe0c040:t=fill",
            30,
            &["-compression_level", "2"],
        ),
        // VP8X + ALPH: flat alpha (no alpha filter) and a wavy one (vertical filter).
        ("webp-alpha-flat-36x28.webp", SRC, "scale=36:28,format=bgra,colorchannelmixer=aa=0.5", 60, &[]),
        (
            "webp-alpha-wave-37x29.webp",
            SRC,
            "scale=37:29,format=bgra,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='128+60*sin(X/3)*cos(Y/4)'",
            60,
            &[],
        ),
    ];
    for (name, source, filters, quality, options) in lossy {
        let filter = format!("{filters},format=bgra");
        let quality = quality.to_string();
        let mut args = vec![
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            source,
            "-frames:v",
            "1",
            "-vf",
            &filter,
            "-c:v",
            "libwebp",
            "-lossless",
            "0",
            "-q:v",
            &quality,
        ];
        args.extend_from_slice(options);
        ffmpeg(&args, &dir.join(name))?;
    }

    // Two-frame animation (VP8X + ANIM + ANMF), to check it is rejected.
    ffmpeg(
        &[
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=16x16:rate=2",
            "-frames:v",
            "2",
            "-c:v",
            "libwebp_anim",
            "-lossless",
            "0",
            "-loop",
            "0",
        ],
        &dir.join("webp-animated-16x16.webp"),
    )?;

    Ok(())
}

fn ffmpeg(args: &[&str], out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let out_str = out.to_str().ok_or("non-UTF-8 fixture path")?;
    let status = Command::new("ffmpeg").args(args).arg(out_str).status()?;
    if !status.success() {
        return Err(format!("ffmpeg failed for {}", out.display()).into());
    }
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
