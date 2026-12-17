//! PCX files written by ffmpeg 6.0, checked against ffmpeg's own decode
//! (the `.rgb` next to each, raw RGB24), plus hand-built layouts ffmpeg does
//! not write and round trips through the encoder. The fixtures came from:
//!
//! ```text
//! ffmpeg -f lavfi -i testsrc2=size=64x48:rate=1 -frames:v 1 \
//!     -vf format=rgb24,crop=<w>:<h>:0:0 -pix_fmt <fmt> pcx-ffmpeg-<fmt>-<w>x<h>.pcx
//! ffmpeg -i pcx-ffmpeg-<fmt>-<w>x<h>.pcx -f rawvideo -pix_fmt rgb24 pcx-ffmpeg-<fmt>-<w>x<h>.rgb
//! ```

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits,
    Object, PixelFormat, Probe,
};
use primateria_format_pcx::{PcxDecoder, PcxEncoder, PcxProbe};

const FIXTURES: [&str; 7] = [
    "pcx-ffmpeg-rgb24-64x48",
    "pcx-ffmpeg-rgb24-63x47",
    "pcx-ffmpeg-pal8-63x47",
    "pcx-ffmpeg-gray-64x48",
    "pcx-ffmpeg-monob-64x48",
    "pcx-ffmpeg-monob-63x47",
    "pcx-ffmpeg-rgb4_byte-64x48",
];

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/");
    std::fs::read(format!("{dir}{name}")).expect("read fixture")
}

fn decode(input: &[u8]) -> Result<Image, Error> {
    match PcxDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Image(image) => Ok(image),
        other => panic!("{other:?}"),
    }
}

fn rgb(image: &Image) -> Vec<u8> {
    image
        .buffer
        .to_format(PixelFormat::Rgb8)
        .unwrap()
        .data
        .clone()
}

fn encode(buffer: ImageBuffer) -> Vec<u8> {
    PcxEncoder
        .encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default(),
        )
        .unwrap()
}

#[test]
fn ffmpeg_files_decode_as_ffmpeg_decodes_them() {
    for name in FIXTURES {
        let image = decode(&fixture(&format!("{name}.pcx"))).unwrap();
        assert_eq!(rgb(&image), fixture(&format!("{name}.rgb")), "{name}");
        assert_eq!(
            PcxProbe.probe(&fixture(&format!("{name}.pcx"))),
            Confidence::Certain
        );
    }
    let gray = decode(&fixture("pcx-ffmpeg-gray-64x48.pcx")).unwrap();
    assert_eq!(gray.buffer.format, PixelFormat::Gray8);
    let mono = decode(&fixture("pcx-ffmpeg-monob-63x47.pcx")).unwrap();
    assert_eq!(mono.buffer.format, PixelFormat::Gray8);
    let colour = decode(&fixture("pcx-ffmpeg-pal8-63x47.pcx")).unwrap();
    assert_eq!(colour.buffer.format, PixelFormat::Rgb8);
    // ffmpeg's 1:1 aspect ratio in the DPI fields is not a resolution.
    assert_eq!(colour.meta.dpi, None);
}

/// A header for `width`x`height`, `bits` per pixel in `planes` planes.
fn header(
    width: u16,
    height: u16,
    bits: u8,
    planes: u8,
    bytes_per_line: u16,
    rle: bool,
) -> Vec<u8> {
    let mut file = vec![0x0A, 5, u8::from(rle), bits, 0, 0, 0, 0];
    file.extend((width - 1).to_le_bytes());
    file.extend((height - 1).to_le_bytes());
    file.extend([0; 4]);
    for i in 0..16u8 {
        file.extend([i * 16, 255 - i * 16, i]); // EGA palette
    }
    file.push(0);
    file.push(planes);
    file.extend(bytes_per_line.to_le_bytes());
    file.resize(128, 0);
    file
}

#[test]
fn hand_built_layouts() {
    // 4 bits in one plane: indices 1, 15, 0 (odd width, padded line).
    let mut file = header(3, 1, 4, 1, 2, false);
    file.extend([0x1F, 0x00]);
    let image = decode(&file).unwrap();
    assert_eq!(rgb(&image), [16, 239, 1, 240, 15, 15, 0, 255, 0]);

    // EGA: 1 bit in 4 planes, plane 0 the lowest bit; pixel 0 = 0b1010 = 10.
    let mut file = header(2, 1, 1, 4, 2, false);
    file.extend([0x00, 0, 0x80, 0, 0x40, 0, 0xC0, 0]);
    assert_eq!(rgb(&decode(&file).unwrap()), [160, 95, 10, 192, 63, 12]);

    // 2 bits: indices 3, 2, 1, 0.
    let mut file = header(4, 1, 2, 1, 2, false);
    file.extend([0b11_10_01_00, 0]);
    assert_eq!(
        rgb(&decode(&file).unwrap()),
        [48, 207, 3, 32, 223, 2, 16, 239, 1, 0, 255, 0]
    );

    // 8-bit without a VGA palette: a grey ramp.
    let mut file = header(2, 1, 8, 1, 2, true);
    file.extend([7, 0xC1, 0xC8]);
    let image = decode(&file).unwrap();
    assert_eq!(image.buffer.format, PixelFormat::Gray8);
    assert_eq!(image.buffer.data, [7, 0xC8]);

    // RGBA in 4 planes, one RLE run crossing from row 0 into row 1.
    let mut file = header(1, 2, 8, 4, 2, true);
    file.extend([1, 0, 2, 0, 3, 0, 0xC3, 4, 0, 5, 0, 6, 0, 7, 0]);
    let image = decode(&file).unwrap();
    assert_eq!(image.buffer.format, PixelFormat::Rgba8);
    assert_eq!(image.buffer.data, [1, 2, 3, 4, 4, 5, 6, 7]);
}

#[test]
fn refusals() {
    let mut file = header(4, 4, 8, 1, 4, true);
    file.extend([0xC5, 9]);
    assert!(matches!(
        decode(&file),
        Err(Error::Corrupt("pcx: truncated pixel data"))
    ));
    let file = header(4, 4, 4, 3, 2, true);
    assert!(matches!(decode(&file), Err(Error::UnsupportedFeature(_))));
    let file = header(9, 1, 8, 1, 8, true);
    assert!(matches!(
        decode(&file),
        Err(Error::Corrupt("pcx: scan line shorter than the width"))
    ));
    assert_eq!(
        PcxProbe.probe(b"\n\x05\x01\x08 just a text file that starts with a newline"),
        Confidence::No
    );
}

#[test]
fn encoder_round_trips() {
    let width = 5;
    let rgb: Vec<u8> = (0..width * 3 * 3).map(|i| (i * 37 % 256) as u8).collect();
    let buffer = ImageBuffer::new(width, 3, PixelFormat::Rgb8, rgb.clone()).unwrap();
    let back = decode(&encode(buffer)).unwrap();
    assert_eq!(back.buffer.format, PixelFormat::Rgb8);
    assert_eq!(back.buffer.data, rgb);

    let gray: Vec<u8> = (0..=255).chain(0..=255).collect();
    let buffer = ImageBuffer::new(256, 2, PixelFormat::Gray8, gray.clone()).unwrap();
    let back = decode(&encode(buffer)).unwrap();
    assert_eq!(back.buffer.format, PixelFormat::Gray8);
    assert_eq!(back.buffer.data, gray);

    // Alpha 0 becomes the white background, alpha 255 keeps the colour.
    let buffer = ImageBuffer::new(
        2,
        1,
        PixelFormat::Rgba8,
        vec![10, 20, 30, 0, 10, 20, 30, 255],
    )
    .unwrap();
    assert_eq!(
        decode(&encode(buffer)).unwrap().buffer.data,
        [255, 255, 255, 10, 20, 30]
    );

    // DPI is written and read back.
    let mut image = Image::new(ImageBuffer::new(1, 1, PixelFormat::Gray8, vec![0]).unwrap());
    image.meta.dpi = Some((300.0, 300.0));
    let file = PcxEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap();
    assert_eq!(decode(&file).unwrap().meta.dpi, Some((300.0, 300.0)));

    // A run longer than 63 and bytes of 0xC0 and up survive.
    let buffer = ImageBuffer::new(130, 1, PixelFormat::Gray8, vec![0xC7; 130]).unwrap();
    assert_eq!(
        decode(&encode(buffer)).unwrap().buffer.data,
        vec![0xC7; 130]
    );
}
