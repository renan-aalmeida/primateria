//! Text tags through the registry. `fixtures/tags.*` are 50 ms of a tone with the
//! same tags, as `tags.sh` makes them.

use primateria::{registry, FormatId, Limits, Object};

/// The tags of an audio file, sorted.
fn tags(bytes: &[u8], format: FormatId) -> Vec<(String, String)> {
    let object = registry().decode_from(bytes, format, &Limits::default());
    let Ok(Object::Audio(audio)) = object else {
        panic!("{format}: {object:?}");
    };
    let mut tags = audio.meta.tags;
    tags.sort();
    tags
}

const SOURCES: [(&str, FormatId); 7] = [
    ("flac", FormatId::Flac),
    ("ogg", FormatId::Vorbis),
    ("opus", FormatId::Opus),
    ("mp3", FormatId::Mp3),
    ("m4a", FormatId::M4a),
    ("wav", FormatId::Wav),
    ("aiff", FormatId::Aiff),
];

/// Every tag of the fixtures. WAV has no place for the last two.
const TAGS: [(&str, &str); 9] = [
    ("ALBUM", "Disco"),
    ("ARTIST", "Ana & Bia"),
    ("COMMENT", "feito para o teste"),
    ("DATE", "2004"),
    ("GENRE", "Rock"),
    ("TITLE", "Canção nº 1"),
    ("TRACKNUMBER", "3/12"),
    ("ALBUMARTIST", "Vários"),
    ("COMPOSER", "Clara"),
];

fn expected(is_wav: bool) -> Vec<(String, String)> {
    let kept = &TAGS[..if is_wav { 7 } else { 9 }];
    let owned = |&(name, value): &(&str, &str)| (name.to_string(), value.to_string());
    let mut tags: Vec<_> = kept.iter().map(owned).collect();
    tags.sort();
    tags
}

#[test]
fn every_audio_conversion_keeps_the_tags() {
    for (extension, from) in SOURCES {
        let path = format!(
            "{}/tests/fixtures/tags.{extension}",
            env!("CARGO_MANIFEST_DIR")
        );
        let input = std::fs::read(path).unwrap();
        let is_wav = from == FormatId::Wav;
        assert_eq!(tags(&input, from), expected(is_wav), "{extension}");
        for to in [
            FormatId::Flac,
            FormatId::Mp3,
            FormatId::M4a,
            FormatId::Wav,
            FormatId::Aiff,
        ] {
            let output = registry()
                .convert_from(&input, from, to, &Limits::default(), &Default::default())
                .unwrap();
            let is_wav = is_wav || to == FormatId::Wav;
            assert_eq!(tags(&output, to), expected(is_wav), "{extension} to {to}");
        }
    }
}
