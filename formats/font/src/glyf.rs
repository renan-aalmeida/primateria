//! The transform of WOFF2 for the `glyf` table: the same parts of every glyph together.

use primateria_core::{Error, Result};

use crate::bytes::{Reader, CUT};

const ON_CURVE: u8 = 1;
const SHORT: [u8; 2] = [1 << 1, 1 << 2];
const REPEAT: u8 = 1 << 3;
/// The coordinate is the last one, or for a short one, greater than it.
const SAME: [u8; 2] = [1 << 4, 1 << 5];
const OVERLAP: u8 = 1 << 6;

const MORE_COMPONENTS: u16 = 1 << 5;
const HAS_INSTRUCTIONS: u16 = 1 << 8;

/// The streams of a transformed table, in order: the number of contours of each glyph, the
/// number of points of each contour, the flag of each point, its coordinates and the lengths
/// of the instructions, the composite glyphs, the bounding boxes, and the instructions.
type Streams<T> = [T; 7];

const CONTOURS: usize = 0;
const POINTS: usize = 1;
const FLAGS: usize = 2;
const COORDINATES: usize = 3;
const COMPOSITES: usize = 4;
const BOXES: usize = 5;
const INSTRUCTIONS: usize = 6;

/// The offsets of a `loca` table, one more than there are glyphs.
pub(crate) fn offsets(loca: &[u8], long: bool) -> Vec<usize> {
    if long {
        let offset = |bytes: &[u8]| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        loca.chunks_exact(4)
            .map(|bytes| offset(bytes) as usize)
            .collect()
    } else {
        let offset = |bytes: &[u8]| u16::from_be_bytes([bytes[0], bytes[1]]);
        loca.chunks_exact(2)
            .map(|bytes| 2 * usize::from(offset(bytes)))
            .collect()
    }
}

/// Transforms the `glyf` table. An error says that this cannot be done without a loss, as with
/// a damaged one.
pub(crate) fn transform(glyf: &[u8], loca: &[u8], long: bool) -> Result<Vec<u8>> {
    let offsets = offsets(loca, long);
    let count = offsets.len().checked_sub(1).ok_or(CUT)?;
    let glyphs = u16::try_from(count).map_err(|_| Error::Corrupt("glyf: too many glyphs"))?;
    let mut streams: Streams<Vec<u8>> = Default::default();
    let mut boxed = vec![0; 4 * count.div_ceil(32)];
    let mut overlaps = vec![0; count.div_ceil(8)];
    for (at, pair) in offsets.windows(2).enumerate() {
        let glyph = glyf.get(pair[0]..pair[1]).ok_or(CUT)?;
        let bit = 128 >> (at % 8);
        let (has_box, overlap) = split(glyph, &mut streams)?;
        boxed[at / 8] |= if has_box { bit } else { 0 };
        overlaps[at / 8] |= if overlap { bit } else { 0 };
    }
    streams[BOXES].splice(..0, boxed);
    let has_overlaps = overlaps.iter().any(|byte| *byte != 0);

    let mut out = Vec::new();
    for value in [0, has_overlaps.into(), glyphs, long.into()] {
        out.extend_from_slice(&u16::to_be_bytes(value));
    }
    for stream in &streams {
        let len = u32::try_from(stream.len()).map_err(|_| Error::LimitExceeded("glyf: size"))?;
        out.extend_from_slice(&len.to_be_bytes());
    }
    streams
        .iter()
        .for_each(|stream| out.extend_from_slice(stream));
    if has_overlaps {
        out.extend_from_slice(&overlaps);
    }
    Ok(out)
}

/// Adds a glyph to the streams. Gives whether its bounding box is there, and whether it says
/// that its contours overlap.
fn split(glyph: &[u8], streams: &mut Streams<Vec<u8>>) -> Result<(bool, bool)> {
    if glyph.is_empty() {
        streams[CONTOURS].extend_from_slice(&[0; 2]);
        return Ok((false, false));
    }
    let mut reader = Reader(glyph);
    let contours = reader.i16()?;
    let bounds: [u8; 8] = reader.array()?;
    streams[CONTOURS].extend_from_slice(&contours.to_be_bytes());
    if contours <= 0 {
        if contours != -1 {
            // One without contours would come back empty.
            return Err(Error::Corrupt("glyf: bad number of contours"));
        }
        streams[BOXES].extend_from_slice(&bounds);
        let has_instructions = component(&mut reader, &mut streams[COMPOSITES])?;
        if has_instructions {
            instructions(&mut reader, streams)?;
        }
        return Ok((true, false));
    }

    let mut points = 0;
    for _ in 0..contours {
        let end = usize::from(reader.u16()?) + 1;
        let own = end.checked_sub(points).ok_or(CUT)?;
        write_short(&mut streams[POINTS], u16::try_from(own).map_err(|_| CUT)?);
        points = end;
    }
    let instructions = reader.u16()?;
    let instructions = reader.take(instructions.into())?;
    let mut flags = Vec::with_capacity(points);
    while flags.len() < points {
        let flag = reader.u8()?;
        let more = if flag & REPEAT > 0 { reader.u8()? } else { 0 };
        flags.resize(flags.len() + usize::from(more) + 1, flag);
    }
    if flags.len() > points {
        return Err(Error::Corrupt("glyf: too many flags"));
    }
    let mut moves = vec![[0i32; 2]; points];
    for axis in 0..2 {
        for (flag, step) in flags.iter().zip(&mut moves) {
            step[axis] = match (flag & SHORT[axis] > 0, flag & SAME[axis] > 0) {
                (true, true) => reader.u8()?.into(),
                (true, false) => -i32::from(reader.u8()?),
                (false, true) => 0,
                (false, false) => reader.i16()?.into(),
            };
        }
    }
    for (flag, step) in flags.iter().zip(&moves) {
        let off_curve = if flag & ON_CURVE > 0 { 0 } else { 128 };
        let flag = write_move(&mut streams[COORDINATES], *step);
        streams[FLAGS].push(off_curve | flag);
    }
    write_short(&mut streams[COORDINATES], instructions.len() as u16);
    streams[INSTRUCTIONS].extend_from_slice(instructions);
    let has_box = bounding_box(&moves) != bounds;
    if has_box {
        streams[BOXES].extend_from_slice(&bounds);
    }
    Ok((
        has_box,
        flags.first().is_some_and(|flag| flag & OVERLAP > 0),
    ))
}

/// Copies the components of a glyph, and gives whether it has instructions.
fn component(reader: &mut Reader, out: &mut Vec<u8>) -> Result<bool> {
    const WORDS: u16 = 1;
    const SCALE: u16 = 1 << 3;
    const TWO_SCALES: u16 = 1 << 6;
    const MATRIX: u16 = 1 << 7;
    let mut has_instructions = false;
    loop {
        let flags = reader.u16()?;
        out.extend_from_slice(&flags.to_be_bytes());
        let scales = match flags {
            _ if flags & SCALE > 0 => 2,
            _ if flags & TWO_SCALES > 0 => 4,
            _ if flags & MATRIX > 0 => 8,
            _ => 0,
        };
        let places = if flags & WORDS > 0 { 4 } else { 2 };
        out.extend_from_slice(reader.take(2 + places + scales)?);
        has_instructions |= flags & HAS_INSTRUCTIONS > 0;
        if flags & MORE_COMPONENTS == 0 {
            return Ok(has_instructions);
        }
    }
}

/// Moves the length and the instructions at the end of a composite glyph to their streams.
fn instructions(reader: &mut Reader, streams: &mut Streams<Vec<u8>>) -> Result<()> {
    let len = reader.u16()?;
    write_short(&mut streams[COORDINATES], len);
    streams[INSTRUCTIONS].extend_from_slice(reader.take(len.into())?);
    Ok(())
}

/// The least and the greatest coordinates, as a glyph starts with them.
fn bounding_box(moves: &[[i32; 2]]) -> [u8; 8] {
    let mut at = [0i64; 2];
    let mut least = [i64::MAX; 2];
    let mut most = [i64::MIN; 2];
    for step in moves {
        for axis in 0..2 {
            at[axis] += i64::from(step[axis]);
            least[axis] = least[axis].min(at[axis]);
            most[axis] = most[axis].max(at[axis]);
        }
    }
    let mut bytes = [0; 8];
    for (to, value) in bytes.chunks_exact_mut(2).zip(least.into_iter().chain(most)) {
        to.copy_from_slice(&(value as i16).to_be_bytes());
    }
    bytes
}

/// Rebuilds `glyf` and `loca` from a transformed table. The first of the results says whether
/// `loca` is of the long kind.
pub(crate) fn restore(input: &[u8]) -> Result<(bool, Vec<u8>, Vec<u8>)> {
    let mut reader = Reader(input);
    let _reserved = reader.u16()?;
    let options = reader.u16()?;
    let count = usize::from(reader.u16()?);
    let long = match reader.u16()? {
        0 => false,
        1 => true,
        _ => return Err(Error::Corrupt("glyf: bad offset format")),
    };
    let mut lens = [0; 7];
    for len in &mut lens {
        *len = reader.len()?;
    }
    let mut streams: Streams<Reader> = [Reader(&[]); 7];
    for (stream, len) in streams.iter_mut().zip(lens) {
        *stream = Reader(reader.take(len)?);
    }
    let boxed = streams[BOXES].take(4 * count.div_ceil(32))?;
    let overlaps = match options & 1 {
        1 => reader.take(count.div_ceil(8))?,
        _ => &[],
    };
    let bit = |bits: &[u8], at: usize| {
        bits.get(at / 8)
            .is_some_and(|byte| byte << (at % 8) & 128 > 0)
    };

    let mut glyf = Vec::with_capacity(input.len());
    let mut loca = Vec::new();
    for at in 0..=count {
        // A short offset counts pairs of bytes.
        glyf.resize(glyf.len().next_multiple_of(if long { 4 } else { 2 }), 0);
        match long {
            true => u32::try_from(glyf.len())
                .map(|offset| loca.extend_from_slice(&offset.to_be_bytes())),
            false => u16::try_from(glyf.len() / 2)
                .map(|offset| loca.extend_from_slice(&offset.to_be_bytes())),
        }
        .map_err(|_| Error::Corrupt("glyf: too large for its offsets"))?;
        if at < count {
            join(&mut streams, bit(boxed, at), bit(overlaps, at), &mut glyf)?;
        }
    }
    Ok((long, glyf, loca))
}

/// Takes the next glyph from the streams and adds it to `out`.
fn join(
    streams: &mut Streams<Reader>,
    has_box: bool,
    overlap: bool,
    out: &mut Vec<u8>,
) -> Result<()> {
    const BAD_BOX: Error = Error::Corrupt("glyf: bad bounding box");
    let contours = streams[CONTOURS].i16()?;
    if contours == 0 {
        return if has_box { Err(BAD_BOX) } else { Ok(()) };
    }
    out.extend_from_slice(&contours.to_be_bytes());
    let mut bounds = [0; 8];
    if has_box {
        bounds = streams[BOXES].array()?;
    }
    if contours < 0 {
        if contours != -1 {
            return Err(Error::Corrupt("glyf: bad number of contours"));
        }
        if !has_box {
            return Err(BAD_BOX);
        }
        out.extend_from_slice(&bounds);
        if component(&mut streams[COMPOSITES], out)? {
            let len = read_short(&mut streams[COORDINATES])?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(streams[INSTRUCTIONS].take(len.into())?);
        }
        return Ok(());
    }

    let start = out.len();
    out.extend_from_slice(&bounds);
    let mut points = 0;
    for _ in 0..contours {
        points += usize::from(read_short(&mut streams[POINTS])?);
        let last = points
            .checked_sub(1)
            .and_then(|last| u16::try_from(last).ok());
        let last = last.ok_or(Error::Corrupt("glyf: bad number of points"))?;
        out.extend_from_slice(&last.to_be_bytes());
    }
    let flags = streams[FLAGS].take(points)?;
    let mut moves = Vec::with_capacity(points);
    for flag in flags {
        moves.push(read_move(&mut streams[COORDINATES], flag & 127)?);
    }
    if !has_box {
        out[start..start + 8].copy_from_slice(&bounding_box(&moves));
    }
    let len = read_short(&mut streams[COORDINATES])?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(streams[INSTRUCTIONS].take(len.into())?);

    let mut packed: Vec<u8> = flags
        .iter()
        .zip(&moves)
        .map(|(flag, step)| {
            let on_curve = if flag & 128 > 0 { 0 } else { ON_CURVE };
            (0..2).fold(on_curve, |flag, axis| {
                flag | match step[axis] {
                    0 => SAME[axis],
                    1..=255 => SHORT[axis] | SAME[axis],
                    -255..=-1 => SHORT[axis],
                    _ => 0,
                }
            })
        })
        .collect();
    if let Some(first) = packed.first_mut().filter(|_| overlap) {
        *first |= OVERLAP;
    }
    for run in packed
        .chunk_by(|a, b| a == b)
        .flat_map(|run| run.chunks(256))
    {
        // Two take as much either way; most fonts have them like this.
        if run.len() <= 2 {
            out.extend_from_slice(run);
        } else {
            out.extend_from_slice(&[run[0] | REPEAT, (run.len() - 1) as u8]);
        }
    }
    for axis in 0..2 {
        for step in &moves {
            match step[axis] {
                0 => {}
                step @ -255..=255 => out.push(step.unsigned_abs() as u8),
                step => out.extend_from_slice(&(step as i16).to_be_bytes()),
            }
        }
    }
    Ok(())
}

/// The `255UInt16` of WOFF2.
fn write_short(out: &mut Vec<u8>, value: u16) {
    match value {
        0..=252 => out.push(value as u8),
        253..=505 => out.extend_from_slice(&[255, (value - 253) as u8]),
        506..=761 => out.extend_from_slice(&[254, (value - 506) as u8]),
        _ => {
            out.push(253);
            out.extend_from_slice(&value.to_be_bytes());
        }
    }
}

fn read_short(reader: &mut Reader) -> Result<u16> {
    Ok(match reader.u8()? {
        253 => reader.u16()?,
        254 => 506 + u16::from(reader.u8()?),
        255 => 253 + u16::from(reader.u8()?),
        value => value.into(),
    })
}

/// Writes how far a point is from the last one, in one to four bytes, and gives the flag that
/// says how.
fn write_move(out: &mut Vec<u8>, step: [i32; 2]) -> u8 {
    let [x, y] = step.map(i32::unsigned_abs);
    let [right, up] = step.map(|step| u32::from(step >= 0));
    let signs = right | up << 1;
    let flag = if x == 0 && y < 1280 {
        out.push(y as u8);
        2 * (y >> 8) + up
    } else if y == 0 && x < 1280 {
        out.push(x as u8);
        10 + 2 * (x >> 8) + right
    } else if x <= 64 && y <= 64 {
        let (x, y) = (x - 1, y - 1);
        out.push(((x & 15) << 4 | y & 15) as u8);
        20 + (x >> 4 << 4) + (y >> 4 << 2) + signs
    } else if x <= 768 && y <= 768 && x > 0 && y > 0 {
        let (x, y) = (x - 1, y - 1);
        out.extend_from_slice(&[x as u8, y as u8]);
        84 + 12 * (x >> 8) + (y >> 8 << 2) + signs
    } else if x < 4096 && y < 4096 {
        out.extend_from_slice(&[(x >> 4) as u8, (x << 4 | y >> 8) as u8, y as u8]);
        120 + signs
    } else {
        out.extend_from_slice(&[(x >> 8) as u8, x as u8, (y >> 8) as u8, y as u8]);
        124 + signs
    };
    flag as u8
}

fn read_move(reader: &mut Reader, flag: u8) -> Result<[i32; 2]> {
    let flag = i32::from(flag);
    let mut next = || reader.u8().map(i32::from);
    let [x, y] = match flag {
        0..=9 => [0, (flag >> 1 << 8) + next()?],
        10..=19 => [((flag - 10) >> 1 << 8) + next()?, 0],
        20..=83 => {
            let (flag, both) = (flag - 20, next()?);
            [
                (flag >> 4 << 4) + (both >> 4) + 1,
                ((flag >> 2 & 3) << 4) + (both & 15) + 1,
            ]
        }
        84..=119 => {
            let flag = flag - 84;
            [
                ((flag / 12) << 8) + next()? + 1,
                ((flag % 12) >> 2 << 8) + next()? + 1,
            ]
        }
        120..=123 => {
            let (high, both, low) = (next()?, next()?, next()?);
            [high << 4 | both >> 4, (both & 15) << 8 | low]
        }
        _ => [next()? << 8 | next()?, next()? << 8 | next()?],
    };
    // The last bit is the sign of the only one, or of `x`.
    let right = flag & 1 == 1;
    let up = if flag < 20 { right } else { flag & 2 == 2 };
    Ok([if right { x } else { -x }, if up { y } else { -y }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_are_read_back() {
        // The first and the last of every range.
        let ends = [
            0, 16, 32, 48, 64, 255, 256, 511, 512, 767, 768, 1023, 1024, 1279, 4095,
        ];
        let steps = ends.into_iter().flat_map(|end| [end, end + 1]);
        let steps = steps.chain([32_767, 32_768]);
        let steps: Vec<i32> = steps.flat_map(|step| [step, -step]).collect();
        let mut seen = [false; 128];
        for x in &steps {
            for y in &steps {
                let mut bytes = Vec::new();
                let flag = write_move(&mut bytes, [*x, *y]);
                seen[usize::from(flag)] = true;
                let mut reader = Reader(&bytes);
                assert_eq!(read_move(&mut reader, flag).unwrap(), [*x, *y]);
                assert!(reader.0.is_empty());
            }
        }
        assert!(seen.into_iter().all(|seen| seen));
    }

    #[test]
    fn short_numbers_take_the_fewest_bytes() {
        for value in 0..=u16::MAX {
            let mut bytes = Vec::new();
            write_short(&mut bytes, value);
            let len = [252, 761].iter().filter(|most| value > **most).count() + 1;
            assert_eq!(bytes.len(), len);
            assert_eq!(read_short(&mut Reader(&bytes)).unwrap(), value);
        }
        // The other ways that the specification gives for 506.
        for bytes in [[255, 253].as_slice(), &[254, 0], &[253, 1, 250]] {
            assert_eq!(read_short(&mut Reader(bytes)).unwrap(), 506);
        }
    }
}
