//! VP8X files built by hand around the committed fixtures: every alpha
//! compression and filter, VP8X + VP8L, metadata chunks, size mismatches and
//! animation. Each decodable file is compared with the `image` oracle.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object,
};
use primateria_format_webp::{WebpDecoder, WebpEncoder};

const ALPHA_FLAG: u8 = 0x10;

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (fourcc, data) in chunks {
        body.extend_from_slice(*fourcc);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    out
}

fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
    let mut data = vec![flags, 0, 0, 0];
    data.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
    data.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
    data
}

/// Payload of the first chunk named `fourcc`.
fn chunk<'a>(file: &'a [u8], fourcc: &[u8; 4]) -> &'a [u8] {
    let mut rest = &file[12..];
    while rest.len() >= 8 {
        let len = u32::from_le_bytes([rest[4], rest[5], rest[6], rest[7]]) as usize;
        if &rest[..4] == fourcc {
            return &rest[8..8 + len];
        }
        rest = &rest[(8 + len + (len & 1)).min(rest.len())..];
    }
    panic!("no {fourcc:?} chunk");
}

fn decode(file: &[u8]) -> Result<Vec<u8>, Error> {
    let object = WebpDecoder.decode(file, &DecodeContext::new(&Limits::default()))?;
    Ok(object.as_image().expect("image").buffer.data.clone())
}

fn assert_matches_oracle(file: &[u8], what: &str) -> Vec<u8> {
    let ours = decode(file).unwrap_or_else(|e| panic!("{what}: {e}"));
    let oracle = image::load_from_memory(file)
        .unwrap_or_else(|e| panic!("{what}: oracle: {e}"))
        .to_rgba8();
    assert!(
        ours == oracle.as_raw().as_slice(),
        "{what} differs from the oracle"
    );
    ours
}

/// Residuals for alpha filter `method` (0 none, 1 horizontal, 2 vertical, 3 gradient).
fn filter_alpha(alpha: &[u8], width: usize, method: u8) -> Vec<u8> {
    (0..alpha.len())
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let predictor = match (x, y, method) {
                (_, _, 0) | (0, 0, _) => 0,
                (0, _, _) => alpha[i - width],
                (_, 0, _) | (_, _, 1) => alpha[i - 1],
                (_, _, 2) => alpha[i - width],
                _ => {
                    let left = i16::from(alpha[i - 1]);
                    let gradient =
                        left + i16::from(alpha[i - width]) - i16::from(alpha[i - width - 1]);
                    gradient.clamp(0, 255) as u8
                }
            };
            alpha[i].wrapping_sub(predictor)
        })
        .collect()
}

/// A headerless VP8L stream carrying `plane` in the green channel, from our encoder.
fn vp8l_alpha_stream(plane: &[u8], width: u32, height: u32) -> Vec<u8> {
    let rgba: Vec<u8> = plane.iter().flat_map(|&g| [0, g, 0, 255]).collect();
    let buffer = ImageBuffer::rgba8(width, height, rgba).expect("buffer");
    let webp = WebpEncoder
        .encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default(),
        )
        .expect("encode");
    chunk(&webp, b"VP8L")[5..].to_vec() // drop the 5-byte VP8L header
}

#[test]
fn every_alpha_compression_and_filter_matches_oracle() {
    let wave = fixture("webp-alpha-wave-37x29.webp");
    let (width, height) = (37u32, 29u32);
    let alpha: Vec<u8> = image::load_from_memory(&wave)
        .expect("oracle decode")
        .to_rgba8()
        .pixels()
        .map(|p| p[3])
        .collect();
    let vp8 = chunk(&wave, b"VP8 ");
    let header = vp8x(ALPHA_FLAG, width, height);
    for method in 0..4u8 {
        let residuals = filter_alpha(&alpha, width as usize, method);
        let mut raw = vec![method << 2];
        raw.extend_from_slice(&residuals);
        let mut lossless = vec![(method << 2) | 1];
        lossless.extend_from_slice(&vp8l_alpha_stream(&residuals, width, height));
        for (compression, alph) in [("raw", raw), ("vp8l", lossless)] {
            let file = riff(&[(b"VP8X", &header), (b"ALPH", &alph), (b"VP8 ", vp8)]);
            let rgba = assert_matches_oracle(&file, &format!("{compression} filter {method}"));
            let ours: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
            assert_eq!(ours, alpha, "{compression} filter {method}");
        }
    }
}

#[test]
fn preprocessing_bits_are_ignored() {
    let wave = fixture("webp-alpha-wave-37x29.webp");
    let mut alph = chunk(&wave, b"ALPH").to_vec();
    let expected = decode(&wave).unwrap();
    alph[0] |= 1 << 4; // level reduction hint
    let header = vp8x(ALPHA_FLAG, 37, 29);
    let file = riff(&[
        (b"VP8X", &header),
        (b"ALPH", &alph),
        (b"VP8 ", chunk(&wave, b"VP8 ")),
    ]);
    assert_eq!(decode(&file).unwrap(), expected);
}

#[test]
fn vp8x_with_vp8l_matches_oracle_and_the_simple_file() {
    let simple = fixture("lossless.webp");
    let header = vp8x(ALPHA_FLAG, 64, 48);
    let file = riff(&[(b"VP8X", &header), (b"VP8L", chunk(&simple, b"VP8L"))]);
    assert_eq!(
        assert_matches_oracle(&file, "VP8X + VP8L"),
        decode(&simple).unwrap()
    );
}

#[test]
fn metadata_chunks_are_skipped() {
    let simple = fixture("webp-lossy-q75-64x64.webp");
    let header = vp8x(0x20 | 0x08 | 0x04, 64, 64); // ICC, EXIF, XMP flags
    let file = riff(&[
        (b"VP8X", &header),
        (b"ICCP", b"not really a profile"),
        (b"VP8 ", chunk(&simple, b"VP8 ")),
        (b"EXIF", b"exif?"),
        (b"XMP ", b"<x/>"),
    ]);
    assert_eq!(
        assert_matches_oracle(&file, "metadata"),
        decode(&simple).unwrap()
    );
}

#[test]
fn opaque_vp8x_without_alph_decodes_opaque() {
    let simple = fixture("webp-lossy-q95-37x29.webp");
    let file = riff(&[
        (b"VP8X", &vp8x(0, 37, 29)),
        (b"VP8 ", chunk(&simple, b"VP8 ")),
    ]);
    let rgba = assert_matches_oracle(&file, "VP8X without ALPH");
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
}

#[test]
fn canvas_size_must_match_the_frame() {
    let simple = fixture("webp-lossy-q95-37x29.webp");
    for (w, h) in [(36, 29), (37, 30), (1, 1)] {
        let file = riff(&[
            (b"VP8X", &vp8x(0, w, h)),
            (b"VP8 ", chunk(&simple, b"VP8 ")),
        ]);
        assert!(matches!(
            decode(&file),
            Err(Error::Corrupt("webp: canvas size mismatch"))
        ));
    }
    let lossless = fixture("lossless.webp");
    let file = riff(&[
        (b"VP8X", &vp8x(0, 48, 64)),
        (b"VP8L", chunk(&lossless, b"VP8L")),
    ]);
    assert!(matches!(
        decode(&file),
        Err(Error::Corrupt("webp: canvas size mismatch"))
    ));
}

#[test]
fn alph_size_mismatch_is_corrupt() {
    let wave = fixture("webp-alpha-wave-37x29.webp");
    let header = vp8x(ALPHA_FLAG, 37, 29);
    let vp8 = chunk(&wave, b"VP8 ");
    let short_raw = vec![0u8; 37 * 29]; // header byte + one byte too few
    let file = riff(&[(b"VP8X", &header), (b"ALPH", &short_raw), (b"VP8 ", vp8)]);
    assert!(matches!(
        decode(&file),
        Err(Error::Corrupt("webp: truncated alpha"))
    ));

    // A VP8L alpha stream encoded for a smaller plane runs out of data.
    let small = vp8l_alpha_stream(&[7u8; 4 * 4], 4, 4);
    let mut alph = vec![1u8];
    alph.extend_from_slice(&small);
    let file = riff(&[(b"VP8X", &header), (b"ALPH", &alph), (b"VP8 ", vp8)]);
    assert!(matches!(decode(&file), Err(Error::Corrupt(_))));

    for bad in [&[][..], &[2u8, 0, 0][..]] {
        let file = riff(&[(b"VP8X", &header), (b"ALPH", bad), (b"VP8 ", vp8)]);
        assert!(matches!(decode(&file), Err(Error::Corrupt(_))));
    }
}

#[test]
fn a_still_image_flagged_as_animation_decodes() {
    let frame = fixture("webp-lossy-q50-1x1.webp");
    let flagged = riff(&[
        (b"VP8X", &vp8x(0x02, 1, 1)),
        (b"VP8 ", chunk(&frame, b"VP8 ")),
    ]);
    assert_matches_oracle(&frame, "still");
    assert_eq!(decode(&flagged).unwrap(), decode(&frame).unwrap());
}

#[test]
fn an_animation_without_a_whole_frame_is_corrupt() {
    let empty = riff(&[
        (b"VP8X", &vp8x(0, 1, 1)),
        (b"ANIM", &[0; 6]),
        (b"ANMF", &[0; 24]),
    ]);
    assert!(matches!(decode(&empty), Err(Error::Corrupt(_))));
}

#[test]
fn every_prefix_of_an_alpha_file_is_an_error_not_a_panic() {
    let wave = fixture("webp-alpha-wave-37x29.webp");
    for cut in 0..wave.len() {
        assert!(
            decode(&wave[..cut]).is_err(),
            "prefix of {cut} bytes decoded"
        );
    }
}
