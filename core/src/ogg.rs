//! Ogg pages and packets (RFC 3533), for the first logical bitstream only, as
//! Vorbis and Opus files hold them.

use crate::error::{Error, Result};

const CAPTURE: &[u8; 4] = b"OggS";
const HEADER_LEN: usize = 27;
const CONTINUED: u8 = 0x01;
const BOS: u8 = 0x02;
const EOS: u8 = 0x04;

/// One packet of the selected stream and the index (in `Stream::pages`) of the
/// page it ends on.
#[derive(Debug)]
pub struct Packet {
    /// Its bytes.
    pub data: Vec<u8>,
    /// Index of its last page.
    pub page: usize,
}

/// A page of the selected stream: its granule position (-1 when no packet
/// ends on it) and whether it is the end of the stream.
#[derive(Debug, Clone, Copy)]
pub struct Page {
    /// The codec's count of samples up to here.
    pub granule: i64,
    /// The last page.
    pub eos: bool,
}

/// The packets of a stream and the pages they were on.
#[derive(Debug)]
pub struct Stream {
    /// In order.
    pub packets: Vec<Packet>,
    /// In order.
    pub pages: Vec<Page>,
}

/// The CRC-32 of Ogg: polynomial 0x04C11DB7, MSB first, zero start, no final
/// xor.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            r = if r & 0x8000_0000 != 0 {
                (r << 1) ^ 0x04C1_1DB7
            } else {
                r << 1
            };
            k += 1;
        }
        table[i] = r;
        i += 1;
    }
    table
};

fn crc_update(crc: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(crc, |crc, &b| {
        (crc << 8) ^ CRC_TABLE[usize::from((crc >> 24) as u8 ^ b)]
    })
}

struct RawPage<'a> {
    flags: u8,
    granule: i64,
    serial: u32,
    lacing: &'a [u8],
    body: &'a [u8],
}

/// The page at the start of `input` and its length.
fn parse_page(input: &[u8]) -> Result<(RawPage<'_>, usize)> {
    const TRUNCATED: Error = Error::Corrupt("ogg: truncated page");
    let header = input.get(..HEADER_LEN).ok_or(TRUNCATED)?;
    if &header[..4] != CAPTURE {
        return Err(Error::Corrupt("ogg: missing capture pattern"));
    }
    if header[4] != 0 {
        return Err(Error::Corrupt("ogg: unknown version"));
    }
    let le32 = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    let lacing = input
        .get(HEADER_LEN..HEADER_LEN + usize::from(header[26]))
        .ok_or(TRUNCATED)?;
    let body_start = HEADER_LEN + lacing.len();
    let body_len: usize = lacing.iter().map(|&l| usize::from(l)).sum();
    let body = input
        .get(body_start..body_start + body_len)
        .ok_or(TRUNCATED)?;
    let mut crc = crc_update(0, &header[..22]);
    crc = crc_update(crc, &[0; 4]);
    crc = crc_update(crc, &input[26..body_start + body_len]);
    if crc != le32(22) {
        return Err(Error::Corrupt("ogg: page CRC mismatch"));
    }
    let mut granule = [0; 8];
    granule.copy_from_slice(&header[6..14]);
    let page = RawPage {
        flags: header[5],
        granule: i64::from_le_bytes(granule),
        serial: le32(14),
        lacing,
        body,
    };
    Ok((page, body_start + body_len))
}

/// Splits `input` into the packets of its first logical bitstream: the one
/// whose page comes first. Pages of other streams are skipped, so a
/// multiplexed file gives its first stream.
///
/// Pages up to the stream's EOS must be whole and CRC-correct:
/// `Corrupt("ogg: truncated page")`, `Corrupt("ogg: missing capture
/// pattern")`, `Corrupt("ogg: unknown version")`, `Corrupt("ogg: page CRC
/// mismatch")`, and `Corrupt("ogg: broken packet continuation")` when a page's
/// continued flag disagrees with the packet before it. Past the EOS, a well-formed BOS page starts a chained
/// stream: `UnsupportedFeature("ogg: chained streams")`; anything else
/// there is ignored. A packet still open at the end of the input is dropped.
pub fn demux(input: &[u8]) -> Result<Stream> {
    let mut stream = Stream {
        packets: Vec::new(),
        pages: Vec::new(),
    };
    let mut serial = None;
    let mut open: Option<Vec<u8>> = None;
    let mut ended = false;
    let mut at = 0;
    while at < input.len() {
        if ended {
            match parse_page(&input[at..]) {
                Ok((page, _)) if page.flags & BOS != 0 => {
                    return Err(Error::UnsupportedFeature("ogg: chained streams"))
                }
                Ok((_, len)) => at += len,
                Err(_) => break,
            }
            continue;
        }
        let (page, len) = parse_page(&input[at..])?;
        at += len;
        if *serial.get_or_insert(page.serial) != page.serial {
            continue;
        }
        if (page.flags & CONTINUED != 0) != open.is_some() {
            return Err(Error::Corrupt("ogg: broken packet continuation"));
        }
        let index = stream.pages.len();
        let mut offset = 0;
        for &lace in page.lacing {
            let len = usize::from(lace);
            open.get_or_insert_with(Vec::new)
                .extend_from_slice(&page.body[offset..offset + len]);
            offset += len;
            if lace < 255 {
                if let Some(data) = open.take() {
                    stream.packets.push(Packet { data, page: index });
                }
            }
        }
        stream.pages.push(Page {
            granule: page.granule,
            eos: page.flags & EOS != 0,
        });
        ended = page.flags & EOS != 0;
    }
    Ok(stream)
}

/// The reverse of `demux`: a file with `packets`, all of one stream. No page
/// has a granule position or ends the stream, so a decoder keeps every sample.
pub fn mux<'a>(packets: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut lacing, mut body) = (Vec::new(), Vec::new());
    let (mut flags, mut count) = (BOS, 0u32);
    let mut end_page = |flags: u8, lacing: &mut Vec<u8>, body: &mut Vec<u8>| {
        let start = out.len();
        out.extend_from_slice(CAPTURE);
        out.extend_from_slice(&[0, flags]);
        out.extend_from_slice(&(-1i64).to_le_bytes());
        out.extend_from_slice(&[0; 4]); // the stream's number
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&[0; 4]); // CRC
        out.push(lacing.len() as u8);
        out.append(lacing);
        out.append(body);
        let crc = crc_update(0, &out[start..]);
        out[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
        count += 1;
    };
    for packet in packets {
        // A piece of less than 255 bytes, which may be of none, ends a packet.
        for at in (0..=packet.len()).step_by(255) {
            if lacing.len() == 255 {
                end_page(flags, &mut lacing, &mut body);
                flags = if at > 0 { CONTINUED } else { 0 };
            }
            let piece = &packet[at..packet.len().min(at + 255)];
            lacing.push(piece.len() as u8);
            body.extend_from_slice(piece);
        }
    }
    if !lacing.is_empty() {
        end_page(flags, &mut lacing, &mut body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One page of `serial` holding `packets` whole, CRC filled in.
    fn page(flags: u8, granule: i64, serial: u32, packets: &[&[u8]]) -> Vec<u8> {
        let mut lacing = Vec::new();
        let mut body = Vec::new();
        for packet in packets {
            lacing.extend(std::iter::repeat_n(255, packet.len() / 255));
            lacing.push((packet.len() % 255) as u8);
            body.extend_from_slice(packet);
        }
        let mut out = CAPTURE.to_vec();
        out.extend_from_slice(&[0, flags]);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.push(lacing.len() as u8);
        out.extend_from_slice(&lacing);
        out.extend_from_slice(&body);
        let crc = crc_update(0, &out);
        out[22..26].copy_from_slice(&crc.to_le_bytes());
        out
    }

    #[test]
    fn crc_matches_the_ogg_check_value() {
        assert_eq!(crc_update(0, b"123456789"), 0x89A1_897F);
    }

    #[test]
    fn splits_packets_and_follows_continuations() {
        let long = vec![7u8; 600];
        let mut file = page(BOS, 0, 9, &[b"ab", b""]);
        // A 600-byte packet over two pages: 255, 255 here and 90 on the next.
        let mut first = page(0, -1, 9, &[&long[..510]]);
        first[26] = 2;
        first.truncate(HEADER_LEN + 2);
        first.extend_from_slice(&long[..510]);
        first[22..26].fill(0);
        let crc = crc_update(0, &first);
        first[22..26].copy_from_slice(&crc.to_le_bytes());
        file.extend(first);
        file.extend(page(CONTINUED | EOS, 1234, 9, &[&long[510..], b"z"]));
        let stream = demux(&file).unwrap();
        let sizes: Vec<_> = stream
            .packets
            .iter()
            .map(|p| (p.data.len(), p.page))
            .collect();
        assert_eq!(sizes, [(2, 0), (0, 0), (600, 2), (1, 2)]);
        assert_eq!(stream.packets[2].data, long);
        assert_eq!(stream.pages.len(), 3);
        assert!(stream.pages[2].eos && stream.pages[2].granule == 1234);
    }

    #[test]
    fn skips_other_streams_and_rejects_chains() {
        let mut file = page(BOS, 0, 1, &[b"one"]);
        file.extend(page(BOS, 0, 2, &[b"other"]));
        file.extend(page(0, 5, 2, &[b"other data"]));
        file.extend(page(EOS, 7, 1, &[b"two"]));
        file.extend(page(0, 9, 2, &[b"after"]));
        let stream = demux(&file).unwrap();
        let data: Vec<_> = stream.packets.iter().map(|p| p.data.clone()).collect();
        assert_eq!(data, [b"one".to_vec(), b"two".to_vec()]);
        // Junk after the EOS is ignored; a new BOS there is a chain.
        let mut junk = file.clone();
        junk.extend_from_slice(b"TAG trailing bytes");
        assert!(demux(&junk).is_ok());
        file.extend(page(BOS, 0, 3, &[b"next link"]));
        assert!(matches!(
            demux(&file),
            Err(Error::UnsupportedFeature("ogg: chained streams"))
        ));
    }

    #[test]
    fn rejects_bad_pages() {
        let file = page(BOS | EOS, 0, 1, &[b"data"]);
        let mut flipped = file.clone();
        flipped[HEADER_LEN + 2] ^= 1;
        assert!(matches!(
            demux(&flipped),
            Err(Error::Corrupt("ogg: page CRC mismatch"))
        ));
        for len in 1..file.len() {
            assert!(matches!(
                demux(&file[..len]),
                Err(Error::Corrupt("ogg: truncated page"))
            ));
        }
        let mut continued = file.clone();
        continued.extend(page(CONTINUED, 0, 1, &[b"x"]));
        assert!(demux(&continued).is_ok(), "pages past the EOS are ignored");
        let lone = page(CONTINUED, 0, 1, &[b"x"]);
        assert!(matches!(
            demux(&lone),
            Err(Error::Corrupt("ogg: broken packet continuation"))
        ));
        assert!(matches!(
            demux(b"OggT and more bytes to fill a header"),
            Err(Error::Corrupt("ogg: missing capture pattern"))
        ));
    }

    #[test]
    fn muxed_packets_demux() {
        let lens = [0, 1, 254, 255, 256, 70_000, 0, 255 * 255, 3];
        let packets: Vec<Vec<u8>> = lens.iter().map(|&len| vec![len as u8; len]).collect();
        let stream = demux(&mux(packets.iter().map(Vec::as_slice))).unwrap();
        assert!(stream.packets.iter().map(|p| &p.data).eq(&packets));
        assert!(stream.pages.iter().all(|p| !p.eos && p.granule == -1));
        assert!(demux(&mux([])).unwrap().packets.is_empty());
    }
}
