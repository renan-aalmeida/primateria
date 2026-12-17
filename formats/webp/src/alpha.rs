//! `ALPH` chunk: the alpha plane of a lossy image (WebP container spec, "Alpha").

use primateria_core::{Error, Limits, Result};

use crate::bitreader::BitReader;
use crate::decoder::{decode_image_stream, StreamLevel};

/// Decodes `chunk` for a `width`x`height` frame and writes it into the alpha bytes
/// of `rgba`. The pre-processing bits are only a hint and are ignored.
pub(crate) fn apply(
    chunk: &[u8],
    width: u32,
    height: u32,
    limits: &Limits,
    rgba: &mut [u8],
) -> Result<()> {
    let (&header, data) = chunk
        .split_first()
        .ok_or(Error::Corrupt("webp: empty alpha chunk"))?;
    let len = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| Error::Corrupt("webp: image too large"))?;
    let mut alpha = match header & 3 {
        // Raw bytes; trailing data is ignored, as libwebp does.
        0 => data
            .get(..len)
            .ok_or(Error::Corrupt("webp: truncated alpha"))?
            .to_vec(),
        // A VP8L image stream without the 5-byte header; alpha is the green channel.
        1 => {
            let mut br = BitReader::new(data);
            let image = decode_image_stream(&mut br, width, height, limits, StreamLevel::Main)?;
            image.pixels.iter().map(|argb| (argb >> 8) as u8).collect()
        }
        _ => return Err(Error::Corrupt("webp: bad alpha compression")),
    };
    if alpha.len() != len {
        return Err(Error::Corrupt("webp: alpha size mismatch"));
    }
    unfilter(&mut alpha, width as usize, (header >> 2) & 3);
    for (pixel, a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
        pixel[3] = a;
    }
    Ok(())
}

/// Undoes the spatial predictor: 0 none, 1 horizontal, 2 vertical, 3 gradient.
/// The first pixel predicts from 0, the first row from the left and the first
/// column from above, whatever the method.
fn unfilter(alpha: &mut [u8], width: usize, method: u8) {
    if method == 0 || width == 0 {
        return;
    }
    for i in 0..alpha.len() {
        let (x, y) = (i % width, i / width);
        let predictor = match (x, y) {
            (0, 0) => 0,
            (0, _) => alpha[i - width],
            (_, 0) => alpha[i - 1],
            _ => match method {
                1 => alpha[i - 1],
                2 => alpha[i - width],
                _ => {
                    let (left, top) = (i16::from(alpha[i - 1]), i16::from(alpha[i - width]));
                    let top_left = i16::from(alpha[i - width - 1]);
                    (left + top - top_left).clamp(0, 255) as u8
                }
            },
        };
        alpha[i] = alpha[i].wrapping_add(predictor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(chunk: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
        let mut rgba = vec![9u8; (width * height * 4) as usize];
        apply(chunk, width, height, &Limits::default(), &mut rgba)?;
        Ok(rgba.as_chunks::<4>().0.iter().map(|px| px[3]).collect())
    }

    #[test]
    fn raw_alpha_replaces_only_the_alpha_bytes() {
        let mut rgba = vec![9u8; 2 * 4];
        apply(&[0, 10, 20, 99], 2, 1, &Limits::default(), &mut rgba).unwrap();
        assert_eq!(rgba, [9, 9, 9, 10, 9, 9, 9, 20]);
    }

    #[test]
    fn filters_predict_from_the_documented_neighbours() {
        // 3x2 residuals, all 1 except the first pixel.
        let residuals = [10, 1, 1, 1, 1, 1];
        let with = |method: u8| {
            let mut chunk = vec![method << 2];
            chunk.extend_from_slice(&residuals);
            decode(&chunk, 3, 2).unwrap()
        };
        assert_eq!(with(0), residuals);
        assert_eq!(with(1), [10, 11, 12, 11, 12, 13]);
        assert_eq!(with(2), [10, 11, 12, 11, 12, 13]);
        // Gradient: left + top - top_left, so 11 + 11 - 10 + 1 = 13, then 13 + 12 - 11 + 1 = 15.
        assert_eq!(with(3), [10, 11, 12, 11, 13, 15]);
    }

    #[test]
    fn gradient_clamps_and_values_wrap() {
        let chunk = [3 << 2, 200, 100, 0, 200];
        // (1,1): left 200 + top 44 (200 + 100 wraps) - 200 = 44, + 200 = 244.
        assert_eq!(decode(&chunk, 2, 2).unwrap(), [200, 44, 200, 244]);
    }

    #[test]
    fn short_raw_alpha_is_corrupt() {
        assert!(matches!(
            decode(&[0, 1, 2, 3], 2, 2),
            Err(Error::Corrupt("webp: truncated alpha"))
        ));
        assert!(matches!(
            decode(&[], 2, 2),
            Err(Error::Corrupt("webp: empty alpha chunk"))
        ));
    }

    #[test]
    fn unknown_compression_is_corrupt() {
        for method in [2u8, 3] {
            assert!(matches!(
                decode(&[method, 0, 0, 0, 0], 2, 2),
                Err(Error::Corrupt("webp: bad alpha compression"))
            ));
        }
    }

    #[test]
    fn broken_lossless_alpha_is_an_error() {
        assert!(decode(&[1], 2, 2).is_err());
        assert!(decode(&[1, 0xff, 0xff], 2, 2).is_err());
    }
}
