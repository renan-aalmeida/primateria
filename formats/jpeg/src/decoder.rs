//! Sequential (`SOF0`/`SOF1`) and progressive (`SOF2`) Huffman JPEG decoder
//! producing `Rgba8`.
//!
//! Sequential scans are inverse-transformed block by block as they decode.
//! Progressive scans refine a coefficient store that holds the whole frame,
//! and the inverse transform runs once after the last scan.
//!
//! Grayscale input is replicated to RGB and alpha is always 255. Chroma
//! upsampling is nearest-neighbour, i.e. each chroma sample is repeated over
//! its `max_h / h_i` by `max_v / v_i` output region.

use primateria_core::{
    exif, DecodeContext, Decoder, Error, Image, ImageBuffer, Limits, Object, PixelFormat, Result,
};

use crate::bitreader::BitReader;
use crate::colour::{add_chroma, DecodeTables};
use crate::huffman::{receive_extend, DecodeTable};
use crate::idct::idct_islow;
use crate::marker::{Frame, Parser, Scan, ScanComponent};
use crate::quant::ZIGZAG;

/// Progressive scans past this count are refused: each one re-walks the
/// whole frame, so an unbounded count lets a small file burn unbounded CPU.
/// Matches libjpeg-turbo's `TJPARAM_SCANLIMIT` suggestion.
const MAX_PROGRESSIVE_SCANS: usize = 500;

#[derive(Debug, Default, Clone, Copy)]
pub struct JpegDecoder;

impl Decoder for JpegDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        decode_frame(input, limits)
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

    /// Row `y`, empty past the last one.
    fn row(&self, y: usize) -> &[u8] {
        let start = y.saturating_mul(self.width);
        self.data
            .get(start..start.saturating_add(self.width))
            .unwrap_or(&[])
    }
}

/// Upsamples the planes (nearest neighbour) and converts them to RGBA, one
/// output row at a time.
fn to_rgba(frame: &Frame, planes: &[Plane], rgba: &mut [u8]) {
    let (max_h, max_v) = max_sampling(frame);
    let (max_h, max_v) = (max_h as usize, max_v as usize);
    let color = DecodeTables::new();
    for (y, out) in rgba
        .chunks_exact_mut(usize::from(frame.width) * 4)
        .enumerate()
    {
        // Component `index`'s samples for this row, and its horizontal factor.
        let row = |index: usize| {
            let component = &frame.components[index];
            let row = planes[index].row(y * usize::from(component.v) / max_v);
            (row, usize::from(component.h))
        };
        if planes.len() == 1 {
            // A lone component's factors are the maxima: samples map 1:1.
            for (pixel, &luma) in out.chunks_exact_mut(4).zip(row(0).0) {
                pixel.copy_from_slice(&[luma, luma, luma, 255]);
            }
            continue;
        }
        let ((luma, luma_h), (cb, cb_h), (cr, cr_h)) = (row(0), row(1), row(2));
        if luma_h == max_h && cb_h == cr_h && max_h % cb_h == 0 {
            // Full-width luma, chroma shared by runs of `max_h / cb_h` pixels
            // (4:4:4, 4:2:2, 4:2:0, 4:1:1): one chroma lookup per run.
            let run = max_h / cb_h;
            let runs = out.chunks_mut(run * 4).zip(luma.chunks(run));
            for (((pixels, luma), &cb), &cr) in runs.zip(cb).zip(cr) {
                let offsets = color.chroma(cb, cr);
                for (pixel, &luma) in pixels.chunks_exact_mut(4).zip(luma) {
                    let [r, g, b] = add_chroma(luma, offsets);
                    pixel.copy_from_slice(&[r, g, b, 255]);
                }
            }
        } else {
            let sample =
                |row: &[u8], h: usize, x: usize| row.get(x * h / max_h).copied().unwrap_or(0);
            for (x, pixel) in out.chunks_exact_mut(4).enumerate() {
                let [r, g, b] = color.ycbcr_to_rgb(
                    sample(luma, luma_h, x),
                    sample(cb, cb_h, x),
                    sample(cr, cr_h, x),
                );
                pixel.copy_from_slice(&[r, g, b, 255]);
            }
        }
    }
}

/// Largest horizontal and vertical sampling factors among the components.
fn max_sampling(frame: &Frame) -> (u32, u32) {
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

/// Per-scan entropy decoder state, cleared at every restart marker.
struct ScanState {
    predictors: Vec<i32>,
    eob_run: u32,
}

fn decode_frame(input: &[u8], limits: &Limits) -> Result<Object<'static>> {
    let mut parser = Parser::new(input)?;
    let mut scan = parser
        .next_scan()?
        .ok_or(Error::Corrupt("jpeg: missing scan"))?;
    let frame = parser
        .frame
        .clone()
        .ok_or(Error::Corrupt("jpeg: missing frame"))?;
    let width = u32::from(frame.width);
    let height = u32::from(frame.height);
    limits.check_dimensions(width, height)?;

    let (max_h, max_v) = max_sampling(&frame);
    let (mcu_cols, mcu_rows) = mcu_grid(width, height, max_h, max_v);

    // Every component's block grid, padded to whole MCUs.
    let mut blocks = Vec::with_capacity(frame.components.len());
    let mut planes = Vec::with_capacity(frame.components.len());
    for component in &frame.components {
        let blocks_wide = mcu_cols
            .checked_mul(u32::from(component.h))
            .ok_or(Error::LimitExceeded("pixels"))?;
        let blocks_high = mcu_rows
            .checked_mul(u32::from(component.v))
            .ok_or(Error::LimitExceeded("pixels"))?;
        blocks.push((blocks_wide, blocks_high));
        planes.push(Plane::new(blocks_wide, blocks_high)?);
    }

    let mut coefficients: Vec<Vec<[i16; 64]>> = Vec::new();
    if frame.progressive {
        // Progressive keeps every coefficient until the last scan, so bound
        // them by the sample budget Limits grants: max_pixels per component.
        // shortcut: MCU padding counts against the budget, so a frame within
        // one MCU of max_pixels is refused; give Limits a coefficient budget
        // if that ever matters.
        let total = blocks.iter().fold(0u64, |sum, &(wide, high)| {
            sum.saturating_add(
                u64::from(wide)
                    .saturating_mul(u64::from(high))
                    .saturating_mul(64),
            )
        });
        let budget = limits
            .max_pixels
            .saturating_mul(frame.components.len() as u64);
        if total > budget {
            return Err(Error::LimitExceeded("pixels"));
        }
        for &(wide, high) in &blocks {
            coefficients.push(vec![[0i16; 64]; wide as usize * high as usize]);
        }
    }

    let component_count = frame.components.len();
    // Quantisation tables are latched at a component's first scan (as in
    // libjpeg), so a later DQT cannot change already-decoded coefficients.
    let mut quant: Vec<Option<[u16; 64]>> = vec![None; component_count];
    let mut scanned = vec![false; component_count];
    let mut scan_count = 0usize;
    loop {
        scan_count += 1;
        if scan_count > MAX_PROGRESSIVE_SCANS {
            return Err(Error::LimitExceeded("scans"));
        }
        for scan_component in &scan.components {
            let index = scan_component.index;
            if scanned[index] && !frame.progressive {
                return Err(Error::Corrupt("jpeg: multiple scans"));
            }
            scanned[index] = true;
            if quant[index].is_none() {
                quant[index] = parser.quant_tables[frame.components[index].quant_table];
            }
        }

        let mut bit_reader = BitReader::new(input, parser.position());
        let mut state = ScanState {
            predictors: vec![0; component_count],
            eob_run: 0,
        };
        let restart_interval = parser.restart_interval;
        if frame.progressive {
            for_each_block(
                &mut bit_reader,
                &frame,
                &scan,
                restart_interval,
                &mut state,
                |bit_reader, state, scan_component, col, row| {
                    let index = scan_component.index;
                    let blocks_wide = blocks[index].0 as usize;
                    let block = coefficients[index]
                        .get_mut(row as usize * blocks_wide + col as usize)
                        .ok_or(Error::Corrupt("jpeg: invalid block"))?;
                    decode_progressive_block(
                        bit_reader,
                        &parser,
                        &scan,
                        scan_component,
                        state,
                        block,
                    )
                },
            )?;
        } else {
            for_each_block(
                &mut bit_reader,
                &frame,
                &scan,
                restart_interval,
                &mut state,
                |bit_reader, state, scan_component, col, row| {
                    let index = scan_component.index;
                    let quant = quant[index]
                        .as_ref()
                        .ok_or(Error::Corrupt("jpeg: missing table"))?;
                    let mut coefficients = [0i32; 64];
                    decode_block(
                        bit_reader,
                        table(&parser.dc_tables, scan_component.dc_table)?,
                        table(&parser.ac_tables, scan_component.ac_table)?,
                        &mut state.predictors[index],
                        &mut coefficients,
                    )?;
                    let mut samples = [0u8; 64];
                    idct_islow(&coefficients, quant, &mut samples);
                    planes[index].write_block(col, row, &samples);
                    Ok(())
                },
            )?;
        }

        bit_reader.align();
        parser.seek(bit_reader.position());
        match parser.next_scan()? {
            Some(next) => scan = next,
            None => break,
        }
    }
    if scanned.contains(&false) {
        return Err(Error::Corrupt("jpeg: missing scan"));
    }

    for (index, component_blocks) in coefficients.iter().enumerate() {
        let quant = quant[index]
            .as_ref()
            .ok_or(Error::Corrupt("jpeg: missing table"))?;
        let blocks_wide = blocks[index].0 as usize;
        for (block_index, block) in component_blocks.iter().enumerate() {
            let mut samples = [0u8; 64];
            idct_islow(&block.map(i32::from), quant, &mut samples);
            let col = (block_index % blocks_wide) as u32;
            let row = (block_index / blocks_wide) as u32;
            planes[index].write_block(col, row, &samples);
        }
    }

    let output_len = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8)
        .ok_or(Error::LimitExceeded("pixels"))?;
    let mut rgba = vec![0u8; output_len];
    to_rgba(&frame, &planes, &mut rgba);

    let mut image = Image::new(ImageBuffer::rgba8(width, height, rgba)?);
    image.meta.icc = parser.icc_profile();
    image.meta.dpi = parser.dpi;
    if let Some(exif) = parser.exif {
        image.meta.orientation = exif::orientation(exif);
        image.meta.exif = Some(exif.to_vec());
    }
    Ok(Object::Image(image))
}

/// The Huffman table a scan selector names; the parser has already checked
/// that the tables a scan uses exist.
fn table(tables: &[Option<DecodeTable>; 4], id: usize) -> Result<&DecodeTable> {
    tables
        .get(id)
        .and_then(Option::as_ref)
        .ok_or(Error::Corrupt("jpeg: missing table"))
}

/// Walks a scan's blocks in stream order and handles restart markers.
///
/// An interleaved scan visits MCUs of `h x v` blocks per component; a
/// single-component scan visits that component's own block grid, one block
/// per MCU (T.81 A.2). `decode` receives the block's column and row in its
/// component's grid.
fn for_each_block<F>(
    bit_reader: &mut BitReader<'_>,
    frame: &Frame,
    scan: &Scan,
    restart_interval: u16,
    state: &mut ScanState,
    mut decode: F,
) -> Result<()>
where
    F: FnMut(&mut BitReader<'_>, &mut ScanState, &ScanComponent, u32, u32) -> Result<()>,
{
    let width = u32::from(frame.width);
    let height = u32::from(frame.height);
    let (max_h, max_v) = max_sampling(frame);
    let interleaved = scan.components.len() > 1;
    let (cols, rows) = match scan.components.first() {
        Some(only) if !interleaved => {
            let component = &frame.components[only.index];
            let samples_wide = (width * u32::from(component.h)).div_ceil(max_h);
            let samples_high = (height * u32::from(component.v)).div_ceil(max_v);
            (samples_wide.div_ceil(8), samples_high.div_ceil(8))
        }
        _ => mcu_grid(width, height, max_h, max_v),
    };

    let mut restart_count = 0u32;
    let mut mcu_index = 0u64;
    for row in 0..rows {
        for col in 0..cols {
            if restart_interval != 0
                && mcu_index != 0
                && mcu_index.is_multiple_of(u64::from(restart_interval))
            {
                if state.eob_run != 0 {
                    return Err(Error::Corrupt("jpeg: EOB run overflow"));
                }
                let expected = 0xD0 + (restart_count & 7) as u8;
                bit_reader.read_restart(expected)?;
                state
                    .predictors
                    .iter_mut()
                    .for_each(|predictor| *predictor = 0);
                restart_count = restart_count.wrapping_add(1);
            }

            for scan_component in &scan.components {
                let component = &frame.components[scan_component.index];
                let (h, v) = if interleaved {
                    (u32::from(component.h), u32::from(component.v))
                } else {
                    (1, 1)
                };
                for block_y in 0..v {
                    for block_x in 0..h {
                        decode(
                            bit_reader,
                            state,
                            scan_component,
                            col * h + block_x,
                            row * v + block_y,
                        )?;
                    }
                }
            }
            mcu_index += 1;
        }
    }
    // A valid encoder ends every EOB run at the last block of the scan.
    if state.eob_run != 0 {
        return Err(Error::Corrupt("jpeg: EOB run overflow"));
    }
    Ok(())
}

/// Decodes one block of a progressive scan into `block` (T.81 G.1.2).
fn decode_progressive_block(
    bit_reader: &mut BitReader<'_>,
    parser: &Parser<'_>,
    scan: &Scan,
    scan_component: &ScanComponent,
    state: &mut ScanState,
    block: &mut [i16; 64],
) -> Result<()> {
    let al = u32::from(scan.al);
    if scan.spectral_start == 0 {
        if scan.ah != 0 {
            // DC refinement: one raw bit per block.
            if bit_reader.read_bit()? == 1 {
                block[0] |= 1 << al;
            }
            return Ok(());
        }
        let dc_table = table(&parser.dc_tables, scan_component.dc_table)?;
        let category = u32::from(dc_table.decode(bit_reader)?);
        if category > 11 {
            return Err(Error::Corrupt("jpeg: invalid coefficient"));
        }
        let diff = if category == 0 {
            0
        } else {
            receive_extend(bit_reader.read_bits(category)?, category)
        };
        let predictor = &mut state.predictors[scan_component.index];
        *predictor = predictor.wrapping_add(diff);
        // Hostile streams can drift the predictor; truncation is harmless.
        block[0] = predictor.wrapping_shl(al) as i16;
        return Ok(());
    }

    let ac_table = table(&parser.ac_tables, scan_component.ac_table)?;
    let start = usize::from(scan.spectral_start);
    let end = usize::from(scan.spectral_end);
    if scan.ah == 0 {
        decode_ac_first(
            bit_reader,
            ac_table,
            block,
            start,
            end,
            al,
            &mut state.eob_run,
        )
    } else {
        decode_ac_refine(
            bit_reader,
            ac_table,
            block,
            start,
            end,
            al,
            &mut state.eob_run,
        )
    }
}

/// Reads an `EOBn` run length: `2^n` plus `n` extra bits (T.81 G.1.2.2).
fn read_eob_run(bit_reader: &mut BitReader<'_>, run: u32) -> Result<u32> {
    Ok((1u32 << run) + bit_reader.read_bits(run)?)
}

fn decode_ac_first(
    bit_reader: &mut BitReader<'_>,
    ac_table: &DecodeTable,
    block: &mut [i16; 64],
    start: usize,
    end: usize,
    al: u32,
    eob_run: &mut u32,
) -> Result<()> {
    if *eob_run > 0 {
        *eob_run -= 1;
        return Ok(());
    }
    let mut k = start;
    while k <= end {
        let symbol = ac_table.decode(bit_reader)?;
        let run = u32::from(symbol >> 4);
        let size = u32::from(symbol & 0x0F);
        if size == 0 {
            if run == 15 {
                k += 16;
                continue;
            }
            *eob_run = read_eob_run(bit_reader, run)? - 1;
            break;
        }
        if size > 10 {
            return Err(Error::Corrupt("jpeg: invalid coefficient"));
        }
        k += run as usize;
        if k > end {
            return Err(Error::Corrupt("jpeg: invalid coefficient"));
        }
        let value = receive_extend(bit_reader.read_bits(size)?, size);
        block[ZIGZAG[k]] = value.wrapping_shl(al) as i16;
        k += 1;
    }
    Ok(())
}

/// Applies one correction bit to an already non-zero coefficient.
fn refine_nonzero(bit_reader: &mut BitReader<'_>, coefficient: &mut i16, al: u32) -> Result<()> {
    let bit: i16 = 1 << al;
    if bit_reader.read_bit()? == 1 && *coefficient & bit == 0 {
        *coefficient = if *coefficient >= 0 {
            coefficient.wrapping_add(bit)
        } else {
            coefficient.wrapping_sub(bit)
        };
    }
    Ok(())
}

/// AC successive-approximation refinement, following libjpeg's
/// `decode_mcu_AC_refine` (T.81 G.1.2.3).
fn decode_ac_refine(
    bit_reader: &mut BitReader<'_>,
    ac_table: &DecodeTable,
    block: &mut [i16; 64],
    start: usize,
    end: usize,
    al: u32,
    eob_run: &mut u32,
) -> Result<()> {
    let mut k = start;
    if *eob_run == 0 {
        while k <= end {
            let symbol = ac_table.decode(bit_reader)?;
            let mut run = symbol >> 4;
            let size = symbol & 0x0F;
            let mut value = 0i16;
            if size != 0 {
                if size != 1 {
                    return Err(Error::Corrupt("jpeg: invalid coefficient"));
                }
                value = if bit_reader.read_bit()? == 1 {
                    1 << al
                } else {
                    -1 << al
                };
            } else if run != 15 {
                *eob_run = read_eob_run(bit_reader, u32::from(run))?;
                break;
            }
            // Skip `run` zero coefficients, refining the non-zero ones passed.
            while k <= end {
                let coefficient = &mut block[ZIGZAG[k]];
                if *coefficient != 0 {
                    refine_nonzero(bit_reader, coefficient, al)?;
                } else if run == 0 {
                    break;
                } else {
                    run -= 1;
                }
                k += 1;
            }
            if value != 0 {
                if k > end {
                    return Err(Error::Corrupt("jpeg: invalid coefficient"));
                }
                block[ZIGZAG[k]] = value;
            }
            k += 1;
        }
    }
    if *eob_run > 0 {
        // Inside an EOB run only the non-zero coefficients get correction bits.
        while k <= end {
            let coefficient = &mut block[ZIGZAG[k]];
            if *coefficient != 0 {
                refine_nonzero(bit_reader, coefficient, al)?;
            }
            k += 1;
        }
        *eob_run -= 1;
    }
    Ok(())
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
    use crate::fixture_gen::{
        with_components, write_scans, GRAY, GRAY_SPECTRAL, GRAY_SUCCESSIVE, YCC_420, YCC_444,
        YCC_NON_INTERLEAVED, YCC_PARTLY_INTERLEAVED, YCC_SPECTRAL, YCC_SUCCESSIVE,
    };
    use crate::marker::Component;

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
            .decode(bytes, &DecodeContext::new(&Limits::default()))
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

    fn test_frame(width: u16, height: u16, factors: &[(u8, u8)]) -> Frame {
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
        Frame {
            width,
            height,
            progressive: false,
            components,
        }
    }

    /// MCU grid and per-plane block dimensions for a sampling layout.
    fn layout(width: u16, height: u16, factors: &[(u8, u8)]) -> ((u32, u32), Vec<(u32, u32)>) {
        let frame = test_frame(width, height, factors);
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

    /// The per-pixel converter `to_rgba` replaced, kept as its oracle.
    fn per_pixel_rgba(frame: &Frame, planes: &[Plane]) -> Vec<u8> {
        let at = |plane: &Plane, x: usize, y: usize| {
            plane
                .data
                .get(y.saturating_mul(plane.width).saturating_add(x))
                .copied()
                .unwrap_or(0)
        };
        let (max_h, max_v) = max_sampling(frame);
        let (max_h, max_v) = (max_h as usize, max_v as usize);
        let color = DecodeTables::new();
        let mut rgba = Vec::new();
        for y in 0..usize::from(frame.height) {
            for x in 0..usize::from(frame.width) {
                let sample = |index: usize| {
                    let component = &frame.components[index];
                    let sample_x = x * usize::from(component.h) / max_h;
                    at(
                        &planes[index],
                        sample_x,
                        y * usize::from(component.v) / max_v,
                    )
                };
                if planes.len() == 1 {
                    let value = at(&planes[0], x, y);
                    rgba.extend([value, value, value, 255]);
                } else {
                    let [r, g, b] = color.ycbcr_to_rgb(sample(0), sample(1), sample(2));
                    rgba.extend([r, g, b, 255]);
                }
            }
        }
        rgba
    }

    #[test]
    fn row_conversion_matches_the_per_pixel_reference_for_every_layout() {
        let factors: Vec<(u8, u8)> = (1..=4).flat_map(|h| (1..=4).map(move |v| (h, v))).collect();
        let mut layouts: Vec<Vec<(u8, u8)>> = factors.iter().map(|&f| vec![f]).collect();
        for &a in &factors {
            for &b in &factors {
                for &c in &factors {
                    if [a, b, c].iter().map(|&(h, v)| h * v).sum::<u8>() <= 10 {
                        layouts.push(vec![a, b, c]);
                    }
                }
            }
        }
        let mut seed = 0x2545_F491u32;
        for factors in &layouts {
            for (width, height) in [(1, 1), (7, 5), (35, 19)] {
                let frame = test_frame(width, height, factors);
                let (_, blocks) = layout(width, height, factors);
                let mut planes: Vec<Plane> = blocks
                    .iter()
                    .map(|&(wide, high)| Plane::new(wide, high).unwrap())
                    .collect();
                for sample in planes.iter_mut().flat_map(|plane| plane.data.iter_mut()) {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *sample = (seed >> 24) as u8;
                }
                let mut rgba = vec![0u8; usize::from(width) * usize::from(height) * 4];
                to_rgba(&frame, &planes, &mut rgba);
                let expected = per_pixel_rgba(&frame, &planes);
                assert!(rgba == expected, "{factors:?} at {width}x{height}");
            }
        }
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
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: truncated data")));
    }

    #[test]
    fn missing_eoi_is_an_error() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        stream.truncate(stream.len() - 2);
        assert!(JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .is_err());
    }

    #[test]
    fn bad_huffman_code_is_corrupt() {
        let stream = grayscale_stream(8, 8, &[0xFF, 0x00, 0xFF, 0x00]);
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid Huffman code")));
    }

    #[test]
    fn dnl_height_is_unsupported() {
        let stream = grayscale_stream(8, 0, &[0x3F]);
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("jpeg: DNL height")));
    }

    #[test]
    fn progressive_frame_with_a_sequential_scan_is_corrupt() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        let sof = find_sof(&stream);
        stream[sof + 1] = 0xC2;
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("jpeg: invalid scan parameters")
        ));
    }

    #[test]
    fn arithmetic_frames_are_unsupported() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        let sof = find_sof(&stream);
        stream[sof + 1] = 0xC9;
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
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
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("jpeg: CMYK/YCCK")));
    }

    #[test]
    fn oversized_dimensions_hit_a_limit() {
        let stream = grayscale_stream(0xFFFF, 0xFFFF, &[0x3F]);
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded(_)));
    }

    #[test]
    fn second_scan_is_multiple_scans() {
        let mut stream = grayscale_stream(8, 8, &[0x3F]);
        stream.truncate(stream.len() - 2);
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: multiple scans")));
    }

    /// Encodes the same planes with the baseline encoder and with `script`,
    /// and checks that both decode to identical pixels: the coefficients are
    /// the same, only their coding differs.
    fn assert_scans_match_baseline(
        factors: &[(u8, u8)],
        marker: u8,
        script: &[crate::fixture_gen::ScanSpec],
        restart: u16,
    ) {
        let (width, height) = (37u16, 29u16);
        let (baseline, scans) = with_components(width, height, factors, |components| {
            (
                write_jpeg(width, height, components),
                write_scans(marker, width, height, components, script, restart),
            )
        });
        assert_eq!(
            decode_rgba(&scans),
            decode_rgba(&baseline),
            "{factors:?} marker {marker:#04X} restart {restart}"
        );
    }

    const LAYOUTS: [&[(u8, u8)]; 7] = [
        YCC_444,
        &[(2, 1), (1, 1), (1, 1)],
        YCC_420,
        &[(4, 1), (1, 1), (1, 1)],
        &[(1, 2), (1, 1), (1, 1)],
        &[(1, 1), (2, 2), (2, 2)],
        &[(3, 2), (1, 1), (1, 2)],
    ];

    #[test]
    fn progressive_matches_baseline_for_every_sampling_layout() {
        for factors in LAYOUTS {
            for script in [YCC_SUCCESSIVE, YCC_SPECTRAL] {
                for restart in [0, 3] {
                    assert_scans_match_baseline(factors, 0xC2, script, restart);
                }
            }
        }
        for script in [GRAY_SUCCESSIVE, GRAY_SPECTRAL] {
            for restart in [0, 2] {
                assert_scans_match_baseline(GRAY, 0xC2, script, restart);
            }
        }
    }

    #[test]
    fn non_interleaved_sequential_scans_match_baseline() {
        for factors in LAYOUTS {
            for marker in [0xC0, 0xC1] {
                for script in [YCC_NON_INTERLEAVED, YCC_PARTLY_INTERLEAVED] {
                    for restart in [0, 2] {
                        assert_scans_match_baseline(factors, marker, script, restart);
                    }
                }
            }
        }
    }

    #[test]
    fn a_component_without_a_scan_is_corrupt() {
        let stream = with_components(16, 16, YCC_444, |components| {
            write_scans(0xC0, 16, 16, components, &YCC_NON_INTERLEAVED[..2], 0)
        });
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing scan")));
    }

    #[test]
    fn progressive_quant_tables_are_latched_at_the_first_scan() {
        let stream = with_components(24, 16, YCC_420, |components| {
            write_scans(0xC2, 24, 16, components, YCC_SUCCESSIVE, 0)
        });
        let last_sos = stream
            .windows(2)
            .rposition(|window| window == [0xFF, 0xDA])
            .unwrap();
        let mut redefined = stream[..last_sos].to_vec();
        redefined.extend(segment(0xDB, &dqt(0)));
        redefined.extend(segment(0xDB, &dqt(1)));
        redefined.extend_from_slice(&stream[last_sos..]);
        assert_eq!(decode_rgba(&redefined), decode_rgba(&stream));
    }

    fn progressive_gray(width: u16, height: u16, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend(segment(0xDB, &dqt(0)));
        let mut sof = vec![8];
        sof.extend_from_slice(&height.to_be_bytes());
        sof.extend_from_slice(&width.to_be_bytes());
        sof.extend_from_slice(&[1, 1, 0x11, 0]);
        out.extend(segment(0xC2, &sof));
        out.extend_from_slice(body);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    /// DC first scan with a one-symbol table: category 0 is the bit "0".
    fn zero_dc_scan(entropy: &[u8]) -> Vec<u8> {
        let mut out = segment(0xC4, &dht(0, 0, &[0]));
        out.extend(segment(0xDA, &[1, 1, 0x00, 0, 0, 0x00]));
        out.extend_from_slice(entropy);
        out
    }

    fn decode_err(stream: &[u8]) -> Error {
        JpegDecoder
            .decode(stream, &DecodeContext::new(&Limits::default()))
            .expect_err("hostile stream must be rejected")
    }

    #[test]
    fn minimal_progressive_stream_decodes() {
        // DC first, then an AC scan whose only symbol is EOB.
        let mut body = zero_dc_scan(&[0x7F]);
        body.extend(segment(0xC4, &dht(1, 0, &[0x00])));
        body.extend(segment(0xDA, &[1, 1, 0x00, 1, 63, 0x00]));
        body.push(0x7F);
        let (width, height, data) = decode_rgba(&progressive_gray(8, 8, &body));
        assert_eq!((width, height), (8, 8));
        assert_eq!(data, [128u8, 128, 128, 255].repeat(64));
    }

    #[test]
    fn eob_run_past_the_scan_end_is_corrupt() {
        // EOB1 plus extra bit 1 is a run of three blocks in a one-block scan.
        let mut body = zero_dc_scan(&[0x7F]);
        body.extend(segment(0xC4, &dht(1, 0, &[0x10])));
        body.extend(segment(0xDA, &[1, 1, 0x00, 1, 63, 0x00]));
        body.push(0b0111_1111);
        let err = decode_err(&progressive_gray(8, 8, &body));
        assert!(matches!(err, Error::Corrupt("jpeg: EOB run overflow")));
    }

    #[test]
    fn eob_run_across_a_restart_marker_is_corrupt() {
        // Two blocks, restart after each; EOB1 with extra bit 0 spans both.
        let mut body = segment(0xDD, &[0, 1]);
        body.extend(zero_dc_scan(&[0x7F, 0xFF, 0xD0, 0x7F]));
        body.extend(segment(0xC4, &dht(1, 0, &[0x10])));
        body.extend(segment(0xDA, &[1, 1, 0x00, 1, 63, 0x00]));
        body.extend_from_slice(&[0b0011_1111, 0xFF, 0xD0, 0x7F]);
        let err = decode_err(&progressive_gray(16, 8, &body));
        assert!(matches!(err, Error::Corrupt("jpeg: EOB run overflow")));
    }

    #[test]
    fn scan_with_an_undefined_huffman_table_is_corrupt() {
        let mut body = zero_dc_scan(&[0x7F]);
        body.extend(segment(0xC4, &dht(1, 0, &[0x00])));
        body.extend(segment(0xDA, &[1, 1, 0x01, 1, 63, 0x00]));
        body.push(0x7F);
        let err = decode_err(&progressive_gray(8, 8, &body));
        assert!(matches!(err, Error::Corrupt("jpeg: missing table")));

        let mut stream = progressive_gray(8, 8, &[]);
        stream.truncate(stream.len() - 2);
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 0, 0x00]));
        let err = decode_err(&stream);
        assert!(matches!(err, Error::Corrupt("jpeg: missing table")));
    }

    #[test]
    fn invalid_progressive_coefficients_are_corrupt() {
        // AC first: run 5 lands past Se = 3.
        let mut past_band = zero_dc_scan(&[0x7F]);
        past_band.extend(segment(0xC4, &dht(1, 0, &[0x51])));
        past_band.extend(segment(0xDA, &[1, 1, 0x00, 1, 3, 0x00]));
        past_band.push(0x7F);
        // AC refinement: a new coefficient must have magnitude 1.
        let mut refine_size = zero_dc_scan(&[0x7F]);
        refine_size.extend(segment(0xC4, &dht(1, 0, &[0x02])));
        refine_size.extend(segment(0xDA, &[1, 1, 0x00, 1, 63, 0x10]));
        refine_size.push(0x7F);
        for body in [past_band, refine_size] {
            let err = decode_err(&progressive_gray(8, 8, &body));
            assert!(matches!(err, Error::Corrupt("jpeg: invalid coefficient")));
        }
    }

    #[test]
    fn truncated_refinement_scan_is_corrupt() {
        // Four blocks need four DC refinement bits; EOI arrives first.
        let mut body = zero_dc_scan(&[0x0F]);
        body.extend(segment(0xDA, &[1, 1, 0x00, 0, 0, 0x10]));
        let err = decode_err(&progressive_gray(16, 16, &body));
        assert!(matches!(err, Error::Corrupt("jpeg: unexpected marker")));
    }

    #[test]
    fn too_many_progressive_scans_hit_a_limit() {
        let mut body = zero_dc_scan(&[0x7F]);
        for _ in 0..MAX_PROGRESSIVE_SCANS {
            body.extend(segment(0xDA, &[1, 1, 0x00, 0, 0, 0x10]));
            body.push(0x7F);
        }
        let err = decode_err(&progressive_gray(8, 8, &body));
        assert!(matches!(err, Error::LimitExceeded("scans")));
    }

    #[test]
    fn progressive_coefficients_are_bounded_by_limits() {
        let limits = Limits {
            max_pixels: 64,
            ..Limits::default()
        };
        // 8x8 fits exactly; 9x8 needs two blocks of coefficients.
        let fits = progressive_gray(8, 8, &zero_dc_scan(&[0x7F]));
        JpegDecoder
            .decode(&fits, &DecodeContext::new(&limits))
            .unwrap();
        let mut stream = progressive_gray(8, 8, &zero_dc_scan(&[0x3F]));
        let sof = stream
            .windows(2)
            .position(|window| window == [0xFF, 0xC2])
            .unwrap();
        stream[sof + 6] = 7; // height 7 still fits max_pixels...
        stream[sof + 8] = 9; // ...but width 9 pads to two blocks.
        let err = JpegDecoder
            .decode(&stream, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("pixels")));
    }
}
