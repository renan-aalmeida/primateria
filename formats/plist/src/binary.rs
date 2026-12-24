//! Binary property lists (`bplist00`): objects found through an offset table
//! that a 32-byte trailer locates. Objects may be shared; a cycle is
//! `Corrupt`, and sharing counts every copy against the node limit, and its
//! text and data against `max_input_bytes`.

use std::borrow::Cow;

use primateria_core::{datetime, Error, Limits, Result, Value};

type Owned = Value<'static>;

const END: Error = Error::Corrupt("plist: object past the end of the input");

/// Seconds from the Unix epoch to CoreFoundation's, 2001-01-01.
const EPOCH_2001: f64 = 978_307_200.0;

pub(crate) fn decode(input: &[u8], limits: &Limits) -> Result<Owned> {
    let trailer = input
        .len()
        .checked_sub(32)
        .filter(|&at| at >= 8)
        .map(|at| &input[at..])
        .ok_or(Error::Corrupt("plist: no room for the trailer"))?;
    let offset_size = usize::from(trailer[6]);
    let ref_size = usize::from(trailer[7]);
    let be = |at: usize| u64::from_be_bytes(trailer[at..at + 8].try_into().expect("8 bytes"));
    let (count, top, table) = (be(8), be(16), be(24));
    let body = input.len() - 32;
    let table_end = usize::try_from(count)
        .ok()
        .and_then(|count| count.checked_mul(offset_size))
        .and_then(|len| usize::try_from(table).ok()?.checked_add(len));
    if !(1..=8).contains(&offset_size)
        || !(1..=8).contains(&ref_size)
        || count == 0
        || top >= count
        || table < 8
        || table_end.is_none_or(|end| end > body)
    {
        return Err(Error::Corrupt("plist: invalid trailer"));
    }
    let count = usize::try_from(count).expect("checked above");
    let mut reader = Reader {
        input: &input[..body],
        offset_size,
        ref_size,
        table: usize::try_from(table).expect("checked above"),
        count,
        visiting: vec![false; count],
        limits,
        nodes: 0,
        copied: 0,
    };
    reader.object(usize::try_from(top).expect("below count"), 1)
}

struct Reader<'a, 'l> {
    input: &'a [u8],
    offset_size: usize,
    ref_size: usize,
    table: usize,
    count: usize,
    /// Objects being read, to refuse one that contains itself.
    visiting: Vec<bool>,
    limits: &'l Limits,
    nodes: u64,
    /// Bytes of text and data read, each time an object is used.
    copied: usize,
}

/// `len` bytes at `at`, big-endian, as an unsigned number.
fn uint(input: &[u8], at: usize, len: usize) -> Result<u64> {
    let bytes = input.get(at..at.checked_add(len).ok_or(END)?).ok_or(END)?;
    Ok(bytes.iter().fold(0, |n, &b| n << 8 | u64::from(b)))
}

impl<'a> Reader<'a, '_> {
    fn object(&mut self, index: usize, depth: u32) -> Result<Owned> {
        if index >= self.count {
            return Err(Error::Corrupt("plist: object reference out of range"));
        }
        if self.visiting[index] {
            return Err(Error::Corrupt("plist: object contains itself"));
        }
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)?;
        let offset = uint(
            self.input,
            self.table + index * self.offset_size,
            self.offset_size,
        )?;
        let at = usize::try_from(offset).map_err(|_| END)?;
        let marker = *self.input.get(at).ok_or(END)?;
        let (kind, low) = (marker >> 4, marker & 0x0F);
        let at = at + 1;
        Ok(match kind {
            0x0 => match low {
                0x0 => Value::Null,
                0x8 => Value::Bool(false),
                0x9 => Value::Bool(true),
                _ => return Err(Error::Corrupt("plist: unknown object type")),
            },
            0x1 => Value::Int(self.int(at, low)?.0),
            0x2 => {
                let bytes = self.input.get(at..at + (1usize << low.min(4))).ok_or(END)?;
                Value::Float(match low {
                    2 => f64::from(f32::from_be_bytes(bytes.try_into().expect("4 bytes"))),
                    3 => f64::from_be_bytes(bytes.try_into().expect("8 bytes")),
                    _ => return Err(Error::Corrupt("plist: real of an unknown size")),
                })
            }
            0x3 if low == 3 => {
                let bytes = self.input.get(at..at + 8).ok_or(END)?;
                let seconds = f64::from_be_bytes(bytes.try_into().expect("8 bytes"));
                let millis = ((seconds + EPOCH_2001) * 1000.0).round();
                let text = (millis.is_finite() && millis.abs() < 9.0e15)
                    .then(|| datetime::from_millis(millis as i64))
                    .flatten()
                    .ok_or(Error::UnsupportedFeature(
                        "plist: date outside years 0000 to 9999",
                    ))?;
                Value::DateTime(Cow::Owned(text))
            }
            0x4 => {
                let (len, at) = self.count_at(at, low)?;
                Value::Bytes(self.bytes(at, len)?.to_vec())
            }
            0x5 => {
                let (len, at) = self.count_at(at, low)?;
                let bytes = self.bytes(at, len)?;
                if !bytes.is_ascii() {
                    return Err(Error::Corrupt("plist: ASCII string that is not ASCII"));
                }
                Value::String(Cow::Owned(
                    String::from_utf8(bytes.to_vec()).expect("ASCII"),
                ))
            }
            0x6 => {
                let (len, at) = self.count_at(at, low)?;
                let bytes = self.bytes(at, len.checked_mul(2).ok_or(END)?)?;
                let units = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]));
                let text = char::decode_utf16(units)
                    .collect::<std::result::Result<String, _>>()
                    .map_err(|_| Error::Corrupt("plist: invalid UTF-16"))?;
                Value::String(Cow::Owned(text))
            }
            0x8 => return Err(Error::UnsupportedFeature("plist: UID (NSKeyedArchiver)")),
            // 0xC is a set: a list here.
            0xA | 0xC => {
                self.limits.check_data_depth(depth)?;
                let (len, at) = self.count_at(at, low)?;
                self.visiting[index] = true;
                let mut items = Vec::with_capacity(len.min(1024));
                for i in 0..len {
                    let item = self.reference(at, i)?;
                    items.push(self.object(item, depth + 1)?);
                }
                self.visiting[index] = false;
                Value::Array(items)
            }
            0xD => {
                self.limits.check_data_depth(depth)?;
                let (len, at) = self.count_at(at, low)?;
                self.visiting[index] = true;
                let mut entries = Vec::with_capacity(len.min(1024));
                for i in 0..len {
                    let key = match self.object(self.reference(at, i)?, depth + 1)? {
                        Value::String(key) => key,
                        _ => {
                            return Err(Error::UnsupportedFeature(
                                "plist: dictionary key that is not a string",
                            ))
                        }
                    };
                    let value = self.reference(at, len.checked_add(i).ok_or(END)?)?;
                    entries.push((key, self.object(value, depth + 1)?));
                }
                self.visiting[index] = false;
                let mut keys: Vec<&str> = entries.iter().map(|(key, _)| &**key).collect();
                keys.sort_unstable();
                if keys.windows(2).any(|pair| pair[0] == pair[1]) {
                    return Err(Error::Corrupt("plist: duplicate key"));
                }
                Value::Map(entries)
            }
            _ => return Err(Error::Corrupt("plist: unknown object type")),
        })
    }

    /// An integer object's value and where it ends; `low` is log2 of its size.
    fn int(&self, at: usize, low: u8) -> Result<(i64, usize)> {
        let value = match low {
            0..=2 => uint(self.input, at, 1 << low)? as i64,
            3 => uint(self.input, at, 8)? as i64,
            // 128-bit: CoreFoundation writes values past 63 bits this way.
            4 => {
                let high = uint(self.input, at, 8)? as i64;
                let low_half = uint(self.input, at + 8, 8)?;
                let sign_ok = (high == 0 && low_half <= i64::MAX as u64)
                    || (high == -1 && low_half > i64::MAX as u64);
                if !sign_ok {
                    return Err(Error::WouldLoseData("plist: integer outside 64-bit range"));
                }
                low_half as i64
            }
            _ => return Err(Error::Corrupt("plist: integer of an unknown size")),
        };
        Ok((value, at + (1usize << low)))
    }

    /// A count in the low nibble, or `0xF` and an integer object after it.
    fn count_at(&self, at: usize, low: u8) -> Result<(usize, usize)> {
        if low != 0x0F {
            return Ok((usize::from(low), at));
        }
        let marker = *self.input.get(at).ok_or(END)?;
        if marker >> 4 != 0x1 {
            return Err(Error::Corrupt("plist: count that is not an integer"));
        }
        let (count, end) = self.int(at + 1, marker & 0x0F)?;
        let count = usize::try_from(count).map_err(|_| Error::Corrupt("plist: negative count"))?;
        // Every item needs at least one byte, so a count past the input is a lie.
        if count > self.input.len() {
            return Err(END);
        }
        Ok((count, end))
    }

    /// The bytes of a text or data object, counted before they are copied.
    fn bytes(&mut self, at: usize, len: usize) -> Result<&'a [u8]> {
        let bytes = self
            .input
            .get(at..at.checked_add(len).ok_or(END)?)
            .ok_or(END)?;
        self.copied = self.copied.saturating_add(len);
        if self.copied > self.limits.max_input_bytes {
            return Err(Error::LimitExceeded("plist: repeated text"));
        }
        Ok(bytes)
    }

    /// The `i`th object reference of a collection whose references start at `at`.
    fn reference(&self, at: usize, i: usize) -> Result<usize> {
        let at = i
            .checked_mul(self.ref_size)
            .and_then(|offset| at.checked_add(offset))
            .ok_or(END)?;
        usize::try_from(uint(self.input, at, self.ref_size)?).map_err(|_| END)
    }
}
