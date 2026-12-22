//! Mobipocket books (`.mobi`, and `.prc` and `.azw` files that are the same)
//! into the document IR.

use primateria_core::text::decode_windows_1252;
use primateria_core::{Confidence, DecodeContext, Decoder, Error, Object, Probe, Result};
use primateria_format_html::HtmlDecoder;

const CUT: Error = Error::Corrupt("mobi: truncated data");

#[derive(Debug, Default, Clone, Copy)]
pub struct MobiProbe;

impl Probe for MobiProbe {
    /// `Certain` for a Palm database of type `BOOKMOBI`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.get(60..68) == Some(b"BOOKMOBI") {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

/// Decodes the book's text, which is HTML, as the HTML decoder reads a page.
/// Images are left out, and links inside the book become plain text.
///
/// Errors: `Corrupt("mobi: ...")` for a cut file; `UnsupportedFeature` for a
/// book with DRM, with the HUFF/CDIC compression, or that is only in the
/// newer format of the Kindle (KF8, `.azw3`): a file with both is read; the
/// HTML decoder's errors and core's limits for the text.
#[derive(Debug, Default, Clone, Copy)]
pub struct MobiDecoder;

impl Decoder for MobiDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if MobiProbe.probe(input) == Confidence::No {
            return Err(Error::Corrupt("mobi: bad signature"));
        }
        let records = usize::from(be16(input, 76)?);
        // A record ends where the next one starts, and the last with the file.
        let start = |n: usize| -> Result<usize> {
            if n == records {
                return Ok(input.len());
            }
            Ok(be32(input, 78 + n * 8)? as usize)
        };
        let record = |n: usize| -> Result<&'a [u8]> {
            if n >= records {
                return Err(CUT);
            }
            input.get(start(n)?..start(n + 1)?).ok_or(CUT)
        };
        let head = record(0)?;
        if be16(head, 12)? != 0 {
            return Err(Error::UnsupportedFeature("mobi: encrypted book (DRM)"));
        }
        if head.get(16..20) != Some(b"MOBI") {
            return Err(Error::Corrupt("mobi: no header"));
        }
        if be32(head, 36)? >= 8 {
            return Err(Error::UnsupportedFeature("mobi: KF8 book"));
        }
        let packed = match be16(head, 0)? {
            1 => false,
            2 => true,
            17480 => return Err(Error::UnsupportedFeature("mobi: HUFF/CDIC compression")),
            _ => return Err(Error::Corrupt("mobi: compression")),
        };
        // What each record has after its text: one entry for each bit but the
        // lowest, which stands for the rest of a cut character.
        let extra = if be32(head, 20)? >= 228 {
            be16(head, 242)?
        } else {
            0
        };
        let mut text = Vec::new();
        for n in 1..=usize::from(be16(head, 8)?) {
            let mut data = record(n)?;
            for _ in 0..(extra >> 1).count_ones() {
                let len = trailing_len(data);
                data = data.get(..data.len().wrapping_sub(len)).ok_or(CUT)?;
            }
            if extra & 1 == 1 {
                let len = data.last().map_or(0, |b| usize::from(b & 3) + 1);
                data = &data[..data.len() - len.min(data.len())];
            }
            if packed {
                unpack(data, &mut text)?;
            } else {
                text.extend_from_slice(data);
            }
            limits.check_input_len(text.len())?;
        }
        text.truncate(be32(head, 4)? as usize);
        let text = match be32(head, 28)? {
            65001 => String::from_utf8_lossy(&text).into_owned(),
            1252 => decode_windows_1252(&text),
            _ => return Err(Error::UnsupportedFeature("mobi: character set")),
        };
        match HtmlDecoder.decode(text.as_bytes(), ctx)? {
            Object::Document(document) => Ok(Object::Document(document)),
            _ => Err(Error::Corrupt("mobi: not a document")),
        }
    }
}

/// The length of the last entry of a record, which its own last bytes give,
/// seven bits each, the first of them marked.
fn trailing_len(data: &[u8]) -> usize {
    let last = &data[data.len().saturating_sub(4)..];
    last.iter().fold(0, |len, &byte| {
        let len = if byte & 0x80 != 0 { 0 } else { len };
        len << 7 | usize::from(byte & 0x7F)
    })
}

/// PalmDOC's compression: runs of bytes as they are, a space joined to the
/// next letter, and copies of up to 10 bytes from the last 2047.
fn unpack(data: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let start = out.len();
    let mut rest = data;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        match byte {
            1..=8 => {
                let (bytes, tail) = rest.split_at_checked(usize::from(byte)).ok_or(CUT)?;
                out.extend_from_slice(bytes);
                rest = tail;
            }
            0..=0x7F => out.push(byte),
            0x80..=0xBF => {
                let (&next, tail) = rest.split_first().ok_or(CUT)?;
                rest = tail;
                let pair = usize::from(byte & 0x3F) << 8 | usize::from(next);
                let (distance, len) = (pair >> 3, (pair & 7) + 3);
                if distance == 0 || distance > out.len() - start {
                    return Err(Error::Corrupt("mobi: copy from before the text"));
                }
                for _ in 0..len {
                    out.push(out[out.len() - distance]);
                }
            }
            _ => out.extend([b' ', byte ^ 0x80]),
        }
    }
    Ok(())
}

fn be16(bytes: &[u8], at: usize) -> Result<u16> {
    let bytes = bytes.get(at..at + 2).ok_or(CUT)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn be32(bytes: &[u8], at: usize) -> Result<u32> {
    let bytes = bytes.get(at..at + 4).ok_or(CUT)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use primateria_core::{Block, Inline, Limits};

    use super::*;

    /// A book of `texts`, one record each, as `PRC` tools lay it out.
    fn book(compression: u16, extra: u16, texts: &[&[u8]], len: usize) -> Vec<u8> {
        let mut head = vec![0u8; 248];
        head[0..2].copy_from_slice(&compression.to_be_bytes());
        head[4..8].copy_from_slice(&(len as u32).to_be_bytes());
        head[8..10].copy_from_slice(&(texts.len() as u16).to_be_bytes());
        head[10..12].copy_from_slice(&4096u16.to_be_bytes());
        head[16..20].copy_from_slice(b"MOBI");
        head[20..24].copy_from_slice(&232u32.to_be_bytes());
        head[28..32].copy_from_slice(&65001u32.to_be_bytes());
        head[36..40].copy_from_slice(&6u32.to_be_bytes());
        head[242..244].copy_from_slice(&extra.to_be_bytes());
        let mut records = vec![&head[..]];
        records.extend(texts);
        let mut file = vec![0u8; 78];
        file[..4].copy_from_slice(b"Book");
        file[60..68].copy_from_slice(b"BOOKMOBI");
        file[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        let mut at = file.len() + records.len() * 8 + 2;
        for record in &records {
            file.extend((at as u32).to_be_bytes());
            file.extend([0; 4]);
            at += record.len();
        }
        file.extend([0; 2]);
        records.iter().for_each(|record| file.extend(*record));
        file
    }

    fn decode(file: &[u8]) -> Result<Vec<Block>> {
        match MobiDecoder.decode(file, &DecodeContext::new(&Limits::default()))? {
            Object::Document(document) => Ok(document.blocks),
            other => panic!("{other:?}"),
        }
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(vec![Inline::Text(text.into())])
    }

    #[test]
    fn plain_and_packed_text() {
        let html =
            b"<html><body><h1>One</h1><p>a b a b a b</p><p><a filepos=001>l</a></p></body></html>";
        let expected = [
            Block::Heading {
                level: 1,
                content: vec![Inline::Text("One".into())],
            },
            paragraph("a b a b a b"),
            paragraph("l"),
        ];
        assert_eq!(decode(&book(1, 0, &[html], html.len())).unwrap(), expected);
        // `a b a`, a space joined to its letter twice, then six bytes from four
        // back, and runs of bytes that stand for themselves.
        let (first, last) = (&html[..27], &html[38..]);
        let mut packed = Vec::new();
        for bytes in first.chunks(8) {
            packed.push(bytes.len() as u8);
            packed.extend(bytes);
        }
        packed.extend([b'a', 0xE2, 0xE1, 0x80, 4 << 3 | 3]);
        packed.extend(last);
        let blocks = decode(&book(2, 0, &[&packed], html.len())).unwrap();
        assert_eq!(blocks, expected);
    }

    #[test]
    fn what_follows_the_text_of_a_record_is_cut() {
        // `é` is cut between the records: its second byte is also at the end
        // of the first, with its count; then two entries of 3 and 1 bytes.
        let (one, two) = ("<p>caf\u{e9}".as_bytes(), "</p>");
        let mut first = one[..one.len() - 1].to_vec();
        first.extend([0xA9, 0x01, 7, 7, 0x83, 0x81]);
        let mut second = vec![0xA9];
        second.extend(two.as_bytes());
        second.extend([0x00, 0x81, 0x81]);
        let len = one.len() + two.len();
        assert_eq!(
            decode(&book(1, 0b111, &[&first, &second], len)).unwrap(),
            [paragraph("café")]
        );
    }

    #[test]
    fn refusals() {
        let mut locked = book(1, 0, &[b"x"], 1);
        let head = locked.windows(4).position(|w| w == b"MOBI").unwrap();
        assert_eq!(head, 64);
        let head = 78 + 2 * 8 + 2;
        locked[head + 13] = 2;
        assert!(matches!(decode(&locked), Err(Error::UnsupportedFeature(_))));
        let mut new = book(1, 0, &[b"x"], 1);
        new[head + 39] = 8;
        assert!(matches!(decode(&new), Err(Error::UnsupportedFeature(_))));
        assert!(matches!(
            decode(&book(17480, 0, &[b"x"], 1)),
            Err(Error::UnsupportedFeature(_))
        ));
        assert!(matches!(
            decode(&book(2, 0, &[&[0x80, 8]], 1)),
            Err(Error::Corrupt(_))
        ));
        let whole = book(1, 0, &[b"<p>x</p>"], 8);
        for len in 0..whole.len() - 8 {
            assert!(
                matches!(decode(&whole[..len]), Err(Error::Corrupt(_))),
                "{len}"
            );
        }
    }
}
