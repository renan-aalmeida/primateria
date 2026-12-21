//! The objects of a PDF file.
//!
//! The cross-reference table is not read: the whole file is scanned for its
//! objects, and the last definition of each number counts, which is what the
//! table of an updated file says too. One path then reads files with a table,
//! with a cross-reference stream, or with neither intact.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;

use primateria_core::{Error, Limits, Result};

use crate::filter;
use crate::object::{is_space, Dict, Lexer, Obj, Token};

pub(crate) struct File<'a> {
    input: &'a [u8],
    limits: Limits,
    /// Each object with where in the file it, or its object stream, starts.
    objects: HashMap<u32, (usize, Obj)>,
    pub(crate) catalog: Dict,
    /// Bytes made so far from stream data and character maps.
    made: Cell<usize>,
}

/// Where `needle` first is in `bytes` from `start` on.
fn find(bytes: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    let rest = bytes.get(start..)?;
    let found = rest.windows(needle.len()).position(|w| w == needle)?;
    Some(start + found)
}

/// The number of the object whose `obj` keyword is at `at`.
fn object_number(input: &[u8], at: usize) -> Option<u32> {
    // `4294967295 65535 ` and some more spaces.
    let head = &input[at.saturating_sub(40)..at];
    let before = |bytes: &[u8], keep: fn(&u8) -> bool| {
        bytes.len() - bytes.iter().rev().take_while(|b| keep(b)).count()
    };
    let space = |b: &u8| is_space(*b);
    let generation_end = before(head, space);
    let generation = before(&head[..generation_end], u8::is_ascii_digit);
    let number_end = before(&head[..generation], space);
    let number = before(&head[..number_end], u8::is_ascii_digit);
    if generation_end == head.len() || generation == generation_end || number_end == generation {
        return None;
    }
    std::str::from_utf8(&head[number..number_end])
        .ok()?
        .parse()
        .ok()
}

impl<'a> File<'a> {
    /// `Corrupt("pdf: no document catalog")` without a `Root`;
    /// `UnsupportedFeature("pdf: encrypted file")`.
    pub(crate) fn open(input: &'a [u8], limits: &Limits) -> Result<Self> {
        let mut file = File {
            input,
            limits: *limits,
            objects: HashMap::new(),
            catalog: Dict::new(),
            made: Cell::new(0),
        };
        let mut left = limits.max_data_nodes;
        let mut trailer = Dict::new();
        let mut object_streams = Vec::new();
        let mut pos = 0;
        while let Some(found) = input[pos..].iter().position(|&b| b == b'o' || b == b't') {
            let at = pos + found;
            pos = at + 1;
            let is_trailer = input[at..].starts_with(b"trailer");
            let number = if input[at..].starts_with(b"obj") {
                object_number(input, at)
            } else {
                None
            };
            if !is_trailer && number.is_none() {
                continue;
            }
            let start = at + if is_trailer { 7 } else { 3 };
            let mut lexer = Lexer::new(input, start, true, left);
            let token = lexer.next_token();
            left = lexer.left;
            // Past what was read even if damaged, so that no byte is read twice.
            pos = lexer.pos.max(pos);
            let obj = match token {
                Ok(Some(Token::Obj(obj))) => obj,
                Err(err @ Error::LimitExceeded(_)) => return Err(err),
                _ => continue,
            };
            let Some(number) = number else {
                if let Obj::Dict(dict) = obj {
                    trailer.extend(dict);
                }
                continue;
            };
            lexer.skip_space();
            let obj = match obj {
                Obj::Dict(dict) if input[lexer.pos..].starts_with(b"stream") => {
                    let data = file.stream_data(&dict, lexer.pos + 6);
                    pos = data.end;
                    match dict.get(&b"Type"[..]).and_then(Obj::name) {
                        Some(b"ObjStm") => object_streams.push((at, dict.clone(), data.clone())),
                        // The dictionary of a cross-reference stream is a trailer.
                        Some(b"XRef") => trailer.extend(dict.clone()),
                        _ => {}
                    }
                    Obj::Stream(dict, data)
                }
                obj => obj,
            };
            file.insert(number, at, obj);
        }
        if trailer.contains_key(&b"Encrypt"[..]) {
            return Err(Error::UnsupportedFeature("pdf: encrypted file"));
        }
        for (at, dict, data) in object_streams {
            file.unpack(at, &dict, data, &mut left)?;
        }
        file.catalog = file
            .get(&trailer, "Root")
            .dict()
            .or_else(|| {
                // The trailer is missing or damaged: the last catalog of the file.
                let catalogs = file.objects.iter().filter_map(|(number, (at, obj))| {
                    let dict = obj.dict()?;
                    let named = dict.get(&b"Type"[..]).and_then(Obj::name) == Some(b"Catalog");
                    (named && dict.contains_key(&b"Pages"[..])).then_some((at, number, dict))
                });
                let last = catalogs.max_by_key(|&(at, number, _)| (at, number));
                last.map(|(.., dict)| dict)
            })
            .cloned()
            .ok_or(Error::Corrupt("pdf: no document catalog"))?;
        Ok(file)
    }

    fn insert(&mut self, number: u32, at: usize, obj: Obj) {
        let current = self.objects.entry(number).or_insert((at, Obj::Null));
        if current.0 <= at {
            *current = (at, obj);
        }
    }

    /// Where the data is of the stream whose keyword ends at `start`.
    fn stream_data(&self, dict: &Dict, mut start: usize) -> Range<usize> {
        let input = self.input;
        if input.get(start) == Some(&b'\r') {
            start += 1;
        }
        if input.get(start) == Some(&b'\n') {
            start += 1;
        }
        if let Some(Obj::Num(length)) = dict.get(&b"Length"[..]) {
            let end = start.saturating_add(*length as usize);
            let after = input.get(end..).unwrap_or_default();
            // A few at most: many streams can point at the same long run of them.
            let space = after.iter().take(16).take_while(|&&b| is_space(b)).count();
            if after[space..].starts_with(b"endstream") {
                return start..end;
            }
        }
        // shortcut: an indirect `Length` is not looked up, so data holding the word
        // `endstream` ends there; resolve the length after the scan if that ever matters.
        start..find(input, b"endstream", start).unwrap_or(input.len().max(start))
    }

    /// Adds the objects of an object stream.
    fn unpack(&mut self, at: usize, dict: &Dict, data: Range<usize>, left: &mut u64) -> Result<()> {
        const BAD: Error = Error::Corrupt("pdf: bad object stream");
        let bytes = self.data(dict, data)?;
        let number = |key| self.get(dict, key).num().map(|n| n as usize);
        let (count, first) = (number("N").ok_or(BAD)?, number("First").ok_or(BAD)?);
        let mut header = Lexer::new(&bytes, 0, false, *left);
        for _ in 0..count {
            let mut next = || match header.next_token()? {
                Some(Token::Obj(Obj::Num(n))) => Ok(n),
                _ => Err(BAD),
            };
            let (number, offset) = (next()? as u32, next()? as usize);
            let start = first.saturating_add(offset).min(bytes.len());
            let mut lexer = Lexer::new(&bytes, start, true, header.left);
            let token = lexer.next_token()?;
            header.left = lexer.left;
            if let Some(Token::Obj(obj)) = token {
                self.insert(number, at, obj);
            }
        }
        *left = header.left;
        Ok(())
    }

    /// `obj`, or what it refers to; a missing object is `Null`.
    pub(crate) fn resolve<'s>(&'s self, mut obj: &'s Obj) -> &'s Obj {
        for _ in 0..32 {
            let Obj::Ref(number) = obj else {
                return obj;
            };
            match self.objects.get(number) {
                Some((_, target)) => obj = target,
                None => break,
            }
        }
        &Obj::Null
    }

    /// The value of `key`, looked up if it is a reference; `Null` without one.
    pub(crate) fn get<'s>(&'s self, dict: &'s Dict, key: &str) -> &'s Obj {
        self.resolve(dict.get(key.as_bytes()).unwrap_or(&Obj::Null))
    }

    /// Counts `len` more bytes made from the input, which compression and
    /// repeated use can make far more than its size, against the input limit.
    pub(crate) fn spend(&self, len: usize) -> Result<()> {
        self.made.set(self.made.get().saturating_add(len));
        self.limits.check_input_len(self.made.get())
    }

    /// A stream's data without its filters.
    pub(crate) fn data(&self, dict: &Dict, data: Range<usize>) -> Result<Vec<u8>> {
        let one_or_many = |key| match self.get(dict, key) {
            Obj::Array(items) => items.iter().map(|item| self.resolve(item)).collect(),
            Obj::Null => Vec::new(),
            one => vec![one],
        };
        let (filters, params) = (one_or_many("Filter"), one_or_many("DecodeParms"));
        let mut bytes = self.input.get(data).unwrap_or_default().to_vec();
        self.spend(bytes.len())?;
        for (i, name) in filters.iter().enumerate() {
            let param = |key| {
                let params = params.get(i).and_then(|params| params.dict());
                params.and_then(|params| self.get(params, key).num())
            };
            let max = self.limits.max_input_bytes - self.made.get();
            let predicted = param("Predictor").is_some_and(|n| n > 1.0);
            bytes = match name.name() {
                Some(b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW") if predicted => {
                    return Err(Error::UnsupportedFeature("pdf: predictor on a text stream"));
                }
                Some(b"FlateDecode" | b"Fl") => filter::flate(&bytes, max)?,
                Some(b"LZWDecode" | b"LZW") => {
                    filter::lzw(&bytes, param("EarlyChange") != Some(0.0), max)?
                }
                Some(b"ASCII85Decode" | b"A85") => filter::ascii_85(&bytes)?,
                Some(b"ASCIIHexDecode" | b"AHx") => filter::ascii_hex(&bytes)?,
                Some(b"RunLengthDecode" | b"RL") => filter::run_length(&bytes, max)?,
                _ => return Err(Error::UnsupportedFeature("pdf: filter on a text stream")),
            };
            self.spend(bytes.len())?;
        }
        Ok(bytes)
    }
}
