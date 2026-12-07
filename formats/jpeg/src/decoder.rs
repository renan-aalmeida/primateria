//! Baseline sequential (`SOF0`) JPEG decoder producing `Rgba8`.
//!
//! Grayscale input is replicated to RGB and alpha is always 255. Chroma
//! upsampling is nearest-neighbour, i.e. each chroma sample is repeated over
//! its `max_h / h_i` by `max_v / v_i` output region.

use midas_core::{Decoder, Error, Image, ImageBuffer, Limits, Object, PixelFormat, Result};

use crate::bitreader::BitReader;
use crate::colour::DecodeTables;
use crate::huffman::{receive_extend, DecodeTable};
use crate::idct::idct_islow;
use crate::marker::{self, ParsedHeader};
use crate::quant::ZIGZAG;

#[derive(Debug, Default, Clone, Copy)]
pub struct JpegDecoder;

impl Decoder for JpegDecoder {
    fn decode(&self, input: &[u8], limits: &Limits) -> Result<Object> {
        limits.check_input_len(input.len())?;
        let header = marker::parse_header(input)?;
        decode_frame(input, header, limits)
    }
}

struct Plane {
    width: usize,
    data: Vec<u8>,
}

impl Plane {
    fn new(blocks_wide: u32, blocks_high: u32) -> Result<Self> {
        let width = usize::try_from(blocks_wide)
            .ok()
            .and_then(|value| value.checked_mul(8))
            .ok_or(Error::LimitExceeded("pixels"))?;
        let height = usize::try_from(blocks_high)
            .ok()
            .and_then(|value| value.checked_mul(8))
            .ok_or(Error::LimitExceeded("pixels"))?;
        let length = width
            .checked_mul(height)
            .ok_or(Error::LimitExceeded("pixels"))?;
        Ok(Plane {
            width,
            data: vec![0u8; length],
        })
    }

    fn write_block(&mut self, block_col: u32, block_row: u32, samples: &[u8; 64]) {
        let x0 = block_col as usize * 8;
        let y0 = block_row as usize * 8;
        for y in 0..8 {
            let row = (y0 + y) * self.width;
            for x in 0..8 {
                if let Some(slot) = self.data.get_mut(row + x0 + x) {
                    *slot = samples[y * 8 + x];
                }
            }
        }
    }

    fn at(&self, x: usize, y: usize) -> u8 {
        self.data
            .get(y.saturating_mul(self.width).saturating_add(x))
            .copied()
            .unwrap_or(0)
    }
}

/// Largest horizontal and vertical sampling factors among the components.
fn max_sampling(frame: &marker::Frame) -> (u32, u32) {
    let max_h = frame
        .components
        .iter()
        .map(|component| u32::from(component.h))
        .max()
        .unwrap_or(1);
    let max_v = frame
        .components
        .iter()
        .map(|component| u32::from(component.v))
        .max()
        .unwrap_or(1);
    (max_h, max_v)
}

/// Number of MCUs across and down for an image of `width` by `height`.
fn mcu_grid(width: u32, height: u32, max_h: u32, max_v: u32) -> (u32, u32) {
    (width.div_ceil(max_h * 8), height.div_ceil(max_v * 8))
}

fn decode_frame(input: &[u8], header: ParsedHeader, limits: &Limits) -> Result<Object> {
    let width = u32::from(header.frame.width);
    let height = u32::from(header.frame.height);
    limits.check_dimensions(width, height)?;

    let (max_h, max_v) = max_sampling(&header.frame);
    let (mcu_cols, mcu_rows) = mcu_grid(width, height, max_h, max_v);

    let mut planes = Vec::with_capacity(header.frame.components.len());
    for component in &header.frame.components {
        let blocks_wide = mcu_cols
            .checked_mul(u32::from(component.h))
            .ok_or(Error::LimitExceeded("pixels"))?;
        let blocks_high = mcu_rows
            .checked_mul(u32::from(component.v))
            .ok_or(Error::LimitExceeded("pixels"))?;
        planes.push(Plane::new(blocks_wide, blocks_high)?);
    }

    let mut bit_reader = BitReader::new(input, header.entropy_start);
    let mut predictors = vec![0i32; header.frame.components.len()];
    let mut restart_count = 0u32;
    let mut mcu_index = 0u64;

    for mcu_y in 0..mcu_rows {
        for mcu_x in 0..mcu_cols {
            if header.restart_interval != 0
                && mcu_index != 0
                && mcu_index.is_multiple_of(u64::from(header.restart_interval))
            {
                let expected = 0xD0 + (restart_count & 7) as u8;
                bit_reader.read_restart(expected)?;
                predictors.iter_mut().for_each(|predictor| *predictor = 0);
                restart_count = restart_count.wrapping_add(1);
            }

            for scan_component in &header.scan {
                let component = &header.frame.components[scan_component.index];
                let dc_table = header.dc_tables[scan_component.dc_table]
                    .as_ref()
                    .ok_or(Error::Corrupt("jpeg: missing table"))?;
                let ac_table = header.ac_tables[scan_component.ac_table]
                    .as_ref()
                    .ok_or(Error::Corrupt("jpeg: missing table"))?;
                let quant = header.quant_tables[component.quant_table]
                    .as_ref()
                    .ok_or(Error::Corrupt("jpeg: missing table"))?;

                for block_y in 0..u32::from(component.v) {
                    for block_x in 0..u32::from(component.h) {
                        let mut coefficients = [0i32; 64];
                        decode_block(
                            &mut bit_reader,
                            dc_table,
                            ac_table,
                            &mut predictors[scan_component.index],
                            &mut coefficients,
                        )?;
                        let mut samples = [0u8; 64];
                        idct_islow(&coefficients, quant, &mut samples);
                        let plane_col = mcu_x * u32::from(component.h) + block_x;
                        let plane_row = mcu_y * u32::from(component.v) + block_y;
                        planes[scan_component.index].write_block(plane_col, plane_row, &samples);
                    }
                }
            }
            mcu_index += 1;
        }
    }

    // The scan must end at EOI; a second SOS means multiple scans.
    bit_reader.align();
    match bit_reader.read_marker()? {
        0xD9 => {}
        0xDA => return Err(Error::Corrupt("jpeg: multiple scans")),
        _ => return Err(Error::Corrupt("jpeg: unexpected marker")),
    }

    let output_len = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8)
        .ok_or(Error::LimitExceeded("pixels"))?;
    let mut rgba = vec![0u8; output_len];
    let width_usize = width as usize;

    if header.frame.components.len() == 1 {
        let luma = &planes[0];
        for y in 0..height as usize {
            for x in 0..width_usize {
                let value = luma.at(x, y);
                let offset = (y * width_usize + x) * 4;
                rgba[offset..offset + 4].copy_from_slice(&[value, value, value, 255]);
            }
        }
    } else {
        let components = &header.frame.components;
        let chroma = [&components[1], &components[2]];
        let color = DecodeTables::new();
        let luma_h = usize::from(components[0].h);
        let luma_v = usize::from(components[0].v);
        let max_h = max_h as usize;
        let max_v = max_v as usize;
        for y in 0..height as usize {
            for x in 0..width_usize {
                let luma = planes[0].at(x * luma_h / max_h, y * luma_v / max_v);
                let cb_x = x * usize::from(chroma[0].h) / max_h;
                let cb_y = y * usize::from(chroma[0].v) / max_v;
                let cr_x = x * usize::from(chroma[1].h) / max_h;
                let cr_y = y * usize::from(chroma[1].v) / max_v;
                let cb = planes[1].at(cb_x, cb_y);
                let cr = planes[2].at(cr_x, cr_y);
                let [r, g, b] = color.ycbcr_to_rgb(luma, cb, cr);
                let offset = (y * width_usize + x) * 4;
                rgba[offset..offset + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }

    let buffer = ImageBuffer::rgba8(width, height, rgba)?;
    Ok(Object::Image(Image::new(buffer)))
}

fn decode_block(
    bit_reader: &mut BitReader<'_>,
    dc_table: &DecodeTable,
    ac_table: &DecodeTable,
    predictor: &mut i32,
    coefficients: &mut [i32; 64],
) -> Result<()> {
    coefficients.fill(0);

    let category = u32::from(dc_table.decode(bit_reader)?);
    if category > 11 {
        return Err(Error::Corrupt("jpeg: invalid coefficient"));
    }
    let diff = if category == 0 {
        0
    } else {
        receive_extend(bit_reader.read_bits(category)?, category)
    };
    *predictor = predictor.wrapping_add(diff);
    coefficients[0] = *predictor;

    let mut k = 1usize;
    while k < 64 {
        let symbol = ac_table.decode(bit_reader)?;
        let run = usize::from(symbol >> 4);
        let size = u32::from(symbol & 0x0F);
        if size == 0 {
            if run == 15 {
                k += 16;
                continue;
            }
            break; // EOB
        }
        if size > 10 {
            return Err(Error::Corrupt("jpeg: invalid coefficient"));
        }
        k += run;
        if k >= 64 {
            return Err(Error::Corrupt("jpeg: invalid coefficient"));
        }
        let value = receive_extend(bit_reader.read_bits(size)?, size);
        coefficients[ZIGZAG[k]] = value;
        k += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::{write_jpeg, EncComponent};
    use crate::marker::{Component, Frame};

    fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn dht(class: u8, id: u8, symbols: &[u8]) -> Vec<u8> {
        // Give every symbol the same short length where the Kraft sum allows it.
        let count = symbols.len() as u8;
        assert!(
            count.is_power_of_two(),
            "test helper wants 1, 2 or 4 symbols"
        );
        let length = count.trailing_zeros() as u8 + 1;
        let mut payload = vec![(class << 4) | id];
        let mut counts = [0u8; 16];
        counts[(length - 1) as usize] = count;
        payload.extend_from_slice(&counts);
        payload.extend_from_slice(symbols);
        payload
    }

    fn dqt(id: u8) -> Vec<u8> {
        let mut payload = vec![id];
        payload.extend([1u8; 64]);
        payload
    }

    fn grayscale_stream(width: u16, height: u16, entropy: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend(segment(0xDB, &dqt(0)));
        let mut sof = vec![8];
        sof.extend_from_slice(&height.to_be_bytes());
        sof.extend_from_slice(&width.to_be_bytes());
        sof.extend_from_slice(&[1, 1, 0x11, 0]);
        out.extend(segment(0xC0, &sof));
        out.extend(segment(0xC4, &dht(0, 0, &[0])));
        out.extend(segment(0xC4, &dht(1, 0, &[0])));
        out.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        out.extend_from_slice(entropy);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    fn decode_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = JpegDecoder
            .decode(bytes, &Limits::default())
            .expect("decode");
        let image = object.as_image().expect("image");
        (
            image.buffer.width,
            image.buffer.height,
            image.buffer.data.clone(),
        )
    }

    fn find_sof(bytes: &[u8]) -> usize {
        bytes
            .windows(2)
            .position(|window| window == [0xFF, 0xC0])
            .expect("SOF0 marker")
    }

    /// MCU grid and per-plane block dimensions for a sampling layout.
    fn layout(width: u16, height: u16, factors: &[(u8, u8)]) -> ((u32, u32), Vec<(u32, u32)>) {
        let components = factors
            .iter()
            .enumerate()
            .map(|(index, &(h, v))| Component {
                id: (index + 1) as u8,
                h,
                v,
                quant_table: 0,
            })
            .collect();
        let frame = Frame {
            width,
            height,
            components,
        };
        let (max_h, max_v) = max_sampling(&frame);
        let (mcu_cols, mcu_rows) = mcu_grid(u32::from(width), u32::from(height), max_h, max_v);
        let planes = frame
            .components
            .iter()
            .map(|component| {
                (
                    mcu_cols * u32::from(component.h),
                    mcu_rows * u32::from(component.v),
                )
            })
            .collect();
        ((mcu_cols, mcu_rows), planes)
    }

    type LayoutCase = (&'static str, Vec<(u8, u8)>, (u32, u32), Vec<(u32, u32)>);

    #[test]
    fn mcu_grid_and_plane_counts_for_all_layouts_at_odd_size() {
        let cases: Vec<LayoutCase> = vec![
            ("4:4:4", vec![(1, 1); 3], (3, 2), vec![(3, 2); 3]),
            (
                "4:2:2",
                vec![(2, 1), (1, 1), (1, 1)],
                (2, 2),
                vec![(4, 2), (2, 2), (2, 2)],
            ),
            (
                "4:2:0",
                vec![(2, 2), (1, 1), (1, 1)],
                (2, 1),
                vec![(4, 2), (2, 1), (2, 1)],
            ),
            (
                "4:1:1",
                vec![(4, 1), (1, 1), (1, 1)],
                (1, 2),
                vec![(4, 2), (1, 2), (1, 2)],
            ),
            ("gray", vec![(1, 1)], (3, 2), vec![(3, 2)]),
        ];

        for (name, factors, expected_grid, expected_planes) in cases {
            let (grid, planes) = layout(17, 13, &factors);
            assert_eq!(grid, expected_grid, "{name} MCU grid");
            assert_eq!(planes, expected_planes, "{name} plane blocks");

            for &(blocks_wide, blocks_high) in &planes {
                let plane = Plane::new(blocks_wide, blocks_high).unwrap();
                assert_eq!(plane.width, blocks_wide as usize * 8, "{name} plane width");
                assert_eq!(
                    plane.data.len(),
                    blocks_wide as usize * blocks_high as usize * 64,
                    "{name} plane samples"
                );
            }

            let per_mcu: u32 = factors
                .iter()
                .map(|&(h, v)| u32::from(h) * u32::from(v))
                .sum();
            let blocks: u32 = planes.iter().map(|&(wide, high)| wide * high).sum();
            assert_eq!(
                blocks,
                grid.0 * grid.1 * per_mcu,
                "{name} total block count"
            );
        }
    }

    #[test]
    fn luma_below_max_sampling_covers_the_full_frame() {
        // Legal layout (sum 9) where luma is 1x1 while chroma is 2x2, so the
        // luma plane is half the frame size and must be scaled like chroma.
        let (width, height) = (16u32, 16u32);
        let y = vec![140u8; 8 * 8];
        let cb = vec![128u8; 16 * 16];
        let cr = vec![128u8; 16 * 16];
        let components = [
            EncComponent {
                h: 1,
                v: 1,
                samples: &y,
                sample_width: 8,
                sample_height: 8,
                quant_table: 0,
            },
            EncComponent {
                h: 2,
                v: 2,
                samples: &cb,
                sample_width: 16,
                sample_height: 16,
                quant_table: 1,
            },
            EncComponent {
                h: 2,
                v: 2,
                samples: &cr,
                sample_width: 16,
                sample_height: 16,
                quant_table: 1,
            },
        ];
        let stream = write_jpeg(width as u16, height as u16, &components);
        let (decoded_width, decoded_height, data) = decode_rgba(&stream);
        assert_eq!((decoded_width, decoded_height), (width, height));
        for pixel in data.as_chunks::<4>().0 {
            assert!(pixel[0] > 120, "luma was read past its plane: {pixel:?}");
        }
    }

    #[test]
    fn synthetic_422_stream_decodes_end_to_end() {
        // 4:2:2 at an odd size: luma is full resolution, chroma is halved
        // horizontally. Luma carries a gentle ramp, chroma is neutral.
        let (width, height) = (17u32, 13u32);
        let mut y = Vec::with_capacity((width * height) as usize);
        for _ in 0..height {
            for x in 0..width {
                y.push(32 + x as u8 * 4);
            }
        }
        let chroma_width = width.div_ceil(2) as usize;
        let cb = vec![128u8; chroma_width * height as usize];
        let cr = vec![128u8; chroma_width * height as usize];
        let components = [
            EncComponent {
                h: 2,
                v: 1,
                samples: &y,
                sample_width: width as usize,
                sample_height: height as usize,
                quant_table: 0,
            },
            EncComponent {
                h: 1,
                v: 1,
                samples: &cb,
                sample_width: chroma_width,
                sample_height: height as usize,
                quant_table: 1,
            },
            EncComponent {
                h: 1,
                v: 1,
                samples: &cr,
                sample_width: chroma_width,
                sample_height: height as usize,
                quant_table: 1,
            },
        ];
        let stream = write_jpeg(width as u16, height as u16, &components);
        let (decoded_width, decoded_height, data) = decode_rgba(&stream);
        assert_eq!((decoded_width, decoded_height), (width, height));

        let mut max_error = 0u32;
        for (index, pixel) in data.as_chunks::<4>().0.iter().enumerate() {
            let expected = y[index];
            for &channel in &pixel[..3] {
                max_error = max_error.max(u32::from(channel.abs_diff(expected)));
            }
        }
        assert!(max_error <= 4, "max luma error {max_error}");
    }

    #[test]
    fn minimal_grayscale_dc_zero_eob_is_mid_grey() {
        // DC category 0 then EOB: bits "00" padded with 1s.
        let stream = grayscale_stream(8, 8, &[0x3F]);
        let (width, height, data) = decode_rgba(&stream);
        assert_eq!((width, height), (8, 8));
        assert_eq!(data, [128u8, 128, 128, 255].repeat(64));
    }

    #[test]
    fn decodes_ff00_stuffing() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDB, &dqt(0)));
        stream.extend(segment(0xC0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        stream.extend(segment(0xC4, &dht(0, 0, &[0])));
        // AC table with a size-8 symbol and EOB, both seven bits long, so the
        // magnitude byte lands on a byte boundary and can be a stuffed 0xFF.
        let mut ac_counts = [0u8; 16];
        ac_counts[6] = 2;
        let mut ac_payload = vec![0x10];
        ac_payload.extend_from_slice(&ac_counts);
        ac_payload.extend_from_slice(&[0x08, 0x00]);
        stream.extend(segment(0xC4, &ac_payload));
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        // DC 0 (1 bit) + AC 0x08 (7 bits) = 0x00, magnitude 0xFF (stuffed),
        // then EOB (0000001) padded with 1s.
        stream.extend_from_slice(&[0x00, 0xFF, 0x00, 0x03]);
        stream.extend_from_slice(&[0xFF, 0xD9]);
        let (width, height, data) = decode_rgba(&stream);
        assert_eq!((width, height), (8, 8));
        assert_ne!(data, [128u8, 128, 128, 255].repeat(64));
    }

    #[test]
    fn decodes_zrl_then_eob() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDB, &dqt(0)));
        stream.extend(segment(0xC0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        stream.extend(segment(0xC4, &dht(0, 0, &[0])));
        stream.extend(segment(0xC4, &dht(1, 0, &[0xF0, 0x00])));
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        // DC 0, ZRL (00), EOB (01): "0" + "00" + "01" + pad 1s.
        stream.push(0x0F);
        stream.extend_from_slice(&[0xFF, 0xD9]);
        let (_, _, data) = decode_rgba(&stream);
        assert_eq!(data, [128u8, 128, 128, 255].repeat(64));
    }

    #[test]
    fn restart_marker_resets_predictors() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDB, &dqt(0)));
        stream.extend(segment(0xC0, &[8, 0, 8, 0, 16, 1, 1, 0x11, 0]));
        stream.extend(segment(0xC4, &dht(0, 0, &[0])));
        stream.extend(segment(0xC4, &dht(1, 0, &[0])));
        stream.extend(segment(0xDD, &[0, 1]));
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        stream.extend_from_slice(&[0x3F, 0xFF, 0xD0, 0x3F]);
        stream.extend_from_slice(&[0xFF, 0xD9]);
        let (width, height, data) = decode_rgba(&stream);
        assert_eq!((width, height), (16, 8));
        assert_eq!(data, [128u8, 128, 128, 255].repeat(16 * 8));
    }

    #[test]
    fn synthetic_420_mcu_decodes() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDB, &dqt(0)));
        stream.extend(segment(0xDB, &dqt(1)));
        let mut sof = vec![8, 0, 16, 0, 16, 3];
        sof.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        stream.extend(segment(0xC0, &sof));
        stream.extend(segment(0xC4, &dht(0, 0, &[0])));
        stream.extend(segment(0xC4, &dht(1, 0, &[0])));
        stream.extend(segment(0xDA, &[3, 1, 0x00, 2, 0x00, 3, 0x00, 0, 63, 0]));
        // Six blocks, each "00": 12 zero bits padded with 1s.
        stream.extend_from_slice(&[0x00, 0x0F]);
        stream.extend_from_slice(&[0xFF, 0xD9]);
        let (width, height, data) = decode_rgba(&stream);
        assert_eq!((width, height), (16, 16));
        assert_eq!(data, [128u8, 128, 128, 255].repeat(256));
    }

    #[test]
    fn truncated_scan_is_corrupt() {
        let mut stream = grayscale_stream(8, 8, &[]);
        stream.truncate(stream.len() - 2);
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: truncated data")));
    }

    #[test]
    fn missing_eoi_is_an_error() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        stream.truncate(stream.len() - 2);
        assert!(JpegDecoder.decode(&stream, &Limits::default()).is_err());
    }

    #[test]
    fn bad_huffman_code_is_corrupt() {
        let stream = grayscale_stream(8, 8, &[0xFF, 0x00, 0xFF, 0x00]);
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid Huffman code")));
    }

    #[test]
    fn dnl_height_is_unsupported() {
        let stream = grayscale_stream(8, 0, &[0x3F]);
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("jpeg: DNL height")));
    }

    #[test]
    fn progressive_and_arithmetic_frames_are_unsupported() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        let sof = find_sof(&stream);
        stream[sof + 1] = 0xC2;
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedFeature("jpeg: progressive JPEG")
        ));

        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        let sof = find_sof(&stream);
        stream[sof + 1] = 0xC9;
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedFeature("jpeg: arithmetic-coded JPEG")
        ));
    }

    #[test]
    fn four_component_frames_are_cmyk() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDB, &dqt(0)));
        let mut sof = vec![8, 0, 8, 0, 8, 4];
        sof.extend_from_slice(&[1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0]);
        stream.extend(segment(0xC0, &sof));
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("jpeg: CMYK/YCCK")));
    }

    #[test]
    fn oversized_dimensions_hit_a_limit() {
        let stream = grayscale_stream(0xFFFF, 0xFFFF, &[0x3F]);
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(err, Error::LimitExceeded(_)));
    }

    #[test]
    fn second_scan_is_multiple_scans() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        stream.truncate(stream.len() - 2);
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        let err = JpegDecoder.decode(&stream, &Limits::default()).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: multiple scans")));
    }
}
