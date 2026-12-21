//! Character maps: `ToUnicode` maps from codes to text, and the maps from
//! codes to glyph numbers of composite fonts.

use primateria_core::{Error, Result};

use crate::object::{Lexer, Obj, Token};

/// Real maps have one to a handful.
const MAX_SPACES: usize = 256;

/// A run of codes and what the first one maps to. In a `ToUnicode` map each
/// code after it adds one to the last character, in a glyph map to `glyph`.
struct Entry {
    /// Bytes per code.
    len: usize,
    low: u32,
    high: u32,
    text: String,
    glyph: u32,
}

#[derive(Default)]
pub(crate) struct CMap {
    /// The lowest and highest code of each length, as bytes.
    spaces: Vec<(Vec<u8>, Vec<u8>)>,
    /// Sorted by length and first code.
    entries: Vec<Entry>,
}

fn code(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |code, &b| code << 8 | u32::from(b))
}

fn utf16(bytes: &[u8]) -> String {
    let units = bytes.chunks(2).map(|unit| code(unit) as u16);
    char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

impl CMap {
    pub(crate) fn parse(bytes: &[u8], max_nodes: u64) -> Result<CMap> {
        let mut map = CMap::default();
        let mut lexer = Lexer::new(bytes, 0, false, max_nodes);
        let mut operands: Vec<Obj> = Vec::new();
        while let Some(token) = lexer.next_token()? {
            let word = match token {
                Token::Obj(obj) => {
                    operands.push(obj);
                    continue;
                }
                Token::Op(word) => word,
            };
            match word {
                b"endcodespacerange" => {
                    for pair in operands.chunks(2) {
                        if let [Obj::Str(low), Obj::Str(high)] = pair {
                            // Each shown code looks through all of them.
                            if map.spaces.len() == MAX_SPACES {
                                return Err(Error::LimitExceeded("pdf: code spaces"));
                            }
                            map.spaces.push((low.clone(), high.clone()));
                        }
                    }
                }
                b"endbfchar" | b"endcidchar" => {
                    for pair in operands.chunks(2) {
                        if let [Obj::Str(from), to] = pair {
                            map.add(from, from, to);
                        }
                    }
                }
                b"endbfrange" | b"endcidrange" => {
                    for run in operands.chunks(3) {
                        match run {
                            [Obj::Str(low), Obj::Str(_), Obj::Array(each)] => {
                                for (i, to) in each.iter().enumerate() {
                                    let code = code(low).wrapping_add(i as u32).to_be_bytes();
                                    let from = &code[4 - low.len().min(4)..];
                                    map.add(from, from, to);
                                }
                            }
                            [Obj::Str(low), Obj::Str(high), to] => map.add(low, high, to),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            operands.clear();
        }
        map.entries.sort_by_key(|entry| (entry.len, entry.low));
        Ok(map)
    }

    fn add(&mut self, low: &[u8], high: &[u8], to: &Obj) {
        let (text, glyph) = match to {
            Obj::Str(text) => (utf16(text), 0),
            Obj::Num(glyph) => (String::new(), *glyph as u32),
            _ => return,
        };
        self.entries.push(Entry {
            len: low.len(),
            low: code(low),
            high: code(high),
            text,
            glyph,
        });
    }

    /// Some `ToUnicode` maps are empty shells.
    pub(crate) fn has_text(&self) -> bool {
        self.entries.iter().any(|entry| !entry.text.is_empty())
    }

    fn entry(&self, len: usize, code: u32) -> Option<&Entry> {
        let after = self
            .entries
            .partition_point(|entry| (entry.len, entry.low) <= (len, code));
        let entry = &self.entries[after.checked_sub(1)?];
        (entry.len == len && code <= entry.high).then_some(entry)
    }

    pub(crate) fn text(&self, len: usize, code: u32) -> Option<String> {
        let entry = self.entry(len, code)?;
        let mut text = entry.text.clone();
        if code > entry.low {
            let last = u32::from(text.pop()?).checked_add(code - entry.low)?;
            text.push(char::from_u32(last)?);
        }
        Some(text)
    }

    pub(crate) fn glyph(&self, len: usize, code: u32) -> Option<u32> {
        let entry = self.entry(len, code)?;
        entry.glyph.checked_add(code - entry.low)
    }

    /// How many bytes the code at the start of `bytes`, which is not empty, takes.
    pub(crate) fn code_len(&self, bytes: &[u8]) -> usize {
        let fits = |(low, high): &&(Vec<u8>, Vec<u8>)| {
            low.len() == high.len()
                && low.len() <= bytes.len()
                && (low.iter().zip(high).zip(bytes))
                    .all(|((low, high), byte)| (low..=high).contains(&byte))
        };
        let lengths = |(low, _): &(Vec<u8>, Vec<u8>)| low.len();
        (self.spaces.iter().filter(fits).map(lengths).min())
            .or_else(|| self.spaces.iter().map(lengths).min())
            .unwrap_or(2)
            .clamp(1, bytes.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_single_codes_ranges_and_lists() {
        let map = CMap::parse(
            b"/CIDInit /ProcSet findresource begin 1 begincodespacerange <0000> <FFFF>
              endcodespacerange 2 beginbfchar <0003> <0020> <0A59> <00660066> endbfchar
              3 beginbfrange <0033> <0035> <0050> <0040> <0042> [<0061> <D83DDE00>]
              <0050> <0051> <00660069> endbfrange endcmap",
            1000,
        )
        .unwrap();
        let text = |code| map.text(2, code);
        assert_eq!(text(3).as_deref(), Some(" "));
        assert_eq!(text(0x0A59).as_deref(), Some("ff"));
        assert_eq!(text(0x35).as_deref(), Some("R"));
        assert_eq!(text(0x36), None);
        assert_eq!(text(0x40).as_deref(), Some("a"));
        assert_eq!(text(0x41).as_deref(), Some("😀"));
        assert_eq!(text(0x42), None);
        assert_eq!(text(0x51).as_deref(), Some("fj"));
        assert_eq!(map.text(1, 3), None);
    }

    #[test]
    fn code_spaces_give_the_length_of_each_code() {
        let map = CMap::parse(
            b"2 begincodespacerange <00> <80> <8140> <9FFC> endcodespacerange
              1 begincidrange <8140> <817E> 633 endcidrange 1 begincidchar <20> 231 endcidchar",
            1000,
        )
        .unwrap();
        assert_eq!(map.code_len(&[0x41, 0x81]), 1);
        assert_eq!(map.code_len(&[0x81, 0x40]), 2);
        assert_eq!(map.code_len(&[0x81]), 1);
        assert_eq!(map.glyph(2, 0x8142), Some(635));
        assert_eq!(map.glyph(1, 0x20), Some(231));
        assert_eq!(map.glyph(2, 0x20), None);
    }
}
