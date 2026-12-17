//! Test-only fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-pnm --lib -- --ignored regenerate
//! ```
//!
//! This is the only place in the crate that touches the filesystem.
//!
//! `regenerate_fixtures` hand-builds the plain (ASCII) files, maxval 1000, a
//! PAM without TUPLTYPE and two concatenated images. Every plain file holds a
//! lone CR, so git sees it as binary and `core.autocrlf` leaves its bytes be.
//! Header comments sit only where the `image` oracle reads them the same way.
//!
//! `regenerate_ffmpeg_fixtures` runs ffmpeg 6.0 (on PATH); each file comes
//! from one command, `<fmt>` and `<size>` as in the table there:
//!
//! ```text
//! ffmpeg -f lavfi -i testsrc2=size=<size> -vf format=<fmt> -frames:v 1 \
//!     -pix_fmt <fmt> tests/fixtures/<name>
//! ```

use std::path::PathBuf;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn write(name: &str, bytes: &[u8]) {
    std::fs::write(fixtures_dir().join(name), bytes).expect("write fixture");
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    std::fs::create_dir_all(fixtures_dir()).expect("create fixtures dir");

    // 5x4 plain bitmap: CR, tab, VT, FF, comments, digits without spaces.
    write(
        "pnm-p1-plain.pbm",
        b"P1\r# odd whitespace\n5\t# width\n 4\n10101\x0b01010\x0c1 1 1 0 0\n0\t0\t1\t1\t1\n",
    );

    // 4x4 plain greymap, maxval 15 (one 8-bit step is 17).
    write(
        "pnm-p2-plain.pgm",
        b"P2\n# 4x4, maxval 15\n4  4\r15\n 0 1 2 3\n\t4 5 6 7 \x0c8 9 10 11  \x0b\n12 13 14 15\n",
    );

    // 3x2 plain pixmap, maxval 100: 10, 30, 50, 70 and 90 scale to exact halves.
    write(
        "pnm-p3-plain.ppm",
        b"P3\r\n# maxval 100\n3 2\n# between header numbers\n100\n\
          0 0 0  100 100 100  50 25 10\n10 30 70\t90 99 1\r1 2 3\n",
    );

    // 32x32 raw greymap, maxval 1000: two bytes per sample, 0 to 1000.
    let mut maxval_1000 = b"P5\n32 32\n1000\n".to_vec();
    for index in 0..1024u32 {
        let value = (index * 1000 / 1023) as u16;
        maxval_1000.extend_from_slice(&value.to_be_bytes());
    }
    write("pnm-p5-maxval1000.pgm", &maxval_1000);

    // 5x3 PAM without TUPLTYPE: DEPTH 2 is grey + alpha.
    let mut gray_alpha =
        b"P7\n# no TUPLTYPE\nWIDTH 5\nHEIGHT 3\nDEPTH 2\nMAXVAL 255\nENDHDR\n".to_vec();
    for index in 0..15u8 {
        gray_alpha.extend_from_slice(&[index * 17, 255 - index * 17]);
    }
    write("pnm-p7-graya.pam", &gray_alpha);

    // A 2x2 P6 followed by a 3x1 P5: decoders read the first.
    let mut concat = b"P6\n2 2\n255\n".to_vec();
    concat.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
    concat.extend_from_slice(b"P5\n3 1\n255\n\x10\x20\x30");
    write("pnm-concat.ppm", &concat);
}

#[test]
#[ignore]
fn regenerate_ffmpeg_fixtures() {
    for (name, pixel_format, size) in [
        ("pnm-p6.ppm", "rgb24", "64x48"),
        ("pnm-p5.pgm", "gray", "64x48"),
        // 60 is not a multiple of 8: every row ends with 4 padding bits.
        ("pnm-p4.pbm", "monob", "60x36"),
        ("pnm-p6-16bit.ppm", "rgb48be", "64x48"),
        ("pnm-p5-16bit.pgm", "gray16be", "64x48"),
        ("pnm-p7-rgba.pam", "rgba", "64x48"),
    ] {
        let path = fixtures_dir().join(name);
        let status = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", &format!("testsrc2=size={size}")])
            .args(["-vf", &format!("format={pixel_format}")])
            .args(["-frames:v", "1", "-pix_fmt", pixel_format])
            .arg(&path)
            .status()
            .expect("run ffmpeg");
        assert!(status.success(), "ffmpeg {name}");
    }
}
