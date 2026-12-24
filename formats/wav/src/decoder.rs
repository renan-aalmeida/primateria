//! WAV decoder: walk the RIFF chunks to `fmt ` and `data`, then read the PCM.

use primateria_core::{
    g711, Audio, AudioBuffer, DecodeContext, Decoder, Error, Object, Result, Samples,
};

use crate::{adpcm, info, EXTENSIBLE, FLOAT, GUID_TAIL, PCM};

/// Decodes PCM 8/16/24/32 into `U8`/`I16`/`I24`/`I32` and IEEE float 32 into
/// `F32`, from plain or `WAVE_FORMAT_EXTENSIBLE` headers. A-law, μ-law,
/// Microsoft ADPCM and 4-bit IMA ADPCM decode into `I16`. Integer depths that
/// are not whole bytes keep their container: WAV left-justifies them, as it
/// does when the extensible valid-bits field is below the container.
///
/// The tags are those of the `LIST` chunk of type `INFO`, or else of an `id3 `
/// chunk. Other chunks are skipped, with their pad byte. The RIFF size, `block_align`, the channel mask and anything after `data` are
/// ignored. A `data` size of `0` or `0xFFFFFFFF` means "to the end of the
/// file", as in ffmpeg's demuxer: ffmpeg writes `0xFFFFFFFF` when its output
/// is not seekable, and other streaming writers leave `0`. Any other size
/// past the end of the file is corrupt. A partial frame at the end is dropped.
///
/// Errors: `check_input_len`, and `check_audio_samples` before allocating;
/// `AudioBuffer::new`'s (zero rate or channels); `Corrupt` with `"wav: not a
/// RIFF WAVE file"`, `"wav: truncated chunk"`, `"wav: no data chunk"`, `"wav:
/// data chunk before fmt chunk"`, `"wav: data chunk overruns file"`, `"wav:
/// fmt chunk too short"`, `"wav: zero bits per sample"`, `"wav: float bits
/// not 32 or 64"`, `"wav: G.711 bits not 8"` or the ADPCM ones (`"wav: ADPCM
/// block smaller than its header"`, `"wav: ADPCM predictor index out of
/// range"`, `"wav: ADPCM step index out of range"`); `UnsupportedFeature` with
/// `"wav: RF64/BW64"`, `"wav: 64-bit float"`, `"wav: PCM deeper than 32
/// bits"`, `"wav: ADPCM other than 4 bits"` or `"wav: codec other than PCM,
/// float, G.711 or ADPCM"`.
#[derive(Debug, Default, Clone, Copy)]
pub struct WavDecoder;

impl Decoder for WavDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if matches!(input.get(..4), Some(b"RF64" | b"BW64")) {
            return Err(Error::UnsupportedFeature("wav: RF64/BW64"));
        }
        if !input.starts_with(b"RIFF") || input.get(8..12) != Some(b"WAVE") {
            return Err(Error::Corrupt("wav: not a RIFF WAVE file"));
        }
        let mut format = None;
        let mut at = 12;
        let (format, data) = loop {
            let header = input
                .get(at..at + 8)
                .ok_or(Error::Corrupt("wav: no data chunk"))?;
            let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            let rest = &input[at + 8..];
            if &header[..4] == b"data" {
                let format = format.ok_or(Error::Corrupt("wav: data chunk before fmt chunk"))?;
                if size == 0 || size == u32::MAX {
                    break (format, rest);
                }
                let data = rest
                    .get(..size as usize)
                    .ok_or(Error::Corrupt("wav: data chunk overruns file"))?;
                break (format, data);
            }
            let body = rest
                .get(..size as usize)
                .ok_or(Error::Corrupt("wav: truncated chunk"))?;
            if &header[..4] == b"fmt " {
                format = Some(parse_fmt(body)?);
            }
            at += 8 + body.len() + (body.len() & 1);
        };

        let Format {
            channels,
            sample_rate,
            codec,
        } = format;
        let per_frame = usize::from(channels);
        let samples = match codec {
            Codec::Pcm { bytes, float } => {
                // Zero channels leave no frames; AudioBuffer::new then names the error.
                let frames = data.len().checked_div(per_frame * bytes).unwrap_or(0);
                let count = frames * per_frame;
                limits.check_audio_samples(count as u64)?;
                pcm(&data[..count * bytes], bytes, float)
            }
            Codec::Alaw | Codec::Mulaw => {
                let expand = if matches!(codec, Codec::Alaw) {
                    g711::alaw_to_i16
                } else {
                    g711::mulaw_to_i16
                };
                let count = data.len().checked_div(per_frame).unwrap_or(0) * per_frame;
                limits.check_audio_samples(count as u64)?;
                Samples::I16(data[..count].iter().map(|&b| expand(b)).collect())
            }
            _ if per_frame == 0 => Samples::I16(Vec::new()),
            // ADPCM yields at most two samples a byte: check that bound first.
            Codec::MsAdpcm {
                block_align,
                coefficients,
            } => {
                limits.check_audio_samples(data.len() as u64 * 2)?;
                Samples::I16(adpcm::ms(data, per_frame, block_align, &coefficients)?)
            }
            Codec::ImaAdpcm { block_align } => {
                limits.check_audio_samples(data.len() as u64 * 2)?;
                Samples::I16(adpcm::ima(data, per_frame, block_align)?)
            }
        };
        let buffer = AudioBuffer::new(sample_rate, channels, samples)?;
        let mut audio = Audio::new(buffer);
        audio.meta.tags = info::read(input);
        Ok(Object::Audio(audio))
    }
}

fn pcm(data: &[u8], bytes: usize, float: bool) -> Samples {
    match (bytes, float) {
        (1, _) => Samples::U8(data.to_vec()),
        (2, _) => Samples::I16(
            data.chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect(),
        ),
        (3, _) => Samples::I24(
            data.chunks_exact(3)
                .map(|b| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8)
                .collect(),
        ),
        (_, false) => Samples::I32(
            data.chunks_exact(4)
                .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
        ),
        (_, true) => Samples::F32(
            data.chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
        ),
    }
}

#[derive(Debug, Clone)]
struct Format {
    channels: u16,
    sample_rate: u32,
    codec: Codec,
}

#[derive(Debug, Clone)]
enum Codec {
    /// `bytes` is the container size of a sample, 1..=4.
    Pcm {
        bytes: usize,
        float: bool,
    },
    Alaw,
    Mulaw,
    MsAdpcm {
        block_align: usize,
        coefficients: Vec<(i32, i32)>,
    },
    ImaAdpcm {
        block_align: usize,
    },
}

/// The `fmt ` chunk body, with an extensible header resolved to its
/// subformat's tag.
fn parse_fmt(body: &[u8]) -> Result<Format> {
    if body.len() < 16 {
        return Err(Error::Corrupt("wav: fmt chunk too short"));
    }
    let le16 = |at: usize| u16::from_le_bytes([body[at], body[at + 1]]);
    let mut tag = le16(0);
    if tag == EXTENSIBLE {
        let guid = body
            .get(24..40)
            .ok_or(Error::Corrupt("wav: fmt chunk too short"))?;
        let sub = u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]);
        // Tag 0 is WAVE_FORMAT_UNKNOWN: any GUID that does not wrap a tag.
        tag = match u16::try_from(sub) {
            Ok(sub) if guid[4..] == GUID_TAIL => sub,
            _ => 0,
        };
    }
    let bits = le16(14);
    let block_align = usize::from(le16(12));
    let codec = match tag {
        PCM if bits == 0 => return Err(Error::Corrupt("wav: zero bits per sample")),
        PCM if bits <= 32 => Codec::Pcm {
            bytes: usize::from(bits).div_ceil(8),
            float: false,
        },
        PCM => return Err(Error::UnsupportedFeature("wav: PCM deeper than 32 bits")),
        FLOAT if bits == 32 => Codec::Pcm {
            bytes: 4,
            float: true,
        },
        FLOAT if bits == 64 => return Err(Error::UnsupportedFeature("wav: 64-bit float")),
        FLOAT => return Err(Error::Corrupt("wav: float bits not 32 or 64")),
        ALAW | MULAW if bits != 8 => return Err(Error::Corrupt("wav: G.711 bits not 8")),
        ALAW => Codec::Alaw,
        MULAW => Codec::Mulaw,
        MS_ADPCM | IMA_ADPCM if bits != 4 => {
            return Err(Error::UnsupportedFeature("wav: ADPCM other than 4 bits"))
        }
        MS_ADPCM => Codec::MsAdpcm {
            block_align,
            coefficients: ms_coefficients(body),
        },
        IMA_ADPCM => Codec::ImaAdpcm { block_align },
        _ => {
            return Err(Error::UnsupportedFeature(
                "wav: codec other than PCM, float, G.711 or ADPCM",
            ))
        }
    };
    Ok(Format {
        channels: le16(2),
        sample_rate: u32::from_le_bytes([body[4], body[5], body[6], body[7]]),
        codec,
    })
}

const ALAW: u16 = 6;
const MULAW: u16 = 7;
const MS_ADPCM: u16 = 2;
const IMA_ADPCM: u16 = 0x11;

/// The coefficient table after `wSamplesPerBlock`, or the standard seven
/// pairs when the extra bytes stop short of it.
fn ms_coefficients(body: &[u8]) -> Vec<(i32, i32)> {
    let count = body
        .get(20..22)
        .map_or(0, |n| usize::from(u16::from_le_bytes([n[0], n[1]])));
    let table = body.get(22..22 + 4 * count).unwrap_or_default();
    if table.is_empty() {
        return adpcm::MS_COEFFICIENTS.to_vec();
    }
    table
        .chunks_exact(4)
        .map(|c| {
            (
                i32::from(i16::from_le_bytes([c[0], c[1]])),
                i32::from(i16::from_le_bytes([c[2], c[3]])),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::Limits;

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn fmt(tag: u16, channels: u16, bits: u16) -> Vec<u8> {
        let align = channels * bits.div_ceil(8);
        let mut body = tag.to_le_bytes().to_vec();
        body.extend_from_slice(&channels.to_le_bytes());
        body.extend_from_slice(&8000u32.to_le_bytes());
        body.extend_from_slice(&(8000 * u32::from(align)).to_le_bytes());
        body.extend_from_slice(&align.to_le_bytes());
        body.extend_from_slice(&bits.to_le_bytes());
        chunk(b"fmt ", &body)
    }

    /// A `fmt ` chunk with an explicit block alignment, as ADPCM needs.
    fn fmt_align(tag: u16, channels: u16, bits: u16, align: u16) -> Vec<u8> {
        let mut out = fmt(tag, channels, bits);
        out[8 + 12..8 + 14].copy_from_slice(&align.to_le_bytes());
        out
    }

    fn extensible(sub: u16, tail: [u8; 12], bits: u16, valid: u16) -> Vec<u8> {
        let mut body = fmt(EXTENSIBLE, 1, bits)[8..].to_vec();
        body.extend_from_slice(&22u16.to_le_bytes());
        body.extend_from_slice(&valid.to_le_bytes());
        body.extend_from_slice(&4u32.to_le_bytes());
        body.extend_from_slice(&u32::from(sub).to_le_bytes());
        body.extend_from_slice(&tail);
        chunk(b"fmt ", &body)
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body = chunks.concat();
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(&body);
        out
    }

    fn decode_with(input: &[u8], limits: &Limits) -> Result<AudioBuffer> {
        let object = WavDecoder.decode(input, &DecodeContext::new(limits))?;
        Ok(object.as_audio().expect("audio object").buffer.clone())
    }

    fn decode(input: &[u8]) -> Result<AudioBuffer> {
        decode_with(input, &Limits::default())
    }

    #[test]
    fn each_depth_gives_its_variant() {
        let data = [
            0x01, 0x80, 0xFF, 0x7F, 0x00, 0x00, 0x00, 0x80, 0xFE, 0xFF, 0x7F, 0x00,
        ];
        let samples = |tag, bits| {
            let wav = riff(&[fmt(tag, 1, bits), chunk(b"data", &data)]);
            decode(&wav).unwrap().samples
        };
        assert_eq!(samples(PCM, 8), Samples::U8(data.to_vec()));
        assert_eq!(
            samples(PCM, 16),
            Samples::I16(vec![-32767, 32767, 0, -32768, -2, 127])
        );
        assert_eq!(
            samples(PCM, 24),
            Samples::I24(vec![-32767, 127, -98304, 32767])
        );
        assert_eq!(
            samples(PCM, 32),
            Samples::I32(vec![0x7FFF_8001, i32::MIN, 0x007F_FFFE])
        );
        let floats = [1.5f32, -0.25, f32::MIN_POSITIVE];
        let wav = riff(&[
            fmt(FLOAT, 1, 32),
            chunk(b"data", &floats.map(f32::to_le_bytes).concat()),
        ]);
        assert_eq!(decode(&wav).unwrap().samples, Samples::F32(floats.to_vec()));
    }

    #[test]
    fn odd_depths_keep_their_container() {
        let wav = riff(&[
            fmt(PCM, 2, 20),
            chunk(b"data", &[0x00, 0xFF, 0x7F, 0x00, 0x00, 0x80]),
        ]);
        assert_eq!(
            decode(&wav).unwrap().samples,
            Samples::I24(vec![0x7F_FF00, -0x80_0000])
        );
        let wav = riff(&[fmt(PCM, 1, 12), chunk(b"data", &[0xF0, 0x7F])]);
        assert_eq!(decode(&wav).unwrap().samples, Samples::I16(vec![0x7FF0]));
    }

    #[test]
    fn extensible_reads_the_subformat_and_ignores_valid_bits() {
        let data = chunk(b"data", &[0x00, 0x10, 0x80]);
        let wav = riff(&[extensible(PCM, GUID_TAIL, 24, 20), data.clone()]);
        assert_eq!(
            decode(&wav).unwrap().samples,
            Samples::I24(vec![-0x7F_F000])
        );
        let wav = riff(&[
            extensible(FLOAT, GUID_TAIL, 32, 32),
            chunk(b"data", &1f32.to_le_bytes()),
        ]);
        assert_eq!(decode(&wav).unwrap().samples, Samples::F32(vec![1.0]));
        // KSDATAFORMAT_SUBTYPE_AMBISONIC_B_FORMAT_PCM differs in the tail.
        let mut ambisonic = GUID_TAIL;
        ambisonic[0] = 0x21;
        let wav = riff(&[extensible(PCM, ambisonic, 24, 24), data]);
        assert!(matches!(
            decode(&wav),
            Err(Error::UnsupportedFeature(
                "wav: codec other than PCM, float, G.711 or ADPCM"
            ))
        ));
    }

    #[test]
    fn g711_expands_to_i16() {
        for (tag, expected) in [(ALAW, [8, -8, 32256]), (MULAW, [0, 0, 32124])] {
            let bytes: [u8; 3] = if tag == ALAW {
                [0xD5, 0x55, 0xAA]
            } else {
                [0xFF, 0x7F, 0x80]
            };
            let wav = riff(&[fmt(tag, 1, 8), chunk(b"data", &bytes)]);
            assert_eq!(
                decode(&wav).unwrap().samples,
                Samples::I16(expected.to_vec())
            );
        }
        let wav = riff(&[extensible(MULAW, GUID_TAIL, 8, 8), chunk(b"data", &[0x80])]);
        assert_eq!(decode(&wav).unwrap().samples, Samples::I16(vec![32124]));
        let wav = riff(&[fmt(ALAW, 1, 16), chunk(b"data", &[0; 2])]);
        assert!(matches!(
            decode(&wav),
            Err(Error::Corrupt("wav: G.711 bits not 8"))
        ));
    }

    #[test]
    fn ms_adpcm_block_seeds_then_nibbles() {
        // Mono, predictor 0 (256, 0), delta 16, sample1 100, sample2 50,
        // then nibbles 1 and -1 (0x1F).
        let mut block = vec![0];
        for v in [16i16, 100, 50] {
            block.extend_from_slice(&v.to_le_bytes());
        }
        block.push(0x1F);
        let wav = riff(&[fmt_align(MS_ADPCM, 1, 4, 8), chunk(b"data", &block)]);
        // 100 + 1*16 = 116, delta stays 16 (230*16/256 = 14, floor 16); 116 - 16 = 100.
        assert_eq!(
            decode(&wav).unwrap().samples,
            Samples::I16(vec![50, 100, 116, 100])
        );
        block[0] = 7;
        let wav = riff(&[fmt_align(MS_ADPCM, 1, 4, 8), chunk(b"data", &block)]);
        assert!(matches!(
            decode(&wav),
            Err(Error::Corrupt("wav: ADPCM predictor index out of range"))
        ));
    }

    #[test]
    fn ima_adpcm_block_seed_then_eight_nibbles() {
        // Mono, seed 0, step index 0 (step 7), nibbles 7,0,0,0,0,0,0,0 low first.
        let block = [0, 0, 0, 0, 0x07, 0, 0, 0];
        let wav = riff(&[fmt_align(IMA_ADPCM, 1, 4, 8), chunk(b"data", &block)]);
        // 7: diff = 15 * 7 / 8 = 13, index 0 -> 8 (step 16).
        // Each 0 then adds step / 8 and lowers the index: 2, 1, 1, ...
        assert_eq!(
            decode(&wav).unwrap().samples,
            Samples::I16(vec![0, 13, 15, 16, 17, 18, 19, 20, 21])
        );
        let mut bad = block;
        bad[2] = 89;
        let wav = riff(&[fmt_align(IMA_ADPCM, 1, 4, 8), chunk(b"data", &bad)]);
        assert!(matches!(
            decode(&wav),
            Err(Error::Corrupt("wav: ADPCM step index out of range"))
        ));
    }

    #[test]
    fn unsupported_codecs_name_themselves() {
        let cases = [
            (fmt(FLOAT, 1, 64), "wav: 64-bit float"),
            (extensible(FLOAT, GUID_TAIL, 64, 64), "wav: 64-bit float"),
            (fmt(PCM, 1, 64), "wav: PCM deeper than 32 bits"),
            (fmt(MS_ADPCM, 1, 3), "wav: ADPCM other than 4 bits"),
            (fmt(IMA_ADPCM, 1, 3), "wav: ADPCM other than 4 bits"),
            (
                fmt(0x55, 1, 0),
                "wav: codec other than PCM, float, G.711 or ADPCM",
            ),
        ];
        for (fmt, message) in cases {
            let wav = riff(&[fmt, chunk(b"data", &[0; 8])]);
            match decode(&wav) {
                Err(Error::UnsupportedFeature(got)) => assert_eq!(got, message),
                other => panic!("{message}: {other:?}"),
            }
        }
        let mut wav = riff(&[fmt(PCM, 1, 16), chunk(b"data", &[0; 2])]);
        for magic in [b"RF64", b"BW64"] {
            wav[..4].copy_from_slice(magic);
            assert!(matches!(
                decode(&wav),
                Err(Error::UnsupportedFeature("wav: RF64/BW64"))
            ));
        }
    }

    #[test]
    fn malformed_headers_are_corrupt() {
        let data = chunk(b"data", &[0; 4]);
        let pcm = fmt(PCM, 1, 16);
        let cases = [
            (b"RIFX\0\0\0\0WAVE".to_vec(), "wav: not a RIFF WAVE file"),
            (b"RIFF\0\0\0\0WAVE".to_vec(), "wav: no data chunk"),
            (riff(&[pcm.clone()]), "wav: no data chunk"),
            (
                riff(&[data.clone(), pcm.clone()]),
                "wav: data chunk before fmt chunk",
            ),
            (
                riff(&[data[..10].to_vec()]),
                "wav: data chunk before fmt chunk",
            ),
            (
                riff(&[pcm.clone(), data[..10].to_vec()]),
                "wav: data chunk overruns file",
            ),
            (riff(&[pcm[..20].to_vec()]), "wav: truncated chunk"),
            (
                riff(&[chunk(b"fmt ", &[1, 0, 1, 0]), data.clone()]),
                "wav: fmt chunk too short",
            ),
            (
                riff(&[fmt(EXTENSIBLE, 1, 16), data.clone()]),
                "wav: fmt chunk too short",
            ),
            (
                riff(&[fmt(PCM, 1, 0), data.clone()]),
                "wav: zero bits per sample",
            ),
            (
                riff(&[fmt(FLOAT, 1, 16), data.clone()]),
                "wav: float bits not 32 or 64",
            ),
        ];
        for (wav, message) in cases {
            match decode(&wav) {
                Err(Error::Corrupt(got)) => assert_eq!(got, message),
                other => panic!("{message}: {other:?}"),
            }
        }
    }

    #[test]
    fn zero_channels_or_rate_is_corrupt() {
        let wav = riff(&[fmt(PCM, 0, 16), chunk(b"data", &[0; 4])]);
        assert!(matches!(
            decode(&wav),
            Err(Error::Corrupt("audio: zero channels"))
        ));
        let mut wav = riff(&[fmt(PCM, 1, 16), chunk(b"data", &[0; 4])]);
        wav[24..28].fill(0);
        assert!(matches!(
            decode(&wav),
            Err(Error::Corrupt("audio: zero sample rate"))
        ));
    }

    #[test]
    fn unknown_and_odd_chunks_are_skipped_with_their_pad() {
        let wav = riff(&[
            chunk(b"JUNK", &[0xAA; 3]),
            fmt(PCM, 1, 16),
            chunk(b"LIST", &[0xBB; 5]),
            chunk(b"data", &[1, 0, 2, 0]),
        ]);
        assert_eq!(decode(&wav).unwrap().samples, Samples::I16(vec![1, 2]));
    }

    #[test]
    fn unknown_data_size_reads_to_the_end() {
        for size in [0, u32::MAX] {
            let mut wav = riff(&[fmt(PCM, 2, 16), chunk(b"data", &[1, 0, 2, 0, 3, 0, 4, 0])]);
            let at = wav.len() - 12;
            wav[at..at + 4].copy_from_slice(&size.to_le_bytes());
            assert_eq!(
                decode(&wav).unwrap().samples,
                Samples::I16(vec![1, 2, 3, 4]),
                "{size:#x}"
            );
        }
    }

    #[test]
    fn partial_trailing_frame_is_dropped() {
        let wav = riff(&[fmt(PCM, 2, 16), chunk(b"data", &[1, 0, 2, 0, 3, 0, 4])]);
        let buffer = decode(&wav).unwrap();
        assert_eq!(buffer.samples, Samples::I16(vec![1, 2]));
        assert_eq!(buffer.frames(), 1);
    }

    #[test]
    fn sample_limit_is_checked_before_allocating() {
        let wav = riff(&[fmt(PCM, 2, 16), chunk(b"data", &[0; 16])]);
        let limits = |max_audio_samples| Limits {
            max_audio_samples,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with(&wav, &limits(7)),
            Err(Error::LimitExceeded("audio samples"))
        ));
        assert!(decode_with(&wav, &limits(8)).is_ok());
    }
}
