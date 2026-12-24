//! AIFF / AIFF-C decoder: walk the FORM's chunks, read COMM and SSND.

use primateria_core::{
    g711, tags, text, Audio, AudioBuffer, DecodeContext, Decoder, Error, Object, Result, Samples,
};

use crate::probe::is_aifc;

/// Decodes AIFF and AIFF-C (`NONE`, `twos`, `sowt`, `fl32`, `FL32`) into
/// `Samples`, and AIFF-C `ulaw`/`alaw` (either case) into `I16`;
/// see the crate docs for the depth mapping. The tags are those of the `ID3 `
/// chunk, or else of AIFF's own text chunks. Other chunks than these are skipped, pad bytes included, and so is anything after the FORM.
///
/// Errors: core's `check_input_len`, `check_audio_samples` (checked before
/// allocating) and `AudioBuffer::new` ones;
/// - `Corrupt`: "aiff: not a FORM AIFF or AIFC file", "aiff: bad FORM size",
///   "aiff: truncated chunk", "aiff: no COMM chunk", "aiff: short COMM chunk",
///   "aiff: bad sample size" (0 or over 32), "aiff: bad sample rate" (zero,
///   negative, NaN or infinite), "aiff: no SSND chunk", "aiff: short SSND
///   chunk", "aiff: truncated sound data";
/// - `UnsupportedFeature`: "aiff: fractional sample rate", "aiff: sample rate
///   out of range", and for AIFF-C compression types "aiff: AIFF-C ima4",
///   "aiff: AIFF-C fl64" or
///   "aiff: compressed AIFF-C".
#[derive(Debug, Default, Clone, Copy)]
pub struct AiffDecoder;

impl Decoder for AiffDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let aifc = is_aifc(input).ok_or(Error::Corrupt("aiff: not a FORM AIFF or AIFC file"))?;
        let form_end = usize::try_from(be32(input, 4))
            .ok()
            .and_then(|size| size.checked_add(8))
            .map_or(input.len(), |end| end.min(input.len()));
        let mut rest = input
            .get(12..form_end)
            .ok_or(Error::Corrupt("aiff: bad FORM size"))?;
        let (mut comm, mut ssnd) = (None, None);
        let (mut id3, mut texts) = (Vec::new(), Vec::new());
        while rest.len() >= 8 {
            let (id, size) = (&rest[..4], be32(rest, 4));
            let after = &rest[8..];
            let size = usize::try_from(size)
                .ok()
                .filter(|&size| size <= after.len())
                .ok_or(Error::Corrupt("aiff: truncated chunk"))?;
            match id {
                b"COMM" => comm = Some(&after[..size]),
                b"SSND" => ssnd = Some(&after[..size]),
                b"ID3 " => id3 = tags::from_id3v2(&after[..size]),
                b"NAME" | b"AUTH" | b"(c) " | b"ANNO" => {
                    let name = match id {
                        b"NAME" => "TITLE",
                        b"AUTH" => "ARTIST",
                        b"ANNO" => "COMMENT",
                        _ => "COPYRIGHT",
                    };
                    if let Ok(value) = text::decode_text_or_windows_1252(&after[..size]) {
                        tags::push(&mut texts, name, &value);
                    }
                }
                _ => {}
            }
            // Odd chunks are followed by a pad byte; the last one may lack it.
            rest = after.get(size + (size & 1)..).unwrap_or_default();
        }

        let comm = comm.ok_or(Error::Corrupt("aiff: no COMM chunk"))?;
        if comm.len() < if aifc { 22 } else { 18 } {
            return Err(Error::Corrupt("aiff: short COMM chunk"));
        }
        let channels = u16::from_be_bytes([comm[0], comm[1]]);
        let frames = be32(comm, 2);
        let bits = u16::from_be_bytes([comm[6], comm[7]]);
        let rate = sample_rate(&comm[8..18])?;
        let compression = if aifc { &comm[18..22] } else { b"NONE" };
        // G.711 is one byte a sample whatever the size field says (ffmpeg
        // writes 16 there).
        let law: Option<fn(u8) -> i16> = match compression {
            b"ulaw" | b"ULAW" => Some(g711::mulaw_to_i16),
            b"alaw" | b"ALAW" => Some(g711::alaw_to_i16),
            _ => None,
        };
        // `Some(little_endian)` for integers, `None` for fl32.
        let integer = match compression {
            _ if law.is_some() => Some(false),
            b"NONE" | b"twos" => Some(false),
            b"sowt" => Some(true),
            b"fl32" | b"FL32" => None,
            b"ima4" => return Err(Error::UnsupportedFeature("aiff: AIFF-C ima4")),
            b"fl64" | b"FL64" => return Err(Error::UnsupportedFeature("aiff: AIFF-C fl64")),
            _ => return Err(Error::UnsupportedFeature("aiff: compressed AIFF-C")),
        };
        // fl32 is always 4 bytes; like ffmpeg, its sample size field is not checked.
        let bytes = match integer {
            _ if law.is_some() => 1,
            Some(_) if bits == 0 || bits > 32 => {
                return Err(Error::Corrupt("aiff: bad sample size"));
            }
            Some(_) => usize::from(bits).div_ceil(8),
            None => 4,
        };

        let count = u64::from(frames) * u64::from(channels);
        limits.check_audio_samples(count)?;
        let ssnd = ssnd.ok_or(Error::Corrupt("aiff: no SSND chunk"))?;
        if ssnd.len() < 8 {
            return Err(Error::Corrupt("aiff: short SSND chunk"));
        }
        let offset = usize::try_from(be32(ssnd, 0)).unwrap_or(usize::MAX);
        let data = usize::try_from(count * bytes as u64)
            .ok()
            .and_then(|len| ssnd[8..].get(offset..)?.get(..len))
            .ok_or(Error::Corrupt("aiff: truncated sound data"))?;

        let samples = match (law, integer) {
            (Some(expand), _) => Samples::I16(data.iter().map(|&b| expand(b)).collect()),
            (None, None) => Samples::F32(
                data.chunks_exact(4)
                    .map(|c| f32::from_bits(u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
                    .collect(),
            ),
            (None, Some(little)) => {
                let read = |chunk: &[u8]| {
                    let push = |word: u32, &byte: &u8| word << 8 | u32::from(byte);
                    let word = if little {
                        chunk.iter().rev().fold(0, push)
                    } else {
                        chunk.iter().fold(0, push)
                    };
                    // Sign-extend the chunk's top byte.
                    let shift = 32 - 8 * chunk.len() as u32;
                    ((word << shift) as i32) >> shift
                };
                let values = data.chunks_exact(bytes).map(read);
                match bytes {
                    1 => Samples::U8(values.map(|v| (v + 128) as u8).collect()),
                    2 => Samples::I16(values.map(|v| v as i16).collect()),
                    3 => Samples::I24(values.collect()),
                    _ => Samples::I32(values.collect()),
                }
            }
        };
        let mut audio = Audio::new(AudioBuffer::new(rate, channels, samples)?);
        audio.meta.tags = if id3.is_empty() { texts } else { id3 };
        Ok(Object::Audio(audio))
    }
}

/// `bytes[at..at + 4]` as a big-endian `u32`; callers check the length.
fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The 80-bit IEEE 754 extended float in `bytes[..10]`, as an exact integer.
fn sample_rate(bytes: &[u8]) -> Result<u32> {
    let exponent = u16::from_be_bytes([bytes[0], bytes[1]]);
    let mantissa = u64::from_be_bytes([
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9],
    ]);
    // 0x7FFF is NaN or infinity; from 0x8000 the sign bit is set.
    if exponent >= 0x7FFF || mantissa == 0 {
        return Err(Error::Corrupt("aiff: bad sample rate"));
    }
    // The value is mantissa * 2^(exponent - 16383 - 63).
    let shift = i32::from(exponent) - 16_446;
    let rate = if shift >= 0 {
        // The mantissa is at least 1, so the value is at least 2^shift.
        if shift >= 32 {
            return Err(Error::UnsupportedFeature("aiff: sample rate out of range"));
        }
        u128::from(mantissa) << shift
    } else {
        let right = shift.unsigned_abs();
        if right >= 64 || mantissa & ((1 << right) - 1) != 0 {
            return Err(Error::UnsupportedFeature("aiff: fractional sample rate"));
        }
        u128::from(mantissa >> right)
    };
    u32::try_from(rate).map_err(|_| Error::UnsupportedFeature("aiff: sample rate out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::Limits;

    fn extended(exponent: u16, mantissa: u64) -> [u8; 10] {
        let mut bytes = [0; 10];
        bytes[..2].copy_from_slice(&exponent.to_be_bytes());
        bytes[2..].copy_from_slice(&mantissa.to_be_bytes());
        bytes
    }

    fn rate(exponent: u16, mantissa: u64) -> std::result::Result<u32, String> {
        sample_rate(&extended(exponent, mantissa)).map_err(|err| err.to_string())
    }

    /// COMM for `channels`, `frames`, `bits` at 8 kHz; AIFF-C when `compression` is set.
    fn comm(channels: u16, frames: u32, bits: u16, compression: Option<&[u8; 4]>) -> Vec<u8> {
        let mut body = channels.to_be_bytes().to_vec();
        body.extend_from_slice(&frames.to_be_bytes());
        body.extend_from_slice(&bits.to_be_bytes());
        body.extend_from_slice(&extended(16_383 + 12, 8_000 << 51));
        if let Some(compression) = compression {
            body.extend_from_slice(compression);
            body.extend_from_slice(&[0, 0]);
        }
        body
    }

    fn ssnd(data: &[u8]) -> Vec<u8> {
        let mut body = vec![0; 8];
        body.extend_from_slice(data);
        body
    }

    /// A FORM of `chunks`, each padded to even length.
    fn form(aifc: bool, chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = if aifc { b"AIFC" } else { b"AIFF" }.to_vec();
        for (id, data) in chunks {
            body.extend_from_slice(*id);
            body.extend_from_slice(&(data.len() as u32).to_be_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut file = b"FORM".to_vec();
        file.extend_from_slice(&(body.len() as u32).to_be_bytes());
        file.extend_from_slice(&body);
        file
    }

    fn decode(file: &[u8]) -> Result<AudioBuffer> {
        let object = AiffDecoder.decode(file, &DecodeContext::new(&Limits::default()))?;
        Ok(object.as_audio().expect("audio").buffer.clone())
    }

    fn error(file: &[u8]) -> String {
        decode(file).unwrap_err().to_string()
    }

    #[test]
    fn sample_rate_is_exact() {
        assert_eq!(rate(0x400E, 0xAC44 << 48), Ok(44_100));
        assert_eq!(rate(0x400E, 0xBB80 << 48), Ok(48_000));
        assert_eq!(rate(16_383, 1 << 63), Ok(1));
        assert_eq!(rate(16_383 + 31, u64::MAX << 32), Ok(u32::MAX));
        // Unnormalized mantissas (integer bit clear) are still exact.
        assert_eq!(rate(16_446, 8_000), Ok(8_000));
        assert_eq!(rate(16_446 + 3, 1_000), Ok(8_000));
    }

    #[test]
    fn sample_rate_rejects_fractions_range_and_nonsense() {
        let fractional = Err("unsupported feature: aiff: fractional sample rate".to_string());
        let range = Err("unsupported feature: aiff: sample rate out of range".to_string());
        let bad = Err("corrupt data: aiff: bad sample rate".to_string());
        // 22050.5 and 0.5.
        assert_eq!(rate(16_383 + 14, 44_101 << 48), fractional);
        assert_eq!(rate(16_382, 1 << 63), fractional);
        assert_eq!(rate(1, 1), fractional);
        assert_eq!(rate(16_383 + 32, 1 << 63), range);
        assert_eq!(rate(16_446 + 40, 1), range);
        assert_eq!(rate(0x7FFE, u64::MAX), range);
        assert_eq!(rate(0, 0), bad);
        assert_eq!(rate(0x400E, 0), bad);
        assert_eq!(rate(0x7FFF, 1 << 63), bad, "infinity");
        assert_eq!(rate(0x7FFF, 0xC000 << 48), bad, "NaN");
        assert_eq!(rate(0xC00E, 0xAC44 << 48), bad, "negative");
    }

    #[test]
    fn skips_odd_chunks_and_reads_ssnd_before_comm() {
        let file = form(
            false,
            &[
                (b"SSND", ssnd(&[0x80, 0x00, 0x7F])),
                (b"ANNO", b"odd".to_vec()),
                (b"COMM", comm(1, 3, 8, None)),
            ],
        );
        let buffer = decode(&file).unwrap();
        assert_eq!((buffer.sample_rate, buffer.channels), (8_000, 1));
        assert_eq!(buffer.samples, Samples::U8(vec![0x00, 0x80, 0xFF]));
    }

    #[test]
    fn ssnd_offset_skips_leading_bytes() {
        let mut body = 2u32.to_be_bytes().to_vec();
        body.extend_from_slice(&[0, 0, 0, 0, 0xEE, 0xEE, 0xAA, 0xBB, 1, 2]);
        let file = form(false, &[(b"COMM", comm(1, 2, 16, None)), (b"SSND", body)]);
        assert_eq!(
            decode(&file).unwrap().samples,
            Samples::I16(vec![0xAABBu16 as i16, 0x0102])
        );
    }

    #[test]
    fn odd_depths_stay_left_justified_in_the_next_container() {
        let cases: [(u16, &[u8], Samples); 4] = [
            (4, &[0xF0, 0x70], Samples::U8(vec![0x70, 0xF0])),
            (
                12,
                &[0xFF, 0xF0, 0x7F, 0xF0],
                Samples::I16(vec![-16, 0x7FF0]),
            ),
            (
                20,
                &[0x80, 0x00, 0x10],
                Samples::I24(vec![-(1 << 23) + 0x10]),
            ),
            (
                28,
                &[0x12, 0x34, 0x56, 0x70],
                Samples::I32(vec![0x1234_5670]),
            ),
        ];
        for (bits, data, expected) in cases {
            let file = form(
                false,
                &[(b"COMM", comm(1, 1, bits, None)), (b"SSND", ssnd(data))],
            );
            let frames = data.len() / usize::from(bits).div_ceil(8);
            let file = with_frames(file, frames as u32);
            assert_eq!(decode(&file).unwrap().samples, expected, "{bits} bits");
        }
    }

    /// `file` with COMM (the first chunk) declaring `frames`.
    fn with_frames(mut file: Vec<u8>, frames: u32) -> Vec<u8> {
        file[22..26].copy_from_slice(&frames.to_be_bytes());
        file
    }

    #[test]
    fn sowt_is_little_endian_at_any_depth() {
        let file = form(
            true,
            &[
                (b"COMM", comm(1, 2, 24, Some(b"sowt"))),
                (b"SSND", ssnd(&[0x01, 0x02, 0x83, 0x56, 0x34, 0x12])),
            ],
        );
        assert_eq!(
            decode(&file).unwrap().samples,
            Samples::I24(vec![-0x7C_FDFF, 0x12_3456])
        );
    }

    #[test]
    fn g711_and_twos_decode() {
        for (kind, expected) in [
            (b"ulaw", vec![32124, 0]),
            (b"ULAW", vec![32124, 0]),
            (b"alaw", vec![32256, 8]),
        ] {
            let bytes = if kind[0] | 0x20 == b'u' {
                [0x80, 0xFF]
            } else {
                [0xAA, 0xD5]
            };
            let file = form(
                true,
                &[
                    (b"COMM", comm(1, 2, 16, Some(kind))),
                    (b"SSND", ssnd(&bytes)),
                ],
            );
            assert_eq!(decode(&file).unwrap().samples, Samples::I16(expected));
        }
        let file = form(
            true,
            &[
                (b"COMM", comm(1, 1, 16, Some(b"twos"))),
                (b"SSND", ssnd(&[0x80, 0x01])),
            ],
        );
        assert_eq!(decode(&file).unwrap().samples, Samples::I16(vec![-32767]));
    }

    #[test]
    fn other_compression_types_are_unsupported() {
        for (kind, message) in [
            (b"ima4", "aiff: AIFF-C ima4"),
            (b"fl64", "aiff: AIFF-C fl64"),
            (b"MAC3", "aiff: compressed AIFF-C"),
        ] {
            let file = form(
                true,
                &[
                    (b"COMM", comm(1, 1, 16, Some(kind))),
                    (b"SSND", ssnd(&[0, 0])),
                ],
            );
            assert_eq!(error(&file), format!("unsupported feature: {message}"));
        }
    }

    #[test]
    fn malformed_structure_is_corrupt() {
        let good_comm = || (b"COMM", comm(1, 1, 16, None));
        let cases: [(Vec<u8>, &str); 8] = [
            (
                form(false, &[(b"SSND", ssnd(&[0, 0]))]),
                "aiff: no COMM chunk",
            ),
            (form(false, &[good_comm()]), "aiff: no SSND chunk"),
            (
                form(true, &[good_comm(), (b"SSND", ssnd(&[0, 0]))]),
                "aiff: short COMM chunk",
            ),
            (
                form(false, &[good_comm(), (b"SSND", vec![0; 7])]),
                "aiff: short SSND chunk",
            ),
            (
                form(false, &[good_comm(), (b"SSND", ssnd(&[0]))]),
                "aiff: truncated sound data",
            ),
            (
                form(
                    false,
                    &[(b"COMM", comm(1, 1, 33, None)), (b"SSND", ssnd(&[0; 5]))],
                ),
                "aiff: bad sample size",
            ),
            (
                form(
                    false,
                    &[(b"COMM", comm(0, 1, 16, None)), (b"SSND", ssnd(&[]))],
                ),
                "audio: zero channels",
            ),
            (b"FORM\0\0\0\x03AIFF".to_vec(), "aiff: bad FORM size"),
        ];
        for (file, message) in cases {
            assert_eq!(error(&file), format!("corrupt data: {message}"));
        }
        let mut cut = form(false, &[good_comm(), (b"SSND", ssnd(&[0, 0]))]);
        cut.truncate(cut.len() - 1);
        assert_eq!(error(&cut), "corrupt data: aiff: truncated chunk");
    }
}
