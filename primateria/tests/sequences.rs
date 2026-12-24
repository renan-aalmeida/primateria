//! Animations and pages: what another decoder sees in a file before and after it is
//! converted. The `image` crate reads the animations; `moving.sh` made them.

use std::io::Cursor;

use image::AnimationDecoder;
use primateria::{
    Animation, Canvas, DecodeContext, Dispose, EncodeOptions, FormatId, Frame, Image, ImageBuffer,
    Limits, Object, Sequence,
};

const ANIMATED: [FormatId; 3] = [FormatId::Gif, FormatId::Png, FormatId::Webp];

/// Milliseconds and the whole picture in RGBA.
type Shown = Vec<(u32, Vec<u8>)>;

fn fixture(name: &str) -> Vec<u8> {
    let here = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let shared = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/");
    std::fs::read(format!("{here}{name}"))
        .or_else(|_| std::fs::read(format!("{shared}{name}")))
        .expect("read fixture")
}

fn moving(format: FormatId) -> Vec<u8> {
    fixture(&format!("moving.{format}"))
}

/// What the `image` crate shows of an animation.
fn oracle(file: &[u8], format: FormatId) -> Shown {
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    let file = Cursor::new(file);
    let frames = match format {
        FormatId::Gif => GifDecoder::new(file).unwrap().into_frames(),
        FormatId::Png => {
            let png = PngDecoder::new(file).unwrap();
            png.apng().unwrap().into_frames()
        }
        _ => WebPDecoder::new(file).unwrap().into_frames(),
    };
    let frames = frames.map(|frame| {
        let frame = frame.unwrap();
        let (time, parts) = frame.delay().numer_denom_ms();
        ((time + parts / 2) / parts, visible(frame.buffer()))
    });
    frames.collect()
}

/// The pixels, without the colour of what is transparent.
fn visible(rgba: &[u8]) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0.iter();
    let shown = pixels.map(|&pixel| if pixel[3] == 0 { [0; 4] } else { pixel });
    shown.collect::<Vec<_>>().into_flattened()
}

/// What an animation shows after each change.
fn shown(image: &Image) -> Shown {
    let animation = animation(image);
    let mut canvas = image.buffer.clone();
    let mut shown = vec![(animation.delay, visible(&canvas.data))];
    for frame in &animation.frames {
        let (x, y) = (frame.x as usize, frame.y as usize);
        let rows = frame
            .buffer
            .data
            .chunks_exact(frame.buffer.width as usize * 4);
        for (i, row) in rows.enumerate() {
            let at = ((y + i) * canvas.width as usize + x) * 4;
            canvas.data[at..at + row.len()].copy_from_slice(row);
        }
        shown.push((frame.delay, visible(&canvas.data)));
    }
    shown
}

fn animation(image: &Image) -> &Animation {
    match &image.sequence {
        Some(Sequence::Animation(animation)) => animation,
        other => panic!("no animation but {other:?}"),
    }
}

fn pages(image: &Image) -> Vec<&ImageBuffer> {
    match &image.sequence {
        Some(Sequence::Pages(pages)) => pages.iter().map(|page| &page.buffer).collect(),
        other => panic!("no pages but {other:?}"),
    }
}

fn decode(file: &[u8], format: FormatId) -> Image {
    let object = primateria::registry().decode_from(file, format, &Limits::default());
    match object.unwrap() {
        Object::Image(image) => image,
        other => panic!("{:?}", other.class()),
    }
}

/// The output, and whether pictures are missing from it.
fn convert(file: &[u8], from: FormatId, to: FormatId) -> (Vec<u8>, bool) {
    let (limits, options) = (Limits::default(), EncodeOptions::default());
    primateria::registry()
        .convert_reporting(file, from, to, &limits, &options)
        .unwrap()
}

/// As a GIF shows it: a pixel is opaque or not there.
fn as_gif(shown: Shown) -> Shown {
    let opaque = |mut pixels: Vec<u8>| {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            *pixel = match *pixel {
                [r, g, b, a] if a >= 128 => [r, g, b, 255],
                _ => [0; 4],
            };
        }
        pixels
    };
    let shown = shown.into_iter();
    shown
        .map(|(delay, pixels)| (delay, opaque(pixels)))
        .collect()
}

#[test]
fn animations_decode_as_in_the_oracle() {
    for format in ANIMATED {
        let file = moving(format);
        let image = decode(&file, format);
        assert_eq!(shown(&image), oracle(&file, format), "{format}");
        assert_eq!(animation(&image).frames.len(), 7, "{format}");
        assert_eq!(animation(&image).plays, 3, "{format}");
        assert!(!image.more, "{format}");
    }
    for (name, format) in [
        ("gif-animated.gif", FormatId::Gif),
        ("webp-animated-16x16.webp", FormatId::Webp),
    ] {
        let file = fixture(name);
        assert_eq!(
            shown(&decode(&file, format)),
            oracle(&file, format),
            "{name}"
        );
    }
}

#[test]
fn an_animation_keeps_its_frames_and_times_in_another_format() {
    for from in ANIMATED {
        let file = moving(from);
        let before = oracle(&file, from);
        for to in ANIMATED {
            let (converted, more) = convert(&file, from, to);
            let expected = match to {
                FormatId::Gif => as_gif(before.clone())
                    .into_iter()
                    .map(|(delay, pixels)| ((delay + 5) / 10 * 10, pixels))
                    .collect(),
                _ => before.clone(),
            };
            assert_eq!(oracle(&converted, to), expected, "{from} to {to}");
            assert!(!more, "{from} to {to}");
            assert_eq!(
                animation(&decode(&converted, to)).plays,
                3,
                "{from} to {to}"
            );
        }
    }
}

#[test]
fn the_first_picture_is_all_there_is_in_other_formats() {
    for from in ANIMATED {
        let file = moving(from);
        let first = image::load_from_memory(&file).unwrap().to_rgba8();
        for to in [FormatId::Bmp, FormatId::Tiff, FormatId::Jpeg, FormatId::Pdf] {
            let (converted, more) = convert(&file, from, to);
            assert!(more, "{from} to {to}");
            if to == FormatId::Tiff {
                let after = image::load_from_memory(&converted).unwrap().to_rgba8();
                assert_eq!(visible(&after), visible(&first), "{from}");
            }
        }
    }
    let still = fixture("gif87a-static.gif");
    assert!(!convert(&still, FormatId::Gif, FormatId::Bmp).1);
}

#[test]
fn times_survive_in_every_unit() {
    let delays = [0, 10, 33, 33, 33, 1000, 65_530, 655_350, 70_001];
    let mut canvas = Canvas::new(2, 2, &Limits::default()).unwrap();
    for (i, delay) in delays.into_iter().enumerate() {
        let frame = Frame {
            x: 0,
            y: 0,
            delay,
            buffer: ImageBuffer::rgba8(2, 2, [i as u8, 0, 0, 255].repeat(4)).unwrap(),
        };
        canvas.draw(frame, false, Dispose::Keep).unwrap();
    }
    let object = Object::Image(canvas.finish(0).unwrap());
    let registry = primateria::registry();
    let after = |format| -> Vec<u32> {
        let encoder = registry.encoder(format).unwrap();
        let file = encoder.encode(&object, &EncodeOptions::default()).unwrap();
        assert_eq!(animation(&decode(&file, format)).plays, 0, "{format}");
        shown(&decode(&file, format)).iter().map(|s| s.0).collect()
    };
    assert_eq!(after(FormatId::Webp), delays);
    // Above 65 seconds an APNG has tenths and hundredths, and a GIF ends at 655 seconds.
    let mut png = delays;
    png[8] = 70_000;
    assert_eq!(after(FormatId::Png), png);
    let gif = [0, 10, 30, 40, 30, 1000, 65_530, 655_350, 70_000];
    assert_eq!(after(FormatId::Gif), gif);
}

#[test]
fn an_animation_turns_upright_with_its_exif() {
    let image = decode(&moving(FormatId::Webp), FormatId::Webp);
    let mut turned = image.clone();
    // Big-endian TIFF with one entry, Orientation 6.
    let exif = b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    turned.meta.exif = Some(exif.to_vec());
    let registry = primateria::registry();
    let webp = registry.encoder(FormatId::Webp).unwrap();
    let file = webp
        .encode(&Object::Image(turned), &EncodeOptions::default())
        .unwrap();
    let (converted, _) = convert(&file, FormatId::Webp, FormatId::Png);
    let after = decode(&converted, FormatId::Png);
    let (width, height) = (image.buffer.width as usize, image.buffer.height as usize);
    assert_eq!(after.buffer.width as usize, height);
    let quarter = |pixels: &[u8]| -> Vec<u8> {
        let at = |x: usize, y: usize| (y * width + x) * 4;
        let places = (0..width).flat_map(|x| (0..height).rev().map(move |y| (x, y)));
        places
            .flat_map(|(x, y)| pixels[at(x, y)..at(x, y) + 4].to_vec())
            .collect()
    };
    let before = shown(&image).into_iter();
    let before: Shown = before.map(|(time, p)| (time, quarter(&p))).collect();
    assert_eq!(shown(&after), before);
}

/// A gray TIFF with a page for each `(width, height, NewSubfileType, compression)`, whose
/// pixels all are the page's number.
fn tiff(pages: &[(u8, u8, u8, u8)]) -> Vec<u8> {
    let mut out = b"II\x2A\0\x08\0\0\0".to_vec();
    for (number, &(width, height, kind, compression)) in pages.iter().enumerate() {
        let bytes = u32::from(width) * u32::from(height);
        let start = out.len() as u32;
        let pixels = start + 2 + 9 * 12 + 4;
        let end = (pixels + bytes).next_multiple_of(2);
        let fields: [(u16, u32); 9] = [
            (254, kind.into()),
            (256, width.into()),
            (257, height.into()),
            (258, 8),
            (259, compression.into()),
            (262, 1),
            (273, pixels),
            (277, 1),
            (279, bytes),
        ];
        out.extend(9u16.to_le_bytes());
        for (tag, value) in fields {
            out.extend(tag.to_le_bytes());
            // One SHORT.
            out.extend([3, 0, 1, 0, 0, 0]);
            out.extend(value.to_le_bytes());
        }
        let next = if number + 1 < pages.len() { end } else { 0 };
        out.extend(next.to_le_bytes());
        out.resize(end as usize, number as u8);
    }
    out
}

/// How many images the chain of a little-endian TIFF has.
fn chain(tiff: &[u8]) -> usize {
    let word = |at: usize| u32::from_le_bytes(tiff[at..at + 4].try_into().unwrap()) as usize;
    let next = |at: usize| word(at + 2 + usize::from(tiff[at]) * 12);
    std::iter::successors(Some(word(4)), |&at| Some(next(at)).filter(|&at| at != 0)).count()
}

#[test]
fn a_tiff_keeps_its_pages_in_tiff_and_pdf() {
    // The second is a smaller copy of the first, and the fourth a mask.
    let file = tiff(&[
        (12, 8, 2, 1),
        (6, 4, 1, 1),
        (5, 9, 2, 1),
        (5, 9, 4, 1),
        (12, 8, 2, 1),
    ]);
    assert_eq!(chain(&file), 5);
    let image = decode(&file, FormatId::Tiff);
    let found = |buffer: &ImageBuffer| (buffer.width, buffer.height, buffer.data[0]);
    let later: Vec<_> = pages(&image).into_iter().map(found).collect();
    assert_eq!(found(&image.buffer), (12, 8, 0));
    assert_eq!(later, [(5, 9, 2), (12, 8, 4)]);

    let (again, more) = convert(&file, FormatId::Tiff, FormatId::Tiff);
    assert_eq!((chain(&again), more), (3, false));
    assert_eq!(decode(&again, FormatId::Tiff).sequence, image.sequence);

    let (pdf, more) = convert(&file, FormatId::Tiff, FormatId::Pdf);
    let count = |what: &[u8]| pdf.windows(what.len()).filter(|w| *w == what).count();
    assert_eq!((count(b"/Count 3"), count(b"/Type /Page ")), (1, 3));
    assert!(!more);

    let (png, more) = convert(&file, FormatId::Tiff, FormatId::Png);
    assert_eq!(decode(&png, FormatId::Png).buffer, image.buffer);
    assert!(more);
}

#[test]
fn what_cannot_be_read_ends_the_pictures() {
    for format in [FormatId::Gif, FormatId::Webp] {
        let mut file = moving(format);
        let whole = shown(&decode(&file, format));
        if format == FormatId::Gif {
            file.truncate(file.len() - 20);
        } else {
            let last = file.windows(4).rposition(|w| w == b"VP8L").unwrap();
            // The signature of its data.
            file[last + 8] = 0;
        }
        let image = decode(&file, format);
        assert_eq!(shown(&image), whole[..whole.len() - 1], "{format}");
        assert!(image.more, "{format}");
    }
    // No such compression.
    let file = tiff(&[(3, 3, 0, 1), (3, 3, 0, 1), (3, 3, 0, 99), (3, 3, 0, 1)]);
    let image = decode(&file, FormatId::Tiff);
    assert_eq!((pages(&image).len(), image.more), (1, true));
    // The first picture has to be whole.
    let mut file = moving(FormatId::Gif);
    file.truncate(60);
    let registry = primateria::registry();
    assert!(registry
        .decode_from(&file, FormatId::Gif, &Limits::default())
        .is_err());
}

#[test]
fn pages_that_point_to_each_other_end() {
    let mut file = tiff(&[(2, 2, 0, 1), (2, 2, 0, 1)]);
    let second = 8 + 2 + 9 * 12 + 4 + 4;
    let link = second + 2 + 9 * 12;
    file[link..link + 4].copy_from_slice(&8u32.to_le_bytes());
    let image = decode(&file, FormatId::Tiff);
    assert_eq!((pages(&image).len(), image.more), (1, false));
}

#[test]
fn a_decoder_can_stop_at_the_first_picture() {
    let limits = Limits::default();
    for format in ANIMATED {
        let file = moving(format);
        let registry = primateria::registry();
        let decoder = registry.decoder(format).unwrap();
        let object = decoder
            .decode(&file, &DecodeContext::new(&limits).only_first())
            .unwrap();
        let image = object.as_image().unwrap();
        assert!(image.more && image.sequence.is_none(), "{format}");
        assert_eq!(image.buffer, decode(&file, format).buffer, "{format}");
    }
}

/// The next of a fixed series of numbers, below `end`.
fn random(state: &mut u32, end: u32) -> u32 {
    for shift in [13, -17, 5] {
        *state ^= match shift {
            0.. => *state << shift,
            _ => *state >> -shift,
        };
    }
    *state % end
}

/// A chunk of a WebP file (`"VP8L"`) or a PNG (`"IDAT"`), without its head.
fn chunk<'a>(file: &'a [u8], name: &[u8; 4]) -> &'a [u8] {
    let at = file.windows(4).position(|w| w == name).unwrap();
    let length = match name {
        b"IDAT" => u32::from_be_bytes(file[at - 4..at].try_into().unwrap()),
        _ => u32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()),
    };
    let start = if name == b"IDAT" { at + 4 } else { at + 8 };
    &file[start..start + length as usize]
}

fn png_chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    let table = |byte: u32| (0..8).fold(byte, |c, _| (c >> 1) ^ (0xEDB8_8320 * (c & 1)));
    let crc = name.iter().chain(data).fold(!0u32, |crc, &byte| {
        (crc >> 8) ^ table((crc ^ u32::from(byte)) & 255)
    });
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(name);
    out.extend(data);
    out.extend((!crc).to_be_bytes());
}

const WIDTH: u32 = 14;
const HEIGHT: u32 = 11;

struct Part {
    place: [u32; 4],
    /// Keep, clear or restore.
    dispose: u8,
    over: bool,
    /// As a still image of `format`.
    file: Vec<u8>,
}

/// Up to six pictures anywhere on the canvas, with what each does to the ones before.
fn parts(state: &mut u32, format: FormatId) -> Vec<Part> {
    let registry = primateria::registry();
    let encoder = registry.encoder(format).unwrap();
    let count = 2 + random(state, 5);
    let mut last = 0;
    let part = |number| {
        let (mut x, mut y) = (random(state, WIDTH), random(state, HEIGHT));
        if format == FormatId::Webp {
            (x, y) = (x & !1, y & !1);
        }
        if format == FormatId::Png && number == 0 {
            (x, y) = (0, 0);
        }
        let (mut width, mut height) = (1 + random(state, WIDTH - x), 1 + random(state, HEIGHT - y));
        if format == FormatId::Png && number == 0 {
            (width, height) = (WIDTH, HEIGHT);
        }
        let mut pixels = Vec::new();
        for _ in 0..width * height {
            let shade = random(state, 3) as u8 * 100;
            let alpha = if random(state, 3) == 0 { 0 } else { 255 };
            pixels.extend([shade, number as u8 * 40, 7, alpha]);
        }
        // One of each, for the encoders to write them all alike.
        pixels[3] = 0;
        let image = Image::new(ImageBuffer::rgba8(width, height, pixels).unwrap());
        last = match (format, last) {
            (FormatId::Webp, _) => random(state, 2) as u8,
            // After a picture that goes, one that gives back what was there brings the
            // former back in the oracle. ffmpeg 6.0 agreed with us on 26 of 26 such files.
            (FormatId::Png, 1) => random(state, 2) as u8,
            _ => random(state, 3) as u8,
        };
        Part {
            place: [x, y, width, height],
            dispose: last,
            over: format == FormatId::Gif || random(state, 2) == 0,
            file: encoder
                .encode(&Object::Image(image), &EncodeOptions::default())
                .unwrap(),
        }
    };
    (0..count).map(part).collect()
}

fn gif(parts: &[Part]) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend([WIDTH as u8, 0, HEIGHT as u8, 0, 0, 0, 0]);
    for part in parts {
        let table = 3 * (2usize << (part.file[10] & 7));
        let picture = 13 + table + 8;
        // Introducer, label and length; then the time and the transparent index.
        assert_eq!(part.file[picture - 8..picture - 5], [0x21, 0xF9, 4]);
        out.extend([0x21, 0xF9, 4, (part.dispose + 1) << 2 | 1, 5, 0]);
        out.extend(&part.file[picture - 2..picture]);
        out.push(0x2C);
        out.extend(part.place.iter().flat_map(|&v| [v as u8, 0]));
        out.push(0x80 | (part.file[10] & 7));
        out.extend(&part.file[13..13 + table]);
        out.extend(&part.file[picture + 10..part.file.len() - 1]);
    }
    out.push(0x3B);
    out
}

fn png(parts: &[Part]) -> Vec<u8> {
    let mut out = parts[0].file[..33].to_vec();
    png_chunk(&mut out, b"acTL", &[0, 0, 0, parts.len() as u8, 0, 0, 0, 0]);
    let mut sequence = 0u32;
    for (number, part) in parts.iter().enumerate() {
        // The same depth, colours and interlace.
        assert_eq!(part.file[24..29], parts[0].file[24..29]);
        let [x, y, width, height] = part.place;
        let mut control = Vec::new();
        for value in [sequence, width, height, x, y] {
            control.extend(value.to_be_bytes());
        }
        control.extend([0, 5, 0, 100, part.dispose, u8::from(part.over)]);
        png_chunk(&mut out, b"fcTL", &control);
        sequence += 1;
        let data = chunk(&part.file, b"IDAT");
        if number == 0 {
            png_chunk(&mut out, b"IDAT", data);
        } else {
            let data = [&sequence.to_be_bytes(), data].concat();
            png_chunk(&mut out, b"fdAT", &data);
            sequence += 1;
        }
    }
    png_chunk(&mut out, b"IEND", &[]);
    out
}

fn webp(parts: &[Part]) -> Vec<u8> {
    let three = |value: u32| value.to_le_bytes()[..3].to_vec();
    let mut out = b"WEBPVP8X\x0A\0\0\0\x12\0\0\0".to_vec();
    out.extend([three(WIDTH - 1), three(HEIGHT - 1)].concat());
    out.extend(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
    for part in parts {
        let data = chunk(&part.file, b"VP8L");
        let [x, y, width, height] = part.place;
        let mut frame = [x / 2, y / 2, width - 1, height - 1, 50]
            .map(three)
            .concat();
        frame.push(u8::from(!part.over) << 1 | part.dispose);
        frame.extend(b"VP8L");
        frame.extend((data.len() as u32).to_le_bytes());
        frame.extend(data);
        frame.resize(frame.len().next_multiple_of(2), 0);
        out.extend(b"ANMF");
        out.extend((frame.len() as u32).to_le_bytes());
        out.extend(frame);
    }
    [b"RIFF", (out.len() as u32).to_le_bytes().as_slice(), &out].concat()
}

/// Pictures anywhere, that stay, go or give back what was there, and that are drawn over
/// it or instead of it.
#[test]
fn frames_of_every_kind_decode_as_in_the_oracle() {
    let mut state = 2_463_534_242;
    for (format, build) in [
        (FormatId::Gif, gif as fn(&[Part]) -> Vec<u8>),
        (FormatId::Png, png),
        (FormatId::Webp, webp),
    ] {
        for round in 0..200 {
            let parts = parts(&mut state, format);
            let file = build(&parts);
            let image = decode(&file, format);
            let expected = oracle(&file, format);
            assert_eq!(expected.len(), parts.len(), "{format} {round}");
            assert_eq!(shown(&image), expected, "{format} {round}");
            // And as another format, which draws them its own way.
            for to in ANIMATED {
                let (converted, _) = convert(&file, format, to);
                assert_eq!(oracle(&converted, to), expected, "{format} {round} to {to}");
            }
        }
    }
}

/// Gives each chunk of a PNG the checksum it should have, up to the first that is cut.
fn seal(png: &mut [u8]) {
    let mut at = 8;
    while let Some(head) = png.get(at..at + 8) {
        let length = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let name: [u8; 4] = head[4..].try_into().unwrap();
        let Some(chunk) = png.get_mut(at..at.saturating_add(length).saturating_add(12)) else {
            return;
        };
        let mut sealed = Vec::new();
        png_chunk(&mut sealed, &name, &chunk[8..8 + length]);
        chunk.copy_from_slice(&sealed);
        at += sealed.len();
    }
}

#[test]
fn damaged_files_never_panic() {
    let mut state = 88_172_645;
    let files = [
        (FormatId::Gif, moving(FormatId::Gif)),
        (FormatId::Png, moving(FormatId::Png)),
        (FormatId::Webp, moving(FormatId::Webp)),
        (
            FormatId::Tiff,
            tiff(&[(9, 7, 2, 1), (5, 9, 2, 1), (8, 8, 1, 1), (3, 3, 0, 1)]),
        ),
    ];
    // What is large takes long here, and is no more likely to go wrong.
    let limits = Limits {
        max_pixels: 1 << 12,
        ..Limits::default()
    };
    let registry = primateria::registry();
    for (format, file) in files {
        // Every byte took 95 seconds, and passed.
        for at in (0..file.len()).step_by(7) {
            let mut damaged = file.clone();
            damaged[at] ^= 1 << random(&mut state, 8);
            if format == FormatId::Png {
                seal(&mut damaged);
            }
            for input in [&file[..at], &damaged] {
                let Ok(object) = registry.decode_from(input, format, &limits) else {
                    continue;
                };
                // What decodes can be written.
                let encoder = registry.encoder(format).unwrap();
                let written = encoder.encode(&object, &EncodeOptions::default()).unwrap();
                let again = decode(&written, format);
                assert_eq!(
                    again.sequence.is_some(),
                    object.as_image().unwrap().sequence.is_some()
                );
            }
        }
    }
}
