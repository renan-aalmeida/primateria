//! Test-only fixture regeneration and a multi-scan JPEG writer. Run with:
//!
//! ```text
//! cargo test -p primateria-format-jpeg --lib -- --ignored regenerate_fixtures
//! ```
//!
//! `write_scans` writes sequential or progressive Huffman JPEG from any scan
//! script, with optimal Huffman tables per scan (redefined by a DHT before
//! every scan, as libjpeg does for progressive output) and optional restart
//! markers. The progressive coder follows libjpeg's `jcphuff.c`.
//!
//! This is the only place in the crate that touches the filesystem.

use std::path::PathBuf;

use primateria_core::{DecodeContext, Decoder, Limits};

use crate::colour;
use crate::encoder::{
    magnitude, quantized_block, write_app0, write_dht, write_dqt, write_jpeg, write_sof, BitWriter,
    EncComponent, QUALITY,
};
use crate::huffman::EncodeTable;
use crate::quant::{scaled_table, ANNEX_K_CHROMA, ANNEX_K_LUMA, ZIGZAG};

/// One scan: frame component indices, spectral band `ss..=se` and the
/// successive approximation bit positions.
pub(crate) struct ScanSpec {
    pub components: &'static [usize],
    pub ss: usize,
    pub se: usize,
    pub ah: u32,
    pub al: u32,
}

const fn scan(components: &'static [usize], ss: usize, se: usize, ah: u32, al: u32) -> ScanSpec {
    ScanSpec {
        components,
        ss,
        se,
        ah,
        al,
    }
}

/// libjpeg's `jpeg_simple_progression` for YCbCr: spectral selection plus
/// successive approximation.
pub(crate) const YCC_SUCCESSIVE: &[ScanSpec] = &[
    scan(&[0, 1, 2], 0, 0, 0, 1),
    scan(&[0], 1, 5, 0, 2),
    scan(&[2], 1, 63, 0, 1),
    scan(&[1], 1, 63, 0, 1),
    scan(&[0], 6, 63, 0, 2),
    scan(&[0], 1, 63, 2, 1),
    scan(&[0, 1, 2], 0, 0, 1, 0),
    scan(&[2], 1, 63, 1, 0),
    scan(&[1], 1, 63, 1, 0),
    scan(&[0], 1, 63, 1, 0),
];
/// Spectral selection only.
pub(crate) const YCC_SPECTRAL: &[ScanSpec] = &[
    scan(&[0, 1, 2], 0, 0, 0, 0),
    scan(&[0], 1, 5, 0, 0),
    scan(&[2], 1, 63, 0, 0),
    scan(&[1], 1, 63, 0, 0),
    scan(&[0], 6, 63, 0, 0),
];
/// libjpeg's `jpeg_simple_progression` for one component.
pub(crate) const GRAY_SUCCESSIVE: &[ScanSpec] = &[
    scan(&[0], 0, 0, 0, 1),
    scan(&[0], 1, 5, 0, 2),
    scan(&[0], 6, 63, 0, 2),
    scan(&[0], 1, 63, 2, 1),
    scan(&[0], 0, 0, 1, 0),
    scan(&[0], 1, 63, 1, 0),
];
pub(crate) const GRAY_SPECTRAL: &[ScanSpec] = &[
    scan(&[0], 0, 0, 0, 0),
    scan(&[0], 1, 5, 0, 0),
    scan(&[0], 6, 63, 0, 0),
];
/// Sequential, one scan per component.
pub(crate) const YCC_NON_INTERLEAVED: &[ScanSpec] = &[
    scan(&[0], 0, 63, 0, 0),
    scan(&[1], 0, 63, 0, 0),
    scan(&[2], 0, 63, 0, 0),
];
/// Sequential, Cr first on its own, then Y and Cb interleaved.
pub(crate) const YCC_PARTLY_INTERLEAVED: &[ScanSpec] =
    &[scan(&[2], 0, 63, 0, 0), scan(&[0, 1], 0, 63, 0, 0)];

pub(crate) const YCC_444: &[(u8, u8)] = &[(1, 1), (1, 1), (1, 1)];
pub(crate) const YCC_420: &[(u8, u8)] = &[(2, 2), (1, 1), (1, 1)];
pub(crate) const GRAY: &[(u8, u8)] = &[(1, 1)];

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

/// A smooth colour gradient plus a luma-only checker and noise texture.
/// The texture adds the same amount to R, G and B, so chroma stays smooth
/// (subsampled fixtures stay within the upsampling tolerance) while luma
/// gets many AC coefficients, long zero runs and refinement bits.
fn textured_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut state = 0x2468_ACE1u32;
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (state >> 24) as i32 % 13 - 6;
            let checker = if (x / 3 + y / 5) % 2 == 0 { 24 } else { -24 };
            let texture = checker + noise;
            let r = 40 + (x * 160 / (width - 1)) as i32 + texture;
            let g = 40 + (y * 160 / (height - 1)) as i32 + texture;
            let b = 40 + ((x + y) * 160 / (width + height - 2)) as i32 + texture;
            data.extend([r, g, b].map(|channel| channel.clamp(0, 255) as u8));
            data.push(255);
        }
    }
    data
}

/// Builds `textured_rgba` component planes for `factors` (Y alone for one
/// factor; chroma subsampled by nearest sample) and hands them to `write`.
pub(crate) fn with_components<R>(
    width: u16,
    height: u16,
    factors: &[(u8, u8)],
    write: impl FnOnce(&[EncComponent<'_>]) -> R,
) -> R {
    let (width, height) = (usize::from(width), usize::from(height));
    let ycc: Vec<[u8; 3]> = textured_rgba(width as u32, height as u32)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| {
            let (y, cb, cr) = colour::rgb_to_ycbcr(pixel[0], pixel[1], pixel[2]);
            [y, cb, cr]
        })
        .collect();
    let max_h = usize::from(factors.iter().map(|&(h, _)| h).max().unwrap_or(1));
    let max_v = usize::from(factors.iter().map(|&(_, v)| v).max().unwrap_or(1));
    let planes: Vec<(Vec<u8>, usize, usize)> = factors
        .iter()
        .enumerate()
        .map(|(channel, &(h, v))| {
            let (h, v) = (usize::from(h), usize::from(v));
            let plane_width = (width * h).div_ceil(max_h);
            let plane_height = (height * v).div_ceil(max_v);
            let samples = (0..plane_height)
                .flat_map(|y| (0..plane_width).map(move |x| (x, y)))
                .map(|(x, y)| ycc[(y * max_v / v) * width + x * max_h / h][channel])
                .collect();
            (samples, plane_width, plane_height)
        })
        .collect();
    let components: Vec<EncComponent<'_>> = planes
        .iter()
        .zip(factors)
        .enumerate()
        .map(
            |(index, ((samples, sample_width, sample_height), &(h, v)))| EncComponent {
                h,
                v,
                samples,
                sample_width: *sample_width,
                sample_height: *sample_height,
                quant_table: u8::from(index > 0),
            },
        )
        .collect();
    write(&components)
}

/// Writes a JPEG with frame `marker` (`0xC0` sequential, `0xC2` progressive)
/// whose scans follow `script`.
pub(crate) fn write_scans(
    marker: u8,
    width: u16,
    height: u16,
    components: &[EncComponent<'_>],
    script: &[ScanSpec],
    restart_interval: u16,
) -> Vec<u8> {
    let quant = [
        scaled_table(&ANNEX_K_LUMA, QUALITY),
        scaled_table(&ANNEX_K_CHROMA, QUALITY),
    ];
    let max_h = components.iter().map(|c| u32::from(c.h)).max().unwrap_or(1);
    let max_v = components.iter().map(|c| u32::from(c.v)).max().unwrap_or(1);
    let mcu_cols = u32::from(width).div_ceil(max_h * 8);
    let mcu_rows = u32::from(height).div_ceil(max_v * 8);
    // Every block's quantised coefficients, MCU-padded, row-major.
    let coefficients: Vec<Vec<[i32; 64]>> = components
        .iter()
        .map(|component| {
            let wide = mcu_cols * u32::from(component.h);
            let high = mcu_rows * u32::from(component.v);
            let table = &quant[usize::from(component.quant_table.min(1))];
            (0..high)
                .flat_map(|y| (0..wide).map(move |x| (x, y)))
                .map(|(x, y)| quantized_block(component, x, y, table))
                .collect()
        })
        .collect();

    let mut out = vec![0xFF, 0xD8];
    write_app0(&mut out, None);
    write_dqt(&mut out, 0, &quant[0]);
    write_dqt(&mut out, 1, &quant[1]);
    write_sof(&mut out, marker, width, height, components);
    if restart_interval != 0 {
        out.extend_from_slice(&[0xFF, 0xDD, 0x00, 0x04]);
        out.extend_from_slice(&restart_interval.to_be_bytes());
    }
    for spec in script {
        let interleaved = spec.components.len() > 1;
        let (cols, rows) = if interleaved {
            (mcu_cols, mcu_rows)
        } else {
            let component = &components[spec.components[0]];
            let samples_wide = (u32::from(width) * u32::from(component.h)).div_ceil(max_h);
            let samples_high = (u32::from(height) * u32::from(component.v)).div_ceil(max_v);
            (samples_wide.div_ceil(8), samples_high.div_ceil(8))
        };

        let mut coder = ScanCoder::default();
        let mut predictors = [0i32; 4];
        let mut mcu = 0u32;
        for row in 0..rows {
            for col in 0..cols {
                if restart_interval != 0
                    && mcu != 0
                    && mcu.is_multiple_of(u32::from(restart_interval))
                {
                    coder.flush_eob_run();
                    coder.tokens.push(Token::Restart);
                    predictors = [0; 4];
                }
                for (position, &index) in spec.components.iter().enumerate() {
                    let component = &components[index];
                    let (h, v) = if interleaved {
                        (u32::from(component.h), u32::from(component.v))
                    } else {
                        (1, 1)
                    };
                    let wide = mcu_cols * u32::from(component.h);
                    for block_y in 0..v {
                        for block_x in 0..h {
                            let at = (row * v + block_y) * wide + col * h + block_x;
                            let block = &coefficients[index][at as usize];
                            coder.ac_table = 4 + position;
                            coder.block(spec, block, position, &mut predictors[position]);
                        }
                    }
                }
                mcu += 1;
            }
        }
        coder.flush_eob_run();
        write_scan(&mut out, spec, &coder.tokens);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

enum Token {
    /// A Huffman symbol for table slot 0..4 (DC) or 4..8 (AC).
    Symbol(usize, u8),
    Bits(u32, u32),
    Restart,
}

/// Records one scan's symbols and raw bits, so its optimal Huffman tables can
/// be built before anything is written.
#[derive(Default)]
struct ScanCoder {
    tokens: Vec<Token>,
    ac_table: usize,
    eob_run: u32,
    /// Correction bits owed by the blocks of the pending EOB run.
    eob_bits: Vec<u32>,
}

impl ScanCoder {
    fn symbol(&mut self, table: usize, symbol: u8) {
        self.tokens.push(Token::Symbol(table, symbol));
    }

    fn bits(&mut self, value: u32, count: u32) {
        if count > 0 {
            self.tokens.push(Token::Bits(value, count));
        }
    }

    fn block(&mut self, spec: &ScanSpec, block: &[i32; 64], position: usize, predictor: &mut i32) {
        match (spec.ss, spec.ah) {
            (0, 0) => {
                let value = block[0] >> spec.al;
                let (category, bits) = magnitude(value - *predictor);
                *predictor = value;
                self.symbol(position, category as u8);
                self.bits(bits, category);
                if spec.se > 0 {
                    // Sequential: the AC band follows and every block ends its own EOB.
                    self.ac_first(block, 1, spec.se, 0);
                    self.flush_eob_run();
                }
            }
            (0, _) => self.bits(((block[0] >> spec.al) & 1) as u32, 1),
            (_, 0) => self.ac_first(block, spec.ss, spec.se, spec.al),
            _ => self.ac_refine(block, spec.ss, spec.se, spec.al),
        }
    }

    /// Emits the pending EOB run, then the correction bits it carries.
    fn flush_eob_run(&mut self) {
        if self.eob_run == 0 {
            return;
        }
        let size = 31 - self.eob_run.leading_zeros();
        self.symbol(self.ac_table, (size << 4) as u8);
        self.bits(self.eob_run & ((1 << size) - 1), size);
        self.eob_run = 0;
        for bit in std::mem::take(&mut self.eob_bits) {
            self.bits(bit, 1);
        }
    }

    fn ac_first(&mut self, block: &[i32; 64], ss: usize, se: usize, al: u32) {
        let mut run = 0u32;
        for &natural in &ZIGZAG[ss..=se] {
            let value = block[natural];
            let shifted = (value.unsigned_abs() >> al) as i32;
            if shifted == 0 {
                run += 1;
                continue;
            }
            self.flush_eob_run();
            while run > 15 {
                self.symbol(self.ac_table, 0xF0);
                run -= 16;
            }
            let (category, bits) = magnitude(if value < 0 { -shifted } else { shifted });
            self.symbol(self.ac_table, ((run << 4) | category) as u8);
            self.bits(bits, category);
            run = 0;
        }
        if run > 0 {
            self.eob_run += 1;
            if self.eob_run == 0x7FFF {
                self.flush_eob_run();
            }
        }
    }

    fn ac_refine(&mut self, block: &[i32; 64], ss: usize, se: usize, al: u32) {
        let absolute = |k: usize| block[ZIGZAG[k]].unsigned_abs() >> al;
        // Past the last newly non-zero coefficient, zero runs fold into the EOB.
        let last_new = (ss..=se).rev().find(|&k| absolute(k) == 1).unwrap_or(0);
        let mut run = 0u32;
        let mut pending = Vec::new();
        for k in ss..=se {
            let value = absolute(k);
            if value == 0 {
                run += 1;
                continue;
            }
            while run > 15 && k <= last_new {
                self.flush_eob_run();
                self.symbol(self.ac_table, 0xF0);
                run -= 16;
                for bit in pending.drain(..) {
                    self.bits(bit, 1);
                }
            }
            if value > 1 {
                pending.push(value & 1);
                continue;
            }
            self.flush_eob_run();
            self.symbol(self.ac_table, ((run << 4) | 1) as u8);
            self.bits(u32::from(block[ZIGZAG[k]] >= 0), 1);
            for bit in pending.drain(..) {
                self.bits(bit, 1);
            }
            run = 0;
        }
        if run > 0 || !pending.is_empty() {
            self.eob_run += 1;
            self.eob_bits.extend(pending);
            if self.eob_run == 0x7FFF {
                self.flush_eob_run();
            }
        }
    }
}

/// Writes the scan's DHT segments, its SOS header and its entropy data.
fn write_scan(out: &mut Vec<u8>, spec: &ScanSpec, tokens: &[Token]) {
    let mut frequencies = [[0u32; 256]; 8];
    for token in tokens {
        if let Token::Symbol(table, symbol) = *token {
            frequencies[table][usize::from(symbol)] += 1;
        }
    }
    let mut tables: [Option<EncodeTable>; 8] = std::array::from_fn(|_| None);
    for (slot, counts) in frequencies.iter().enumerate() {
        if counts.iter().any(|&count| count > 0) {
            let (lengths, symbols) = optimal_table(counts);
            let class = if slot < 4 { 0x00 } else { 0x10 };
            write_dht(out, class | (slot % 4) as u8, &lengths, &symbols);
            tables[slot] = Some(EncodeTable::from_spec(&lengths, &symbols));
        }
    }

    out.extend_from_slice(&[0xFF, 0xDA]);
    out.extend_from_slice(&(6 + 2 * spec.components.len() as u16).to_be_bytes());
    out.push(spec.components.len() as u8);
    for (position, &index) in spec.components.iter().enumerate() {
        // Selectors name only tables the scan uses; the other one is 0.
        let dc = if spec.ss == 0 { position as u8 } else { 0 };
        let ac = if spec.se > 0 { position as u8 } else { 0 };
        out.push(index as u8 + 1);
        out.push((dc << 4) | ac);
    }
    out.extend_from_slice(&[
        spec.ss as u8,
        spec.se as u8,
        ((spec.ah << 4) | spec.al) as u8,
    ]);

    let mut writer = BitWriter::new();
    let mut restarts = 0u8;
    for token in tokens {
        match *token {
            Token::Symbol(slot, symbol) => {
                let table = tables[slot].as_ref().expect("table built from the tokens");
                let (code, length) = table.code(symbol);
                writer.write_bits(u32::from(code), u32::from(length));
            }
            Token::Bits(value, count) => writer.write_bits(value, count),
            Token::Restart => {
                out.extend(std::mem::replace(&mut writer, BitWriter::new()).finish());
                out.extend_from_slice(&[0xFF, 0xD0 + (restarts & 7)]);
                restarts = restarts.wrapping_add(1);
            }
        }
    }
    out.extend(writer.finish());
}

/// Optimal code lengths limited to 16 bits, as libjpeg's
/// `jpeg_gen_optimal_table` (T.81 K.2). Returns DHT counts and symbols.
fn optimal_table(frequencies: &[u32; 256]) -> ([u8; 16], Vec<u8>) {
    const NONE: usize = usize::MAX;
    let mut freq = [0u64; 257];
    for (slot, &count) in freq.iter_mut().zip(frequencies) {
        *slot = u64::from(count);
    }
    freq[256] = 1; // Reserves one code point so no real code is all ones.
    let mut code_size = [0usize; 257];
    let mut others = [NONE; 257];
    loop {
        // The two smallest non-zero frequencies; ties go to the larger symbol.
        let mut c1 = NONE;
        let mut c2 = NONE;
        let mut v1 = u64::MAX;
        let mut v2 = u64::MAX;
        for (symbol, &count) in freq.iter().enumerate() {
            if count != 0 && count <= v1 {
                v1 = count;
                c1 = symbol;
            }
        }
        for (symbol, &count) in freq.iter().enumerate() {
            if count != 0 && count <= v2 && symbol != c1 {
                v2 = count;
                c2 = symbol;
            }
        }
        if c2 == NONE {
            break;
        }
        freq[c1] += freq[c2];
        freq[c2] = 0;
        for start in [c1, c2] {
            let mut node = start;
            code_size[node] += 1;
            while others[node] != NONE {
                node = others[node];
                code_size[node] += 1;
            }
            if start == c1 {
                others[node] = c2;
            }
        }
    }

    let mut bits = vec![0u32; 258];
    for &size in &code_size {
        if size > 0 {
            bits[size] += 1;
        }
    }
    for length in (17..bits.len()).rev() {
        while bits[length] > 0 {
            let mut shorter = length - 2;
            while bits[shorter] == 0 {
                shorter -= 1;
            }
            bits[length] -= 2;
            bits[length - 1] += 1;
            bits[shorter + 1] += 2;
            bits[shorter] -= 1;
        }
    }
    let mut longest = 16;
    while bits[longest] == 0 {
        longest -= 1;
    }
    bits[longest] -= 1; // Drops the reserved code point.

    let mut lengths = [0u8; 16];
    for (length, slot) in lengths.iter_mut().enumerate() {
        *slot = bits[length + 1] as u8;
    }
    let mut symbols = Vec::new();
    for size in 1..=256 {
        for (symbol, &symbol_size) in code_size[..256].iter().enumerate() {
            if symbol_size == size {
                symbols.push(symbol as u8);
            }
        }
    }
    (lengths, symbols)
}

/// Progressive and multi-scan sequential fixtures: name, size, sampling,
/// frame marker, scan script and restart interval.
type MultiScanFixture = (
    &'static str,
    u16,
    u16,
    &'static [(u8, u8)],
    u8,
    &'static [ScanSpec],
    u16,
);

const MULTI_SCAN_FIXTURES: [MultiScanFixture; 7] = [
    (
        "jpeg-progressive-444.jpg",
        64,
        48,
        YCC_444,
        0xC2,
        YCC_SUCCESSIVE,
        0,
    ),
    (
        "jpeg-progressive-444-spectral.jpg",
        53,
        35,
        YCC_444,
        0xC2,
        YCC_SPECTRAL,
        0,
    ),
    (
        "jpeg-progressive-420.jpg",
        61,
        37,
        YCC_420,
        0xC2,
        YCC_SUCCESSIVE,
        0,
    ),
    (
        "jpeg-progressive-420-restart.jpg",
        75,
        51,
        YCC_420,
        0xC2,
        YCC_SUCCESSIVE,
        3,
    ),
    (
        "jpeg-progressive-gray.jpg",
        45,
        29,
        GRAY,
        0xC2,
        GRAY_SUCCESSIVE,
        0,
    ),
    (
        "jpeg-progressive-gray-restart.jpg",
        37,
        23,
        GRAY,
        0xC2,
        GRAY_SPECTRAL,
        5,
    ),
    // 4:4:4 because the oracle (zune-jpeg) misplaces blocks of subsampled
    // non-interleaved sequential scans; unit tests cover those against the
    // baseline encoder instead.
    (
        "jpeg-baseline-noninterleaved.jpg",
        59,
        43,
        YCC_444,
        0xC0,
        YCC_NON_INTERLEAVED,
        4,
    ),
];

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

    // 4:2:0 through the encoder's own option.
    let image = primateria_core::Image::new(
        primateria_core::ImageBuffer::rgba8(64, 64, gradient_rgba(64, 64)).unwrap(),
    );
    let opts = primateria_core::EncodeOptions::default()
        .with_subsampling(primateria_core::Subsampling::Y420);
    let buffer = primateria_core::Encoder::encode(
        &crate::JpegEncoder,
        &primateria_core::Object::Image(image),
        &opts,
    )
    .expect("encode 4:2:0 fixture");
    std::fs::write(dir.join("baseline-420.jpg"), &buffer).expect("write 4:2:0 fixture");

    for (name, width, height, factors, marker, script, restart) in MULTI_SCAN_FIXTURES {
        let buffer = with_components(width, height, factors, |components| {
            write_scans(marker, width, height, components, script, restart)
        });
        std::fs::write(dir.join(name), &buffer).expect("write multi-scan fixture");
    }
}

#[test]
fn optimal_table_is_a_valid_canonical_code() {
    let mut frequencies = [0u32; 256];
    for (symbol, slot) in frequencies.iter_mut().enumerate() {
        *slot = (symbol as u32 * 7919) % 101;
    }
    let (lengths, symbols) = optimal_table(&frequencies);
    let used = frequencies.iter().filter(|&&count| count > 0).count();
    assert_eq!(symbols.len(), used);
    assert_eq!(lengths.iter().map(|&n| usize::from(n)).sum::<usize>(), used);
    crate::huffman::DecodeTable::from_dht(&lengths, symbols).expect("decodable table");

    let mut single = [0u32; 256];
    single[0x10] = 5;
    let (lengths, symbols) = optimal_table(&single);
    assert_eq!((lengths[0], symbols), (1, vec![0x10]));
}

#[test]
fn written_scans_are_deterministic() {
    let write = || {
        with_components(23, 17, YCC_420, |components| {
            write_scans(0xC2, 23, 17, components, YCC_SUCCESSIVE, 2)
        })
    };
    assert_eq!(write(), write());
}

#[test]
fn interleaved_sequential_output_matches_the_baseline_encoder_pixels() {
    // Same coefficients, different Huffman tables: decoded pixels agree.
    let decode = |bytes: &[u8]| {
        let object = crate::JpegDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode");
        object.as_image().expect("image").buffer.data.clone()
    };
    let all = [scan(&[0, 1, 2], 0, 63, 0, 0)];
    let (baseline, ours) = with_components(21, 13, YCC_420, |components| {
        (
            write_jpeg(21, 13, components),
            write_scans(0xC0, 21, 13, components, &all, 0),
        )
    });
    assert_ne!(baseline, ours);
    assert_eq!(decode(&baseline), decode(&ours));
}
