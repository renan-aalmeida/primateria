//! Test-only fixture regeneration with ffmpeg 6.0 on PATH. Run with:
//!
//! ```text
//! cargo test -p primateria-format-qoi --lib -- --ignored regenerate_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem. Each
//! `qoi-<name>.qoi` is written by ffmpeg's QOI encoder, and ffmpeg's QOI
//! decoder stores its pixels beside it as raw RGBA, `qoi-<name>.qoi.rgba`:
//!
//! ```text
//! ffmpeg -f lavfi -i <source> -vf <filter> -frames:v 1 -pix_fmt <fmt> qoi-<name>.qoi
//! ffmpeg -i qoi-<name>.qoi -f rawvideo -pix_fmt rgba qoi-<name>.qoi.rgba
//! ```
//!
//! The 63x47 source names its format inside the lavfi graph: a bare
//! `testsrc2=size=63x47` comes out as yuv420p, rounded down to 62x46.

use std::path::PathBuf;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn ffmpeg(args: &[&str]) {
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {args:?}");
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    let dir = fixtures_dir();
    std::fs::create_dir_all(&dir).expect("create fixtures dir");
    for (name, source, filter, pixel_format) in [
        // 3 channels.
        (
            "qoi-rgb.qoi",
            "testsrc2=size=64x48",
            "format=rgb24",
            "rgb24",
        ),
        // 4 channels, odd size, alpha 128 everywhere.
        (
            "qoi-rgba.qoi",
            "testsrc2=size=63x47,format=rgba",
            "colorchannelmixer=aa=0.5",
            "rgba",
        ),
        // Every op: flat bars with runs past 62 (RUN, INDEX, RGB, LUMA), an
        // alpha ramp box (RGBA) and a half-step red ramp along the bottom
        // (DIFF). Kept small: the every-prefix test decodes it ~6600 times.
        (
            "qoi-bars.qoi",
            "smptehdbars=size=128x72,format=rgba",
            "geq=r='if(gt(Y,H-9),X/2,r(X,Y))':g='if(gt(Y,H-9),Y,g(X,Y))':b='b(X,Y)'\
             :a='if(between(X,8,47)*between(Y,4,23),255-4*X,255)'",
            "rgba",
        ),
    ] {
        let qoi = dir.join(name).to_str().expect("utf-8 path").to_string();
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            source,
            "-vf",
            filter,
            "-frames:v",
            "1",
            "-pix_fmt",
            pixel_format,
            &qoi,
        ]);
        let rgba = format!("{qoi}.rgba");
        ffmpeg(&["-i", &qoi, "-f", "rawvideo", "-pix_fmt", "rgba", &rgba]);
    }
}
