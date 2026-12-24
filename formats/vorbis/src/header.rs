//! The three Vorbis headers (spec 4.2): identification, comment and setup.

use primateria_core::{Error, Result};

use crate::bits::BitReader;
use crate::codebook::{get, Codebook};
use crate::floor::Floor1;
use crate::mapping::Mapping;
use crate::residue::Residue;

pub(crate) struct Ident {
    pub channels: usize,
    pub sample_rate: u32,
    /// Short and long block sizes.
    pub blocksizes: [usize; 2],
}

pub(crate) struct Mode {
    pub long: bool,
    pub mapping: usize,
}

pub(crate) struct Setup {
    pub codebooks: Vec<Codebook>,
    pub floors: Vec<Floor1>,
    pub residues: Vec<Residue>,
    pub mappings: Vec<Mapping>,
    pub modes: Vec<Mode>,
}

/// `Corrupt("vorbis: not a Vorbis stream")` unless the packet is an
/// identification header; `Corrupt("vorbis: bad identification header")`
/// for a version other than 0, zero channels or rate, block sizes outside
/// 64..=8192 or out of order, or a missing framing bit.
pub(crate) fn parse_ident(packet: &[u8]) -> Result<Ident> {
    if !packet.starts_with(b"\x01vorbis") {
        return Err(Error::Corrupt("vorbis: not a Vorbis stream"));
    }
    const BAD: Error = Error::Corrupt("vorbis: bad identification header");
    let p = packet.get(..30).ok_or(BAD)?;
    let le32 = |at: usize| u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
    let (channels, sample_rate) = (usize::from(p[11]), le32(12));
    let (short, long) = (u32::from(p[28] & 0x0F), u32::from(p[28] >> 4));
    if le32(7) != 0
        || channels == 0
        || sample_rate == 0
        || !(6..=13).contains(&short)
        || !(short..=13).contains(&long)
        || p[29] & 1 == 0
    {
        return Err(BAD);
    }
    Ok(Ident {
        channels,
        sample_rate,
        blocksizes: [1 << short, 1 << long],
    })
}

/// The comment header is only checked for its type and signature: the tags
/// after them may be damaged. `Corrupt("vorbis: missing comment header")`.
pub(crate) fn check_comment(packet: &[u8]) -> Result<()> {
    if packet.starts_with(b"\x03vorbis") {
        Ok(())
    } else {
        Err(Error::Corrupt("vorbis: missing comment header"))
    }
}

/// Parses the setup header. `budget` caps the codebook entries it may
/// declare (see `Codebook::parse`).
///
/// `UnsupportedFeature("vorbis: floor 0")`; `Corrupt("vorbis: missing setup
/// header")`, `Corrupt("vorbis: bad setup header")` for a nonzero time
/// domain, an unknown floor, residue or mapping type, a bad mode or a missing
/// framing bit; the codebook, floor, residue and mapping errors; and
/// `Corrupt("vorbis: truncated setup header")`.
pub(crate) fn parse_setup(packet: &[u8], ident: &Ident, mut budget: u64) -> Result<Setup> {
    let body = packet
        .strip_prefix(b"\x05vorbis")
        .ok_or(Error::Corrupt("vorbis: missing setup header"))?;
    const BAD: Error = Error::Corrupt("vorbis: bad setup header");
    let r = &mut BitReader::new(body);
    let mut codebooks = (0..get(r, 8)? + 1)
        .map(|_| Codebook::parse(r, &mut budget))
        .collect::<Result<Vec<_>>>()?;
    // Real setups expand to tens of thousands of values; past 4 MB the
    // vectors are computed per lookup instead.
    let mut floats = 1 << 20;
    for book in &mut codebooks {
        book.expand(&mut floats);
    }
    for _ in 0..get(r, 6)? + 1 {
        if get(r, 16)? != 0 {
            return Err(BAD);
        }
    }
    let floors = (0..get(r, 6)? + 1)
        .map(|_| match get(r, 16)? {
            0 => Err(Error::UnsupportedFeature("vorbis: floor 0")),
            1 => Floor1::parse(r, codebooks.len()),
            _ => Err(BAD),
        })
        .collect::<Result<Vec<_>>>()?;
    let residues = (0..get(r, 6)? + 1)
        .map(|_| match get(r, 16)? {
            kind @ 0..=2 => Residue::parse(r, kind, &codebooks),
            _ => Err(BAD),
        })
        .collect::<Result<Vec<_>>>()?;
    let mappings = (0..get(r, 6)? + 1)
        .map(|_| match get(r, 16)? {
            0 => Mapping::parse(r, ident.channels, floors.len(), residues.len()),
            _ => Err(BAD),
        })
        .collect::<Result<Vec<_>>>()?;
    let modes = (0..get(r, 6)? + 1)
        .map(|_| {
            let long = get(r, 1)? == 1;
            let (window, transform) = (get(r, 16)?, get(r, 16)?);
            let mapping = get(r, 8)? as usize;
            if window != 0 || transform != 0 || mapping >= mappings.len() {
                return Err(BAD);
            }
            Ok(Mode { long, mapping })
        })
        .collect::<Result<Vec<_>>>()?;
    if get(r, 1)? != 1 {
        return Err(BAD);
    }
    Ok(Setup {
        codebooks,
        floors,
        residues,
        mappings,
        modes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;

    const STEREO: Ident = Ident {
        channels: 2,
        sample_rate: 8_000,
        blocksizes: [64, 128],
    };

    /// The fields a test changes in `setup`.
    struct Knobs {
        lookup: u32,
        floor_type: u32,
        x: u32,
        angle: u32,
        mode_mapping: u32,
    }

    const VALID: Knobs = Knobs {
        lookup: 1,
        floor_type: 1,
        x: 5,
        angle: 1,
        mode_mapping: 0,
    };

    /// A small stereo setup header: one 2-entry codebook, one floor 1 with X
    /// list [0, 16, x], one residue 2, one mapping coupling channel 0 with
    /// `angle`, one short-block mode.
    fn setup(k: &Knobs) -> Vec<u8> {
        let mut w = BitWriter::default();
        for &byte in b"\x05vorbis" {
            w.put(u32::from(byte), 8);
        }
        // One codebook: 1 dimension, 2 entries of length 1, then the lookup.
        w.put(0, 8).put(0x56_4342, 24).put(1, 16).put(2, 24);
        w.put(0, 1).put(0, 1).put(0, 5).put(0, 5).put(k.lookup, 4);
        if k.lookup == 1 {
            let one = 768 << 21 | 1 << 20;
            w.put(one, 32)
                .put(one, 32)
                .put(0, 4)
                .put(0, 1)
                .put(0, 1)
                .put(1, 1);
        }
        w.put(0, 6).put(0, 16); // one time-domain entry
        w.put(0, 6).put(k.floor_type, 16);
        if k.floor_type == 1 {
            // One partition of class 0: 1 dimension, no subclasses, book 0;
            // multiplier 1, range bits 4.
            w.put(1, 5).put(0, 4).put(0, 3).put(0, 2).put(1, 8);
            w.put(0, 2).put(4, 4).put(k.x, 4);
        }
        // One residue 2: 0..32 in partitions of 8, one class, pass 0 book 0.
        w.put(0, 6).put(2, 16).put(0, 24).put(32, 24).put(7, 24);
        w.put(0, 6).put(0, 8).put(1, 3).put(0, 1).put(0, 8);
        // One mapping: one submap, one coupling step (0, angle).
        w.put(0, 6)
            .put(0, 16)
            .put(0, 1)
            .put(1, 1)
            .put(0, 8)
            .put(0, 1)
            .put(k.angle, 1);
        w.put(0, 2).put(0, 8).put(0, 8).put(0, 8);
        // One short-block mode, then the framing bit.
        w.put(0, 6)
            .put(0, 1)
            .put(0, 16)
            .put(0, 16)
            .put(k.mode_mapping, 8);
        w.put(1, 1);
        w.bytes
    }

    fn parse(k: &Knobs) -> Result<Setup> {
        parse_setup(&setup(k), &STEREO, u64::MAX)
    }

    #[test]
    fn parses_a_minimal_setup() {
        let setup = parse(&VALID).unwrap();
        assert_eq!(setup.codebooks.len(), 1);
        assert_eq!(setup.mappings[0].coupling, [(0, 1)]);
        assert!(!setup.modes[0].long);
    }

    #[test]
    fn floor_0_is_unsupported() {
        assert!(matches!(
            parse(&Knobs {
                floor_type: 0,
                ..VALID
            }),
            Err(Error::UnsupportedFeature("vorbis: floor 0"))
        ));
    }

    #[test]
    fn bad_configurations_are_corrupt() {
        let cases = [
            (
                Knobs {
                    floor_type: 2,
                    ..VALID
                },
                "vorbis: bad setup header",
            ),
            (Knobs { x: 0, ..VALID }, "vorbis: bad floor 1 setup"),
            (Knobs { lookup: 0, ..VALID }, "vorbis: bad residue setup"),
            (Knobs { angle: 0, ..VALID }, "vorbis: bad mapping setup"),
            (
                Knobs {
                    mode_mapping: 1,
                    ..VALID
                },
                "vorbis: bad setup header",
            ),
        ];
        for (knobs, want) in cases {
            match parse(&knobs) {
                Err(Error::Corrupt(got)) => assert_eq!(got, want),
                other => panic!("{want}: {:?}", other.err()),
            }
        }
    }

    #[test]
    fn every_truncation_of_the_setup_is_corrupt() {
        let bytes = setup(&VALID);
        for len in 0..bytes.len() {
            assert!(
                matches!(
                    parse_setup(&bytes[..len], &STEREO, u64::MAX),
                    Err(Error::Corrupt(_))
                ),
                "{len}"
            );
        }
    }

    #[test]
    fn checks_the_identification_header() {
        let mut ident = b"\x01vorbis".to_vec();
        ident.extend_from_slice(&[0; 4]); // version
        ident.push(2);
        ident.extend_from_slice(&44_100u32.to_le_bytes());
        ident.extend_from_slice(&[0; 12]); // bitrates
        ident.extend_from_slice(&[0xB8, 1]); // block sizes 256 and 2048, framing
        let parsed = parse_ident(&ident).unwrap();
        assert_eq!(
            (parsed.channels, parsed.sample_rate, parsed.blocksizes),
            (2, 44_100, [256, 2048])
        );
        for (at, value) in [(7, 1), (11, 0), (28, 0x8B), (28, 0xE8), (29, 0)] {
            let mut bad = ident.clone();
            bad[at] = value;
            assert!(
                matches!(
                    parse_ident(&bad),
                    Err(Error::Corrupt("vorbis: bad identification header"))
                ),
                "byte {at} = {value:#x}"
            );
        }
        assert!(matches!(
            parse_ident(b"OpusHead"),
            Err(Error::Corrupt("vorbis: not a Vorbis stream"))
        ));
    }
}
