//! Hand-built PSD layouts, round trips through the encoder and refusals.
//! Real Photoshop and Premiere files (22 local ones, RGB with and without
//! transparency) were checked against Pillow and ffmpeg byte for byte when
//! this crate was written; they are Adobe's, so they are not fixtures here.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits,
    Object, PixelFormat, Probe,
};
use primateria_format_psd::{PsdDecoder, PsdEncoder, PsdProbe};

fn decode(input: &[u8]) -> Result<Image, Error> {
    match PsdDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Image(image) => Ok(image),
        other => panic!("{other:?}"),
    }
}

fn encode(image: Image) -> Vec<u8> {
    PsdEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap()
}

/// A PSD with `layers` as its layer section body and raw image data.
fn psd(
    version: u16,
    channels: u16,
    (w, h): (u32, u32),
    depth: u16,
    mode: u16,
    sections: [&[u8]; 3],
    data: &[u8],
) -> Vec<u8> {
    let mut file = b"8BPS".to_vec();
    file.extend(version.to_be_bytes());
    file.extend([0; 6]);
    file.extend(channels.to_be_bytes());
    file.extend(h.to_be_bytes());
    file.extend(w.to_be_bytes());
    file.extend(depth.to_be_bytes());
    file.extend(mode.to_be_bytes());
    for (i, section) in sections.iter().enumerate() {
        if i == 2 && version == 2 {
            file.extend((section.len() as u64).to_be_bytes());
        } else {
            file.extend((section.len() as u32).to_be_bytes());
        }
        file.extend(*section);
    }
    file.extend(data);
    file
}

fn raw(planes: &[&[u8]]) -> Vec<u8> {
    let mut data = vec![0, 0];
    for plane in planes {
        data.extend(*plane);
    }
    data
}

#[test]
fn hand_built_layouts() {
    // 16-bit grey, 2x1.
    let file = psd(
        1,
        1,
        (2, 1),
        16,
        1,
        [&[], &[], &[]],
        &raw(&[&[0xFF, 0xFF, 0x80, 0x00]]),
    );
    let image = decode(&file).unwrap();
    assert_eq!(image.buffer.format, PixelFormat::Gray8);
    assert_eq!(image.buffer.data, [255, 128]);

    // Bitmap: 1 is black; 9 pixels pad the row to 2 bytes.
    let file = psd(
        1,
        1,
        (9, 1),
        1,
        0,
        [&[], &[], &[]],
        &raw(&[&[0b1010_0000, 0x80]]),
    );
    assert_eq!(
        decode(&file).unwrap().buffer.data,
        [0, 255, 0, 255, 255, 255, 255, 255, 0]
    );

    // Indexed, with index 1 transparent (resource 1047).
    let mut palette = vec![0; 768];
    palette[1] = 10; // red of entry 1
    palette[256 + 2] = 20; // green of entry 2
    let mut resources = b"8BIM\x04\x17\0\0\0\0\0\x02".to_vec();
    resources.extend([0, 1]);
    let file = psd(
        1,
        1,
        (3, 1),
        8,
        2,
        [&palette, &resources, &[]],
        &raw(&[&[0, 1, 2]]),
    );
    let image = decode(&file).unwrap();
    assert_eq!(image.buffer.format, PixelFormat::Rgba8);
    assert_eq!(
        image.buffer.data,
        [0, 0, 0, 255, 10, 0, 0, 0, 0, 20, 0, 255]
    );

    // RGB plus an extra channel: a saved selection unless the layer count is negative.
    let planes: [&[u8]; 4] = [&[1], &[2], &[3], &[4]];
    let file = psd(1, 4, (1, 1), 8, 3, [&[], &[], &[]], &raw(&planes));
    assert_eq!(decode(&file).unwrap().buffer.format, PixelFormat::Rgb8);
    let layers = [0, 0, 0, 2, 0xFF, 0xFF];
    let file = psd(1, 4, (1, 1), 8, 3, [&[], &[], &layers], &raw(&planes));
    assert_eq!(decode(&file).unwrap().buffer.data, [1, 2, 3, 4]);

    // PSB: 8-byte layer section length and 4-byte row counts.
    let mut data = vec![0, 1];
    data.extend(2u32.to_be_bytes());
    data.extend([0xFF, 7]); // a run of 2
    let file = psd(2, 1, (2, 1), 8, 1, [&[], &[], &[]], &data);
    assert_eq!(decode(&file).unwrap().buffer.data, [7, 7]);
    assert_eq!(PsdProbe.probe(&file), Confidence::Certain);
}

#[test]
fn refusals() {
    let unsupported = |mode: u16, depth: u16, compression: u8| {
        let mut data = vec![0, compression];
        data.extend([0; 16]);
        let file = psd(1, 4, (1, 1), depth, mode, [&[], &[], &[]], &data);
        matches!(decode(&file), Err(Error::UnsupportedFeature(_)))
    };
    assert!(unsupported(4, 8, 0), "CMYK");
    assert!(unsupported(9, 8, 0), "Lab");
    assert!(unsupported(3, 32, 0), "32-bit");
    assert!(unsupported(3, 8, 2), "ZIP");
    let file = psd(1, 3, (2, 2), 8, 3, [&[], &[], &[]], &raw(&[&[1, 2, 3]]));
    assert!(matches!(
        decode(&file),
        Err(Error::Corrupt("psd: truncated file"))
    ));
    let mut data = vec![0, 1, 0, 3];
    data.extend([0xFE, 9]); // a run of 3 where the row holds 2
    let file = psd(1, 1, (2, 1), 8, 1, [&[], &[], &[]], &data[..]);
    assert!(matches!(decode(&file), Err(Error::Corrupt(_))));
    assert_eq!(PsdProbe.probe(b"8BPS\0\x03"), Confidence::No);
}

#[test]
fn encoder_round_trips() {
    let rgb: Vec<u8> = (0..4 * 3 * 3).map(|i| (i * 41 % 256) as u8).collect();
    let image = Image::new(ImageBuffer::new(4, 3, PixelFormat::Rgb8, rgb.clone()).unwrap());
    let back = decode(&encode(image)).unwrap();
    assert_eq!(
        (back.buffer.format, back.buffer.data),
        (PixelFormat::Rgb8, rgb)
    );

    let gray: Vec<u8> = (0..=255).collect();
    let image = Image::new(ImageBuffer::new(16, 16, PixelFormat::Gray8, gray.clone()).unwrap());
    let back = decode(&encode(image)).unwrap();
    assert_eq!(
        (back.buffer.format, back.buffer.data),
        (PixelFormat::Gray8, gray)
    );

    // Transparency comes back through the composite's alpha and the layer count.
    let rgba = vec![1, 2, 3, 0, 4, 5, 6, 128, 7, 8, 9, 255];
    let image = Image::new(ImageBuffer::new(3, 1, PixelFormat::Rgba8, rgba.clone()).unwrap());
    let back = decode(&encode(image)).unwrap();
    assert_eq!(
        (back.buffer.format, back.buffer.data),
        (PixelFormat::Rgba8, rgba)
    );

    let mut image = Image::new(ImageBuffer::new(1, 1, PixelFormat::Gray8, vec![9]).unwrap());
    image.meta.dpi = Some((300.0, 150.5));
    assert_eq!(
        decode(&encode(image)).unwrap().meta.dpi,
        Some((300.0, 150.5))
    );
}
