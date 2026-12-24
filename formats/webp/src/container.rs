use primateria_core::{Error, Result};

pub(crate) const RIFF_HEADER_LEN: usize = 12;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Chunk<'a> {
    pub fourcc: [u8; 4],
    pub data: &'a [u8],
}

pub(crate) struct ChunkIter<'a> {
    rest: &'a [u8],
}

impl<'a> ChunkIter<'a> {
    pub(crate) fn new(body: &'a [u8]) -> Self {
        ChunkIter { rest: body }
    }
}

impl<'a> Iterator for ChunkIter<'a> {
    type Item = Result<Chunk<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        if self.rest.len() < 8 {
            self.rest = &[];
            return Some(Err(Error::Corrupt("webp: truncated chunk header")));
        }
        let fourcc = [self.rest[0], self.rest[1], self.rest[2], self.rest[3]];
        let len =
            u32::from_le_bytes([self.rest[4], self.rest[5], self.rest[6], self.rest[7]]) as usize;
        let body = &self.rest[8..];
        if body.len() < len {
            self.rest = &[];
            return Some(Err(Error::Corrupt("webp: truncated chunk")));
        }
        let data = &body[..len];
        // Chunk payloads are padded to an even length.
        let advance = 8 + len + (len & 1);
        self.rest = if self.rest.len() >= advance {
            &self.rest[advance..]
        } else {
            &[]
        };
        Some(Ok(Chunk { fourcc, data }))
    }
}

/// The image bitstream of a WebP file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bitstream<'a> {
    /// `VP8L` payload; any `ALPH` chunk is ignored, as libwebp does.
    Lossless(&'a [u8]),
    /// `VP8 ` payload plus the first `ALPH` payload seen before it.
    Lossy {
        vp8: &'a [u8],
        alpha: Option<&'a [u8]>,
    },
    /// The `ANMF` chunks, which other chunks may stand between and follow.
    Animation { plays: u32, frames: &'a [u8] },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Container<'a> {
    /// Canvas size from `VP8X`; must equal the frame size of a still image.
    pub canvas: Option<(u32, u32)>,
    pub bitstream: Bitstream<'a>,
    /// Payload of the first `EXIF` chunk after the image chunk of a `VP8X` file.
    pub exif: Option<&'a [u8]>,
    /// Payload of the first `ICCP` chunk before the image chunk of a `VP8X` file.
    pub icc: Option<&'a [u8]>,
}

/// `Corrupt("webp: truncated riff header")` (< 12 bytes),
/// `Corrupt("webp: not a riff container")`, `Corrupt("webp: not a webp container")`,
/// `Corrupt("webp: truncated riff")` when `riff_size + 8 > input.len() || riff_size < 4`,
/// `Corrupt("webp: truncated chunk header")`, `Corrupt("webp: truncated chunk")`,
/// `Corrupt("webp: truncated vp8x")`, `Corrupt("webp: missing image chunk")`,
/// `XMP ` and unknown chunks are skipped, and the VP8X animation flag is not looked at:
/// an `ANMF` chunk makes an animation. Chunks after the image chunk
/// are only searched for `EXIF`, and only in `VP8X` files; a malformed one ends
/// that search without an error.
pub(crate) fn parse(input: &[u8]) -> Result<Container<'_>> {
    if input.len() < RIFF_HEADER_LEN {
        return Err(Error::Corrupt("webp: truncated riff header"));
    }
    if &input[0..4] != b"RIFF" {
        return Err(Error::Corrupt("webp: not a riff container"));
    }
    if &input[8..12] != b"WEBP" {
        return Err(Error::Corrupt("webp: not a webp container"));
    }
    let riff_size = u32::from_le_bytes([input[4], input[5], input[6], input[7]]) as usize;
    // `saturating_add` keeps this sound on 32-bit targets (wasm32), where a hostile
    // `riff_size = 0xFFFF_FFFF` would otherwise overflow `usize`.
    let end = 8usize.saturating_add(riff_size);
    if riff_size < 4 || end > input.len() {
        return Err(Error::Corrupt("webp: truncated riff"));
    }
    let body = &input[RIFF_HEADER_LEN..end];
    let mut canvas = None;
    let mut alpha = None;
    let mut icc = None;
    let mut plays = 0;
    let mut chunks = ChunkIter::new(body);
    loop {
        let rest = chunks.rest;
        let Some(chunk) = chunks.next().transpose()? else {
            return Err(Error::Corrupt("webp: missing image chunk"));
        };
        let bitstream = match &chunk.fourcc {
            b"VP8L" => Bitstream::Lossless(chunk.data),
            b"VP8 " => Bitstream::Lossy {
                vp8: chunk.data,
                alpha,
            },
            b"VP8X" => {
                let header: &[u8; 10] = chunk
                    .data
                    .first_chunk()
                    .ok_or(Error::Corrupt("webp: truncated vp8x"))?;
                canvas = Some((u24(&header[4..7]) + 1, u24(&header[7..10]) + 1));
                continue;
            }
            b"ANIM" => {
                // The background colour comes first, which viewers do not show.
                plays = chunk.data.get(4..6).map_or(0, u24);
                continue;
            }
            b"ANMF" => Bitstream::Animation {
                plays,
                frames: rest,
            },
            b"ALPH" => {
                alpha = alpha.or(Some(chunk.data));
                continue;
            }
            b"ICCP" => {
                icc = icc.or(Some(chunk.data).filter(|data| !data.is_empty()));
                continue;
            }
            _ => continue,
        };
        // The container spec puts EXIF after the image data.
        let exif = canvas.and_then(|_| {
            chunks
                .map_while(Result::ok)
                .find(|chunk| chunk.fourcc == *b"EXIF")
                .map(|chunk| chunk.data)
        });
        return Ok(Container {
            canvas,
            bitstream,
            exif,
            icc: canvas.and(icc),
        });
    }
}

/// Little-endian; three bytes in most places, and never more.
fn u24(bytes: &[u8]) -> u32 {
    let bytes = bytes.iter().rev();
    bytes.fold(0, |value, &b| value << 8 | u32::from(b))
}

/// An `ANMF` chunk: where a frame goes, for how long, and how it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Anmf<'a> {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub delay: u32,
    /// Its rectangle becomes transparent before the next frame.
    pub clears: bool,
    pub over: bool,
    pub bitstream: Bitstream<'a>,
}

impl<'a> Anmf<'a> {
    pub(crate) fn parse(data: &'a [u8]) -> Result<Self> {
        let (header, body) = data
            .split_first_chunk::<16>()
            .ok_or(Error::Corrupt("webp: truncated frame"))?;
        let mut alpha = None;
        let mut bitstream = None;
        for chunk in ChunkIter::new(body) {
            let chunk = chunk?;
            match &chunk.fourcc {
                b"VP8L" => bitstream = Some(Bitstream::Lossless(chunk.data)),
                b"VP8 " => {
                    let vp8 = chunk.data;
                    bitstream = Some(Bitstream::Lossy { vp8, alpha });
                }
                b"ALPH" => alpha = alpha.or(Some(chunk.data)),
                _ => {}
            }
            if bitstream.is_some() {
                break;
            }
        }
        Ok(Anmf {
            x: u24(&header[..3]) * 2,
            y: u24(&header[3..6]) * 2,
            width: u24(&header[6..9]) + 1,
            height: u24(&header[9..12]) + 1,
            delay: u24(&header[12..15]),
            clears: header[15] & 1 != 0,
            over: header[15] & 2 == 0,
            bitstream: bitstream.ok_or(Error::Corrupt("webp: missing image chunk"))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(&body);
        out
    }

    fn lossless_vp8l(input: &[u8]) -> Result<&[u8]> {
        match parse(input)?.bitstream {
            Bitstream::Lossless(data) => Ok(data),
            other => panic!("expected VP8L, got {other:?}"),
        }
    }

    /// VP8X payload: flags, 3 reserved bytes, 24-bit width - 1 and height - 1.
    fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
        let mut data = vec![flags, 0, 0, 0];
        data.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
        data.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
        data
    }

    #[test]
    fn walks_vp8l_chunk() {
        let file = riff(&[(b"VP8L", b"abc")]);
        assert_eq!(lossless_vp8l(&file).unwrap(), b"abc");
    }

    #[test]
    fn skips_metadata_chunks_before_vp8l() {
        let file = riff(&[(b"ICCP", b"profile"), (b"VP8L", b"payload")]);
        assert_eq!(lossless_vp8l(&file).unwrap(), b"payload");
    }

    #[test]
    fn simple_lossy_has_no_canvas_or_alpha() {
        let file = riff(&[(b"VP8 ", b"lossy")]);
        let container = parse(&file).unwrap();
        assert_eq!(container.canvas, None);
        assert_eq!(
            container.bitstream,
            Bitstream::Lossy {
                vp8: b"lossy",
                alpha: None
            }
        );
    }

    #[test]
    fn extended_lossy_collects_canvas_and_first_alpha() {
        let header = vp8x(0x10 | 0x20 | 0x08 | 0x04, 300, 70_000);
        let file = riff(&[
            (b"VP8X", &header),
            (b"ICCP", b"icc"),
            (b"ALPH", b"a1"),
            (b"ALPH", b"a2"),
            (b"VP8 ", b"frame"),
            (b"EXIF", b"exif"),
            (b"XMP ", b"xmp"),
        ]);
        let container = parse(&file).unwrap();
        assert_eq!(container.canvas, Some((300, 70_000)));
        assert_eq!(container.exif, Some(&b"exif"[..]));
        assert_eq!(
            container.bitstream,
            Bitstream::Lossy {
                vp8: b"frame",
                alpha: Some(b"a1")
            }
        );
    }

    #[test]
    fn exif_is_read_after_the_image_of_vp8x_files_only() {
        let header = vp8x(0x08, 4, 4);
        let file = riff(&[
            (b"VP8X", &header),
            (b"VP8L", b"ll"),
            (b"XMP ", b"xmp"),
            (b"EXIF", b"first"),
            (b"EXIF", b"second"),
        ]);
        assert_eq!(parse(&file).unwrap().exif, Some(&b"first"[..]));

        let simple = riff(&[(b"VP8L", b"ll"), (b"EXIF", b"exif")]);
        assert_eq!(parse(&simple).unwrap().exif, None);

        // A truncated chunk after the image is ignored, as before.
        let mut truncated = riff(&[(b"VP8X", &header), (b"VP8L", b"ll"), (b"EXIF", b"exif")]);
        let len = truncated.len();
        truncated[len - 8..len - 4].copy_from_slice(&100u32.to_le_bytes());
        let container = parse(&truncated).unwrap();
        assert_eq!(container.bitstream, Bitstream::Lossless(b"ll"));
        assert_eq!(container.exif, None);
    }

    #[test]
    fn extended_lossless_ignores_alpha() {
        let header = vp8x(0x10, 4, 4);
        let file = riff(&[(b"VP8X", &header), (b"ALPH", b"a"), (b"VP8L", b"ll")]);
        let container = parse(&file).unwrap();
        assert_eq!(container.canvas, Some((4, 4)));
        assert_eq!(container.bitstream, Bitstream::Lossless(b"ll"));
    }

    #[test]
    fn animation_starts_at_its_first_frame() {
        let mut frame = vec![1, 0, 0, 2, 0, 0, 3, 0, 0, 1, 0, 0, 40, 1, 0, 3];
        frame.extend_from_slice(b"VP8L\x02\0\0\0ab");
        let file = riff(&[
            (b"VP8X", &vp8x(0x02, 6, 6)),
            (b"ANIM", &[9, 9, 9, 9, 5, 0]),
            (b"ANMF", &frame),
            (b"EXIF", b"exif"),
        ]);
        let container = parse(&file).unwrap();
        assert_eq!(container.canvas, Some((6, 6)));
        assert_eq!(container.exif, Some(b"exif".as_slice()));
        let Bitstream::Animation { plays: 5, frames } = container.bitstream else {
            panic!("{:?}", container.bitstream);
        };
        let first = ChunkIter::new(frames).next().unwrap().unwrap();
        let expected = Anmf {
            x: 2,
            y: 4,
            width: 4,
            height: 2,
            delay: 296,
            clears: true,
            over: false,
            bitstream: Bitstream::Lossless(b"ab"),
        };
        assert_eq!(Anmf::parse(first.data).unwrap(), expected);
        assert!(Anmf::parse(&frame[..15]).is_err());
        assert!(Anmf::parse(&frame[..16]).is_err());
    }

    #[test]
    fn short_vp8x_is_corrupt() {
        let file = riff(&[(b"VP8X", &[0u8; 9]), (b"VP8 ", b"frame")]);
        assert!(matches!(
            parse(&file).unwrap_err(),
            Error::Corrupt("webp: truncated vp8x")
        ));
    }

    #[test]
    fn truncated_chunk_is_corrupt() {
        let mut file = riff(&[(b"VP8L", b"abc")]);
        file[4] = 100; // back to a claim of a 100-byte container
        assert!(matches!(
            lossless_vp8l(&file).unwrap_err(),
            Error::Corrupt("webp: truncated riff")
        ));

        // A chunk whose declared length exceeds the body.
        let mut short = Vec::new();
        short.extend_from_slice(b"RIFF");
        short.extend_from_slice(&(12u32).to_le_bytes());
        short.extend_from_slice(b"WEBP");
        short.extend_from_slice(b"VP8L");
        short.extend_from_slice(&(10u32).to_le_bytes()); // claims 10, has 0
        assert!(matches!(
            lossless_vp8l(&short).unwrap_err(),
            Error::Corrupt("webp: truncated chunk")
        ));
    }

    #[test]
    fn huge_riff_size_is_rejected_without_overflow() {
        // A hostile RIFF size must not overflow usize on 32-bit targets (wasm32).
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&u32::MAX.to_le_bytes());
        file.extend_from_slice(b"WEBP");
        file.extend_from_slice(b"VP8L");
        file.extend_from_slice(&0u32.to_le_bytes());
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: truncated riff")));
    }

    #[test]
    fn odd_chunk_payload_is_padded() {
        let file = riff(&[(b"ICCP", b"abc"), (b"VP8L", b"xyz")]);
        assert_eq!(lossless_vp8l(&file).unwrap(), b"xyz");
    }

    #[test]
    fn not_a_webp_container() {
        let mut wave = Vec::new();
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(4u32).to_le_bytes());
        wave.extend_from_slice(b"WAVE");
        assert!(matches!(
            lossless_vp8l(&wave).unwrap_err(),
            Error::Corrupt("webp: not a webp container")
        ));

        let err = lossless_vp8l(&[0u8; 11]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: truncated riff header")));
    }

    #[test]
    fn missing_image_chunk_is_corrupt() {
        let file = riff(&[(b"ICCP", b"profile")]);
        let err = parse(&file).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: missing image chunk")));
    }

    #[test]
    fn truncated_chunk_header_is_corrupt() {
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&(8u32).to_le_bytes());
        file.extend_from_slice(b"WEBP");
        file.extend_from_slice(b"VP8"); // 3 of the 4 fourcc bytes
        file.push(0);
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: truncated chunk header")
        ));
    }
}
