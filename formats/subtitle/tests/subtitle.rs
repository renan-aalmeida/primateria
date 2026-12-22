//! `srt-crlf.srt` is a hand-written SubRip file with Windows line breaks;
//! `vtt-ffmpeg.vtt` is ffmpeg 7's WebVTT of it (hours left out when zero);
//! `vtt-features.vtt` has a header, a `STYLE` block, a `NOTE`, cue
//! identifiers, settings and a character reference. ffmpeg's SRT of our
//! WebVTT, and of `vtt-features.vtt` without its header and style, matched
//! ours when this crate was written. `ass-ffmpeg.ass` is ffmpeg 6's ASS of
//! the SRT file, and `ass-aegisub.ass` is hand-written as Aegisub saves one.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe, Value,
};
use primateria_format_subtitle::{
    AssDecoder, AssEncoder, AssProbe, SrtDecoder, SrtEncoder, SrtProbe, VttDecoder, VttEncoder,
    VttProbe,
};

const SRT: &[u8] = include_bytes!("fixtures/srt-crlf.srt");
const VTT_FFMPEG: &[u8] = include_bytes!("fixtures/vtt-ffmpeg.vtt");
const VTT_FEATURES: &[u8] = include_bytes!("fixtures/vtt-features.vtt");
const ASS_FFMPEG: &[u8] = include_bytes!("fixtures/ass-ffmpeg.ass");
const ASS_AEGISUB: &[u8] = include_bytes!("fixtures/ass-aegisub.ass");

fn decode(decoder: &dyn Decoder, input: &[u8]) -> Result<Value<'static>, Error> {
    match decoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Data(value) => Ok(value.into_owned()),
        other => panic!("{other:?}"),
    }
}

fn encode(encoder: &dyn Encoder, value: Value<'static>) -> Result<Vec<u8>, Error> {
    encoder.encode(&Object::Data(value), &EncodeOptions::default())
}

fn cue(fields: &[(&str, &str)]) -> Value<'static> {
    Value::Map(
        fields
            .iter()
            .map(|(k, v)| {
                (
                    (*k).to_owned().into(),
                    Value::String((*v).to_owned().into()),
                )
            })
            .collect(),
    )
}

fn cues() -> Value<'static> {
    Value::Array(vec![
        cue(&[
            ("start", "00:00:01.000"),
            ("end", "00:00:03.500"),
            ("text", "Olá, <i>mundo</i>!\nSegunda linha"),
        ]),
        cue(&[
            ("start", "00:00:04.000"),
            ("end", "00:00:06.250"),
            ("text", "Café & pão"),
        ]),
        cue(&[
            ("start", "01:02:03.004"),
            ("end", "01:02:05.000"),
            ("text", "- Fala um\n- Fala dois"),
        ]),
    ])
}

#[test]
fn srt_and_ffmpegs_webvtt_of_it_read_the_same() {
    assert_eq!(decode(&SrtDecoder, SRT).unwrap(), cues());
    assert_eq!(decode(&VttDecoder, VTT_FFMPEG).unwrap(), cues());
}

#[test]
fn ffmpegs_ass_reads_as_the_srt_but_for_hundredths() {
    let text = std::str::from_utf8(SRT).unwrap();
    let rounded = decode(&SrtDecoder, text.replace("03,004", "03,000").as_bytes());
    assert_eq!(decode(&AssDecoder, ASS_FFMPEG).unwrap(), rounded.unwrap());
}

#[test]
fn ass_from_aegisub_becomes_srt_and_webvtt() {
    assert_eq!(AssProbe.probe(ASS_AEGISUB), Confidence::Certain);
    let value = decode(&AssDecoder, ASS_AEGISUB).unwrap();
    let srt = encode(&SrtEncoder, value.clone()).unwrap();
    assert_eq!(
        String::from_utf8(srt).unwrap(),
        "1\n00:00:01,000 --> 00:00:03,500\nQuer café,\nchá ou\u{a0}água?\n\n\
         2\n00:00:01,000 --> 00:00:03,500\n{\\an8}PADARIA\n\n\
         3\n00:00:04,100 --> 00:00:06,000\n<i>Não</i>, obrigada.\n<b><i>Nunca</i></b>!\n\n"
    );
    let vtt = String::from_utf8(encode(&VttEncoder, value.clone()).unwrap()).unwrap();
    assert!(vtt.contains("\n<v Ana>Quer café,\n"), "{vtt}");
    // The speaker comes back from the voice tag.
    let from_vtt = encode(&AssEncoder, decode(&VttDecoder, vtt.as_bytes()).unwrap()).unwrap();
    assert_eq!(decode(&AssDecoder, &from_vtt).unwrap(), value);
}

#[test]
fn windows_1252_srt_reads_as_utf8_does() {
    let text = std::str::from_utf8(SRT).unwrap();
    let ansi: Vec<u8> = text
        .chars()
        .map(|c| u8::try_from(u32::from(c)).expect("Latin-1 sample"))
        .collect();
    assert_eq!(decode(&SrtDecoder, &ansi).unwrap(), cues());
}

#[test]
fn webvtt_ids_settings_and_references() {
    let features = Value::Array(vec![
        cue(&[
            ("id", "intro"),
            ("start", "00:00:01.000"),
            ("end", "00:00:03.500"),
            ("settings", "align:start position:10%"),
            ("text", "Primeira & <b>negrito</b>"),
        ]),
        cue(&[
            ("id", ""),
            ("start", "00:00:04.000"),
            ("end", "00:00:06.000"),
            ("settings", ""),
            ("text", "Segunda\nlinha dois"),
        ]),
        cue(&[
            ("id", "fim"),
            ("start", "01:00:00.000"),
            ("end", "01:00:01.000"),
            ("settings", "line:0"),
            ("text", "Última"),
        ]),
    ]);
    assert_eq!(decode(&VttDecoder, VTT_FEATURES).unwrap(), features);
    let vtt = encode(&VttEncoder, features.clone()).unwrap();
    assert!(String::from_utf8_lossy(&vtt).contains("Primeira &amp; <b>negrito</b>"));
    assert_eq!(decode(&VttDecoder, &vtt).unwrap(), features);
    // SRT has no ids or settings: they are dropped, the cues kept.
    let srt = encode(&SrtEncoder, features).unwrap();
    assert!(srt.starts_with(b"1\n00:00:01,000 --> 00:00:03,500\nPrimeira & <b>negrito</b>\n\n2\n"));
}

#[test]
fn round_trips() {
    let srt = encode(&SrtEncoder, cues()).unwrap();
    assert_eq!(decode(&SrtDecoder, &srt).unwrap(), cues());
    let vtt = encode(&VttEncoder, cues()).unwrap();
    assert_eq!(decode(&VttDecoder, &vtt).unwrap(), cues());
    let empty = Value::Array(vec![cue(&[
        ("start", "00:01.000"),
        ("end", "00:02.000"),
        ("text", ""),
    ])]);
    let back = decode(&SrtDecoder, &encode(&SrtEncoder, empty).unwrap()).unwrap();
    assert_eq!(
        back,
        Value::Array(vec![cue(&[
            ("start", "00:00:01.000"),
            ("end", "00:00:02.000"),
            ("text", "")
        ])])
    );
}

#[test]
fn refusals() {
    let lose = |encoder: &dyn Encoder, value: Value<'static>| {
        matches!(encode(encoder, value), Err(Error::WouldLoseData(_)))
    };
    for encoder in [&SrtEncoder as &dyn Encoder, &VttEncoder] {
        assert!(lose(encoder, Value::Map(Vec::new())));
        assert!(lose(
            encoder,
            Value::Array(vec![cue(&[("start", "00:00:01.000"), ("text", "x")])])
        ));
        assert!(lose(
            encoder,
            Value::Array(vec![cue(&[
                ("start", "1s"),
                ("end", "00:00:02.000"),
                ("text", "x")
            ])])
        ));
        let blank = cue(&[
            ("start", "00:00:01.000"),
            ("end", "00:00:02.000"),
            ("text", "a\n\nb"),
        ]);
        assert!(lose(encoder, Value::Array(vec![blank])));
        let extra = cue(&[
            ("start", "00:00:01.000"),
            ("end", "00:00:02.000"),
            ("text", "x"),
            ("who", "Ana"),
        ]);
        assert!(lose(encoder, Value::Array(vec![extra])));
    }
    let arrow = cue(&[
        ("start", "00:00:01.000"),
        ("end", "00:00:02.000"),
        ("text", "a --> b"),
    ]);
    assert!(lose(&VttEncoder, Value::Array(vec![arrow])));
    let corrupt = |decoder: &dyn Decoder, input: &[u8]| {
        matches!(decode(decoder, input), Err(Error::Corrupt(_)))
    };
    assert!(corrupt(&SrtDecoder, b"1\nnot a time\ntext\n"));
    assert!(corrupt(
        &SrtDecoder,
        b"1\n00:00:01,000 --> 00:00:02,000\na\n\nstray line\n"
    ));
    assert!(corrupt(&VttDecoder, b"00:01.000 --> 00:02.000\nx\n"));
    assert!(corrupt(
        &VttDecoder,
        b"WEBVTT\n\n00:01.000 --> 00:02.000\n\xff\n"
    ));
    assert!(corrupt(&VttDecoder, b"WEBVTT\n\nid only\n"));
}

#[test]
fn probes() {
    assert_eq!(SrtProbe.probe(SRT), Confidence::Certain);
    assert_eq!(VttProbe.probe(SRT), Confidence::No);
    for vtt in [VTT_FFMPEG, VTT_FEATURES] {
        assert_eq!(VttProbe.probe(vtt), Confidence::Certain);
        assert_eq!(SrtProbe.probe(vtt), Confidence::No);
    }
    assert_eq!(VttProbe.probe(b"WEBVTTX"), Confidence::No);
    assert_eq!(SrtProbe.probe(b"1\nplain text\n"), Confidence::No);
}
