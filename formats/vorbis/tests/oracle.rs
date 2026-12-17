//! Tests against ffmpeg 6.0 + libvorbis as the oracle, through committed
//! files: each `vorbis-<name>.ogg` was encoded by libvorbis through ffmpeg
//! (two are crafted from one of them, CRCs refreshed), and
//! `vorbis-<name>.ogg.raw` is ffmpeg's decode of it,
//! `ffmpeg -i x.ogg -f s16le -acodec pcm_s16le x.ogg.raw`. The commands are
//! in `formats/vorbis/fixtures.sh`; tests never run ffmpeg.

use primateria_core::{
    AudioBuffer, Confidence, DecodeContext, Decoder, Error, Limits, Probe, Result, Samples,
};
use primateria_format_vorbis::{VorbisDecoder, VorbisProbe};

/// (fixture, channels, sample rate). SNR against ffmpeg's s16 decode, as
/// `10 log10(sum ref^2 / sum (ref - ours)^2)`, measured when written; the
/// largest difference is 1 LSB in every fixture:
///
/// | fixture                 | SNR (dB) |
/// |-------------------------|----------|
/// | vorbis-stereo44-q3      | 107.0    |
/// | vorbis-mono8-qm1        | 110.2    |
/// | vorbis-stereo48-q10     | 111.4    |
/// | vorbis-5.1              | 108.7    |
/// | vorbis-transient        | 107.3    |
/// | vorbis-short            | 103.7    |
/// | vorbis-start-granule    | 110.2    |
/// | vorbis-no-eos           | 110.2    |
const FIXTURES: [(&str, u16, u32); 8] = [
    ("vorbis-stereo44-q3.ogg", 2, 44_100),
    ("vorbis-mono8-qm1.ogg", 1, 8_000),
    ("vorbis-stereo48-q10.ogg", 2, 48_000),
    ("vorbis-5.1.ogg", 6, 44_100),
    ("vorbis-transient.ogg", 1, 44_100),
    ("vorbis-short.ogg", 1, 44_100),
    ("vorbis-start-granule.ogg", 1, 8_000),
    ("vorbis-no-eos.ogg", 1, 8_000),
];
const OTHER_OGG: [&str; 3] = [
    "vorbis-probe-opus.ogg",
    "vorbis-probe-flac.ogg",
    "vorbis-probe-theora.ogg",
];
const MIN_SNR_DB: f64 = 80.0;

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn reference(name: &str) -> Vec<i16> {
    fixture(&format!("{name}.raw"))
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<AudioBuffer> {
    let object = VorbisDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_audio().expect("audio object").buffer.clone())
}

fn decode(bytes: &[u8]) -> Result<AudioBuffer> {
    decode_with(bytes, &Limits::default())
}

fn samples(buffer: &AudioBuffer) -> &[i16] {
    match &buffer.samples {
        Samples::I16(s) => s,
        other => panic!("not I16: {} bits", other.bits()),
    }
}

fn snr(reference: &[i16], ours: &[i16]) -> f64 {
    let signal: f64 = reference.iter().map(|&r| f64::from(r).powi(2)).sum();
    let noise: f64 = reference
        .iter()
        .zip(ours)
        .map(|(&r, &o)| (f64::from(r) - f64::from(o)).powi(2))
        .sum();
    10.0 * (signal / noise).log10()
}

/// The Ogg CRC-32 (polynomial 0x04C11DB7, MSB first, no reflection or xor).
fn ogg_crc(data: &[u8]) -> u32 {
    data.iter().fold(0u32, |mut crc, &byte| {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// (start, length) of each page of a well-formed file.
fn pages(file: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < file.len() {
        let segments = usize::from(file[at + 26]);
        let body: usize = file[at + 27..at + 27 + segments]
            .iter()
            .map(|&l| usize::from(l))
            .sum();
        out.push((at, 27 + segments + body));
        at += 27 + segments + body;
    }
    out
}

fn refresh_crc(page: &mut [u8]) {
    page[22..26].fill(0);
    let crc = ogg_crc(page);
    page[22..26].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn decodes_every_fixture_like_ffmpeg() {
    for (name, channels, rate) in FIXTURES {
        let reference = reference(name);
        let buffer = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(buffer.channels, channels, "{name}");
        assert_eq!(buffer.sample_rate, rate, "{name}");
        let ours = samples(&buffer);
        assert_eq!(ours.len(), reference.len(), "{name}: sample count");
        let snr = snr(&reference, ours);
        let worst = reference
            .iter()
            .zip(ours)
            .map(|(&r, &o)| (i32::from(r) - i32::from(o)).abs())
            .max();
        eprintln!("{name}: SNR {snr:.1} dB, largest difference {worst:?}");
        assert!(snr >= MIN_SNR_DB, "{name}: SNR {snr:.1} dB");
    }
}

#[test]
fn trims_like_ffmpeg() {
    let frames = |name| decode(&fixture(name)).unwrap().frames();
    // 0.5 s at 8 kHz: the EOS granule trims the padding of the last packet.
    assert_eq!(frames("vorbis-mono8-qm1.ogg"), 4_000);
    // ffmpeg does no start trim for a first granule below the packets' output.
    assert_eq!(frames("vorbis-start-granule.ogg"), 4_000);
    // No EOS flag, no end trim.
    assert_eq!(frames("vorbis-no-eos.ogg"), 4_096);
    // All audio in one EOS page: ffmpeg drops the first packet's nominal 128
    // samples from the end too, so 5292 input samples give 5164.
    assert_eq!(frames("vorbis-5.1.ogg"), 5_164);
    // 150 samples, but the trim exceeds the last packet: nothing is trimmed.
    assert_eq!(frames("vorbis-short.ogg"), 704);
}

#[test]
fn probe_is_certain_on_vorbis_only() {
    for (name, ..) in FIXTURES {
        assert_eq!(
            VorbisProbe.probe(&fixture(name)),
            Confidence::Certain,
            "{name}"
        );
        let raw = fixture(&format!("{name}.raw"));
        assert_eq!(VorbisProbe.probe(&raw), Confidence::No, "{name}.raw");
    }
    for name in OTHER_OGG {
        assert_eq!(VorbisProbe.probe(&fixture(name)), Confidence::No, "{name}");
    }
    assert_eq!(VorbisProbe.probe(b""), Confidence::No);
    assert_eq!(VorbisProbe.probe(b"fLaC\0\0\0\x22"), Confidence::No);
}

#[test]
fn other_ogg_codecs_are_not_vorbis() {
    for name in OTHER_OGG {
        assert!(
            matches!(
                decode(&fixture(name)),
                Err(Error::Corrupt("vorbis: not a Vorbis stream"))
            ),
            "{name}"
        );
    }
}

#[test]
fn a_page_crc_mismatch_is_corrupt() {
    for (name, ..) in FIXTURES {
        let mut file = fixture(name);
        let (start, len) = *pages(&file).last().unwrap();
        file[start + len - 1] ^= 0x01;
        assert!(
            matches!(
                decode(&file),
                Err(Error::Corrupt("vorbis: Ogg page CRC mismatch"))
            ),
            "{name}"
        );
    }
}

#[test]
fn chained_streams_are_unsupported() {
    let short = fixture("vorbis-short.ogg");
    let mut chained = short.clone();
    chained.extend_from_slice(&short);
    assert!(matches!(
        decode(&chained),
        Err(Error::UnsupportedFeature("vorbis: chained Ogg streams"))
    ));
}

#[test]
fn pages_of_other_streams_are_skipped() {
    let vorbis = fixture("vorbis-stereo44-q3.ogg");
    let other = fixture("vorbis-probe-opus.ogg");
    let mut other_pages: Vec<Vec<u8>> = pages(&other)
        .into_iter()
        .map(|(start, len)| {
            let mut page = other[start..start + len].to_vec();
            page[14..18].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
            refresh_crc(&mut page);
            page
        })
        .collect();
    // The other stream's BOS goes right after ours, as RFC 3533 groups them;
    // its remaining pages interleave with our data pages.
    let mut muxed = Vec::new();
    for (i, (start, len)) in pages(&vorbis).into_iter().enumerate() {
        muxed.extend_from_slice(&vorbis[start..start + len]);
        if i == 0 || (i > 1 && !other_pages.is_empty()) {
            muxed.extend(other_pages.remove(0));
        }
    }
    assert_eq!(decode(&muxed).unwrap(), decode(&vorbis).unwrap());
}

#[test]
fn every_prefix_of_the_short_fixture_fails_cleanly() {
    let file = fixture("vorbis-short.ogg");
    let full = decode(&file).unwrap();
    let boundaries: Vec<usize> = pages(&file)
        .iter()
        .map(|&(start, len)| start + len)
        .collect();
    for len in 0..file.len() {
        match decode(&file[..len]) {
            // A cut after the setup header's page is a valid, shorter stream.
            Ok(buffer) => {
                assert!(boundaries.contains(&len), "prefix {len} decoded");
                assert!(buffer.frames() <= full.frames(), "prefix {len}");
            }
            Err(err) => assert!(matches!(err, Error::Corrupt(_)), "prefix {len}: {err}"),
        }
    }
}

#[test]
fn single_byte_flips_never_panic() {
    // 256 flips per fixture, spread over the file. The page's CRC is
    // refreshed, so a flip in a page body reaches the Vorbis layer instead
    // of stopping at the CRC check. One thread per fixture keeps the debug
    // run short.
    std::thread::scope(|scope| {
        for (name, ..) in FIXTURES {
            scope.spawn(move || {
                let file = fixture(name);
                let layout = pages(&file);
                for k in 0..256 {
                    let at = k * file.len() / 256;
                    let mut flipped = file.clone();
                    flipped[at] ^= [0x01, 0x10, 0x80, 0xFF][k % 4];
                    let &(start, len) = layout
                        .iter()
                        .find(|&&(start, len)| at < start + len)
                        .unwrap();
                    if at >= start + 27 {
                        refresh_crc(&mut flipped[start..start + len]);
                    }
                    if let Ok(buffer) = decode(&flipped) {
                        assert_eq!(samples(&buffer).len() % usize::from(buffer.channels), 0);
                    }
                }
            });
        }
    });
}

#[test]
fn audio_sample_limit_is_checked_before_decoding() {
    let file = fixture("vorbis-stereo44-q3.ogg");
    let samples = 8_820 * 2;
    let limits = |max_audio_samples| Limits {
        max_audio_samples,
        ..Limits::default()
    };
    assert!(decode_with(&file, &limits(samples)).is_ok());
    for max in [samples - 1, 1, 0] {
        assert!(matches!(
            decode_with(&file, &limits(max)),
            Err(Error::LimitExceeded("audio samples"))
        ));
    }
    let small_input = Limits {
        max_input_bytes: file.len() - 1,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&file, &small_input),
        Err(Error::LimitExceeded(_))
    ));
}
