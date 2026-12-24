//! The fixtures are one font three times: `fixtures/build.py` makes the TTF and the WOFF, and
//! wawoff2, which is Google's encoder, the WOFF2.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Font, Limits, Object, Probe,
    Result, Value,
};
use primateria_format_font::{
    TtfDecoder, TtfEncoder, TtfProbe, Woff2Decoder, Woff2Encoder, Woff2Probe, WoffDecoder,
    WoffEncoder, WoffProbe,
};

const TTF: &[u8] = include_bytes!("fixtures/ttf-letters.ttf");
const WOFF: &[u8] = include_bytes!("fixtures/woff-letters.woff");
const WOFF2: &[u8] = include_bytes!("fixtures/woff2-letters.woff2");

fn decode_within(decoder: &dyn Decoder, input: &[u8], limits: &Limits) -> Result<Font> {
    match decoder.decode(input, &DecodeContext::new(limits))? {
        Object::Font(font) => Ok(font),
        _ => panic!("not a font"),
    }
}

fn decode(decoder: &dyn Decoder, input: &[u8]) -> Result<Font> {
    decode_within(decoder, input, &Limits::default())
}

fn encode(encoder: &dyn Encoder, font: &Font) -> Vec<u8> {
    let object = Object::Font(font.clone());
    encoder.encode(&object, &EncodeOptions::default()).unwrap()
}

/// The font without what may change: the signature and the checksum, and with the flag that
/// WOFF2 sets.
fn settled(mut font: Font) -> Font {
    font.tables.retain(|(tag, _)| tag != b"DSIG");
    let head = table_mut(&mut font, b"head");
    head[8..12].fill(0);
    head[16] |= 8;
    font
}

fn table_mut<'a>(font: &'a mut Font, name: &[u8; 4]) -> &'a mut Vec<u8> {
    let mut tables = font.tables.iter_mut();
    &mut tables.find(|(tag, _)| tag == name).unwrap().1
}

/// The sum of the 32-bit numbers of a file.
fn sum(bytes: &[u8]) -> u32 {
    let numbers = bytes.chunks(4).map(|chunk| {
        let mut number = [0; 4];
        number[..chunk.len()].copy_from_slice(chunk);
        u32::from_be_bytes(number)
    });
    numbers.fold(0, u32::wrapping_add)
}

#[test]
fn the_three_files_hold_the_same_font() {
    assert_eq!(TtfProbe.probe(TTF), Confidence::Certain);
    assert_eq!(WoffProbe.probe(WOFF), Confidence::Certain);
    assert_eq!(Woff2Probe.probe(WOFF2), Confidence::Certain);
    let font = decode(&TtfDecoder, TTF).unwrap();
    assert_eq!(font.flavor, [0, 1, 0, 0]);
    let tags: Vec<_> = font.tables.iter().map(|(tag, _)| tag).collect();
    let expected = [
        b"DSIG", b"OS/2", b"cmap", b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp", b"name",
        b"post",
    ];
    assert_eq!(tags, expected);
    assert!(decode(&WoffDecoder, WOFF).unwrap() == font);

    // wawoff2 used the transform of `hmtx`. It does not know the flag for contours that
    // overlap, which one glyph has.
    assert!(WOFF2[48..].contains(&0x43));
    let (mut other, mut font) = (
        settled(decode(&Woff2Decoder, WOFF2).unwrap()),
        settled(font),
    );
    let glyf = std::mem::take(table_mut(&mut font, b"glyf"));
    let other_glyf = std::mem::take(table_mut(&mut other, b"glyf"));
    assert!(other == font);
    assert_eq!(glyf.len(), other_glyf.len());
    let changes = glyf.iter().zip(&other_glyf).map(|(a, b)| a ^ b);
    let changes: Vec<u8> = changes.filter(|change| *change != 0).collect();
    assert_eq!(changes, [1 << 6]);
}

#[test]
fn every_file_written_reads_back() {
    let mut font = decode(&TtfDecoder, TTF).unwrap();
    let mut long = font.clone();
    let offsets: Vec<u8> = font
        .table(b"loca")
        .unwrap()
        .chunks_exact(2)
        .flat_map(|short| (2 * u32::from(short[0]) * 256 + 2 * u32::from(short[1])).to_be_bytes())
        .collect();
    *table_mut(&mut long, b"loca") = offsets;
    table_mut(&mut long, b"head")[51] = 1;
    // Glyphs of the long kind come back at multiples of four.
    let glyphs = long.table(b"glyf").unwrap().len();
    font.tables.push((*b"zzzz", vec![7; 300]));
    // CFF is not read, only carried.
    let cff = Font::new(
        *b"OTTO",
        vec![(*b"CFF ", vec![1, 0, 4, 1]), (*b"head", vec![0; 54])],
    );
    for font in [font, long, cff] {
        for (encoder, decoder) in [
            (&TtfEncoder as &dyn Encoder, &TtfDecoder as &dyn Decoder),
            (&WoffEncoder, &WoffDecoder),
            (&Woff2Encoder, &Woff2Decoder),
        ] {
            let file = encode(encoder, &font);
            let back = decode(decoder, &file).unwrap();
            assert_eq!(sum(&encode(&TtfEncoder, &back)), 0xb1b0_afba);
            assert!(back.table(b"DSIG").is_none());
            let (mut back, mut font) = (settled(back), settled(font.clone()));
            if back.table(b"loca").is_some_and(|loca| loca.len() > 40) {
                assert!((glyphs..glyphs + 40).contains(&back.table(b"glyf").unwrap().len()));
                for font in [&mut back, &mut font] {
                    font.tables
                        .retain(|(tag, _)| ![b"glyf", b"loca"].contains(&tag));
                }
            }
            assert!(back == font);
        }
    }
}

#[test]
fn glyphs_that_cannot_be_transformed_stay_as_they_are() {
    let font = decode(&TtfDecoder, TTF).unwrap();
    let mut short_table = font.clone();
    table_mut(&mut short_table, b"glyf").truncate(700);
    let mut no_contours = font.clone();
    // A glyph without contours that has a bounding box.
    let glyf = table_mut(&mut no_contours, b"glyf");
    glyf[..2].fill(0);
    for font in [short_table, no_contours] {
        let back = decode(&Woff2Decoder, &encode(&Woff2Encoder, &font)).unwrap();
        assert!(settled(back) == settled(font));
    }
}

#[test]
fn damaged_files_are_errors_or_fonts() {
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    for (file, decoder) in [
        (TTF, &TtfDecoder as &dyn Decoder),
        (WOFF, &WoffDecoder),
        (WOFF2, &Woff2Decoder),
    ] {
        for len in 0..file.len() {
            let result = decode_within(decoder, &file[..len], &limits);
            // The last bytes of the TTF and of the WOFF2 are padding.
            assert!(result.is_err() || file.len() - len < 4, "{len}");
        }
        for at in 0..file.len() {
            for change in [1, 0x80, 0xff] {
                let mut damaged = file.to_vec();
                damaged[at] ^= change;
                if let Ok(font) = decode_within(decoder, &damaged, &limits) {
                    encode(&TtfEncoder, &font);
                }
            }
        }
    }
}

#[test]
fn sizes_in_the_file_are_checked_against_the_limits() {
    let large = |decoder: &dyn Decoder, file: &[u8], at: usize| {
        let mut file = file.to_vec();
        file[at..at + 4].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff]);
        decode(decoder, &file).unwrap_err().to_string()
    };
    let limit = Error::LimitExceeded("font: size of the tables").to_string();
    // The size of the first table: past the end of the file, and before compression.
    assert_eq!(
        large(&TtfDecoder, TTF, 12 + 12),
        Error::Corrupt("font: truncated data").to_string()
    );
    assert_eq!(large(&WoffDecoder, WOFF, 44 + 12), limit);
    let limits = Limits {
        max_input_bytes: 1000,
        ..Limits::default()
    };
    assert_eq!(
        decode_within(&Woff2Decoder, WOFF2, &limits)
            .unwrap_err()
            .to_string(),
        limit
    );
    let input = Error::LimitExceeded("input bytes").to_string();
    assert_eq!(
        decode_within(&TtfDecoder, TTF, &limits)
            .unwrap_err()
            .to_string(),
        input
    );
}

#[test]
fn what_is_not_a_single_font() {
    let collection = b"ttcf\0\x01\0\0\0\0\0\x01\0\0\0\x10";
    assert_eq!(TtfProbe.probe(collection), Confidence::Certain);
    let unsupported = Error::UnsupportedFeature("font: collections").to_string();
    assert_eq!(
        decode(&TtfDecoder, collection).unwrap_err().to_string(),
        unsupported
    );
    let mut woff2 = WOFF2.to_vec();
    woff2[4..8].copy_from_slice(b"ttcf");
    assert_eq!(
        decode(&Woff2Decoder, &woff2).unwrap_err().to_string(),
        unsupported
    );
    for text in [
        b"true, or not".as_slice(),
        b"OTTO is a name",
        b"\0\x01\0\0Standard Jet DB",
    ] {
        assert_eq!(TtfProbe.probe(text), Confidence::No);
    }
    let mut twice = TTF.to_vec();
    twice.copy_within(12..16, 28);
    let error = Error::Corrupt("font: two tables with the same name").to_string();
    assert_eq!(decode(&TtfDecoder, &twice).unwrap_err().to_string(), error);
    let encoded = Woff2Encoder.encode(&Object::Data(Value::Null), &EncodeOptions::default());
    assert!(matches!(encoded, Err(Error::ClassMismatch { .. })));
}
