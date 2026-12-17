//! Test-only fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-png --lib -- --ignored regenerate_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem. The encoder
//! here writes any colour type and bit depth, plain or Adam7, cycling filters
//! 0-4 by row; ffmpeg cannot write 2/4-bit or interlaced PNGs. The
//! `png-ffmpeg-*.png` fixtures come from ffmpeg 6.0, with `<fmt>` one of
//! `rgb48be`, `gray16be`, `rgba64be`, `ya16be`, `monob`:
//!
//! ```text
//! ffmpeg -f lavfi -i testsrc=size=23x17 -frames:v 1 -pix_fmt <fmt> -pred mixed \
//!     -bitexact png-ffmpeg-<name>.png
//! ```
//!
//! `oracle_sweep_matches_image` runs the same encoder in memory over every
//! colour type, bit depth, interlace and tRNS choice at every size up to 9x9.

use std::path::PathBuf;

use primateria_core::{DecodeContext, Decoder, Limits};

use crate::chunk::write_chunk;
use crate::decoder::ADAM7;
use crate::encoder::PNG_SIGNATURE;
use crate::unfilter::paeth;
use crate::PngDecoder;

/// Every colour type with the bit depths the spec allows for it.
const COMBOS: [(u8, &[u8]); 5] = [
    (0, &[1, 2, 4, 8, 16]),
    (2, &[8, 16]),
    (3, &[1, 2, 4, 8]),
    (4, &[8, 16]),
    (6, &[8, 16]),
];

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

#[derive(Clone, Copy)]
struct Spec {
    width: usize,
    height: usize,
    colour_type: u8,
    depth: u8,
    interlaced: bool,
    /// Gray and RGB: key on pixel 0. Palette: alpha for the first half.
    trns: bool,
}

fn channels(colour_type: u8) -> usize {
    match colour_type {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    }
}

/// xorshift32 samples in range for `depth`. Pixel 1 misses the pixel-0 key by
/// one in the last channel; the middle pixel hits it.
fn samples(spec: Spec) -> Vec<u16> {
    let channels = channels(spec.colour_type);
    let pixels = spec.width * spec.height;
    let max = if spec.depth == 16 {
        u16::MAX
    } else {
        (1 << spec.depth) - 1
    };
    let mut state = 0x9E37_79B9u32;
    let mut out: Vec<u16> = (0..pixels * channels)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as u16 & max
        })
        .collect();
    out.copy_within(0..channels, pixels / 2 * channels);
    if pixels > 1 {
        out.copy_within(0..channels, channels);
        out[2 * channels - 1] ^= 1;
    }
    out
}

/// One row of samples as PNG bytes: MSB-first packing below 8 bits, big-endian at 16.
fn pack(row: &[u16], depth: u8) -> Vec<u8> {
    if depth == 16 {
        return row.iter().flat_map(|s| s.to_be_bytes()).collect();
    }
    let depth = usize::from(depth);
    let mut out = vec![0u8; (row.len() * depth).div_ceil(8)];
    for (i, &sample) in row.iter().enumerate() {
        let bit = i * depth;
        out[bit / 8] |= (sample as u8) << (8 - depth - bit % 8);
    }
    out
}

fn filter_row(kind: u8, row: &[u8], prev: &[u8], bpp: usize) -> Vec<u8> {
    (0..row.len())
        .map(|i| {
            let a = if i >= bpp { row[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            let predictor = match kind {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                _ => paeth(a, b, c),
            };
            row[i].wrapping_sub(predictor)
        })
        .collect()
}

fn encode(spec: Spec, samples: &[u16]) -> Vec<u8> {
    let channels = channels(spec.colour_type);
    let bpp = (channels * usize::from(spec.depth)).div_ceil(8);
    let grid: &[(usize, usize, usize, usize)] = if spec.interlaced {
        &ADAM7
    } else {
        &[(0, 0, 1, 1)]
    };

    let mut raw = Vec::new();
    for &(x0, y0, dx, dy) in grid {
        let mut prev: Vec<u8> = Vec::new();
        for (index, y) in (y0..spec.height).step_by(dy).enumerate() {
            let row: Vec<u16> = (x0..spec.width)
                .step_by(dx)
                .flat_map(|x| {
                    let at = (y * spec.width + x) * channels;
                    samples[at..at + channels].iter().copied()
                })
                .collect();
            if row.is_empty() {
                break; // empty pass: no filter bytes either
            }
            let bytes = pack(&row, spec.depth);
            prev.resize(bytes.len(), 0);
            let kind = ((x0 + y0 + index) % 5) as u8;
            raw.push(kind);
            raw.extend_from_slice(&filter_row(kind, &bytes, &prev, bpp));
            prev = bytes;
        }
    }

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(spec.width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(spec.height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[
        spec.depth,
        spec.colour_type,
        0,
        0,
        u8::from(spec.interlaced),
    ]);

    let mut out = PNG_SIGNATURE.to_vec();
    write_chunk(&mut out, *b"IHDR", &ihdr).unwrap();
    if spec.colour_type == 3 {
        let entries = 1usize << spec.depth;
        let palette: Vec<u8> = (0..entries)
            .flat_map(|i| [(i * 67) as u8, (i * 151) as u8, 255 - i as u8])
            .collect();
        write_chunk(&mut out, *b"PLTE", &palette).unwrap();
        if spec.trns {
            let alpha: Vec<u8> = (0..entries / 2).map(|i| (i * 97) as u8).collect();
            write_chunk(&mut out, *b"tRNS", &alpha).unwrap();
        }
    } else if spec.trns {
        write_chunk(&mut out, *b"tRNS", &pack(&samples[..channels], 16)).unwrap();
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9);
    write_chunk(&mut out, *b"IDAT", &compressed).unwrap();
    write_chunk(&mut out, *b"IEND", &[]).unwrap();
    out
}

fn png(spec: Spec) -> Vec<u8> {
    encode(spec, &samples(spec))
}

#[test]
fn oracle_sweep_matches_image() {
    for (colour_type, depths) in COMBOS {
        for &depth in depths {
            let trns_choices: &[bool] = if matches!(colour_type, 0 | 2 | 3) {
                &[false, true]
            } else {
                &[false]
            };
            for &trns in trns_choices {
                for interlaced in [false, true] {
                    for width in 1..=9 {
                        for height in 1..=9 {
                            let spec = Spec {
                                width,
                                height,
                                colour_type,
                                depth,
                                interlaced,
                                trns,
                            };
                            let bytes = png(spec);
                            let ours = PngDecoder
                                .decode(&bytes, &DecodeContext::new(&Limits::default()))
                                .unwrap();
                            let oracle = image::load_from_memory(&bytes).unwrap().to_rgba8();
                            assert_eq!(
                                ours.as_image().unwrap().buffer.data,
                                oracle.as_raw().as_slice(),
                                "colour type {colour_type}, depth {depth}, trns {trns}, \
                                 interlaced {interlaced}, {width}x{height}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "writes tests/fixtures; run explicitly to regenerate"]
fn regenerate_fixtures() {
    std::fs::create_dir_all(fixtures_dir()).expect("create fixtures dir");
    for (colour_type, depths) in COMBOS {
        let kind = match colour_type {
            0 => "gray",
            2 => "rgb",
            3 => "palette",
            4 => "graya",
            _ => "rgba",
        };
        for &depth in depths {
            // Plain gray/RGB carry a tRNS key; the Adam7 ones do not. Palettes
            // carry a partial tRNS when plain.
            for interlaced in [false, true] {
                let spec = Spec {
                    width: 13,
                    height: 11,
                    colour_type,
                    depth,
                    interlaced,
                    trns: !interlaced && colour_type != 4 && colour_type != 6,
                };
                let suffix = match (interlaced, colour_type) {
                    (true, _) => "-adam7",
                    (false, 0 | 2) => "-trns",
                    (false, _) => "",
                };
                let name = format!("png-{kind}{depth}{suffix}.png");
                std::fs::write(fixtures_dir().join(name), png(spec)).expect("write fixture");
            }
        }
    }
}
