//! The boxes of a HEIF file (ISO/IEC 23008-12) that lead to a still image: its
//! items, where their bytes are, how they refer to each other and what their
//! properties are.

use std::borrow::Cow;
use std::collections::HashMap;

use primateria_core::{Error, Result};

type Kind = [u8; 4];

const TRUNCATED: Error = Error::Corrupt("heic: truncated box");

/// Reads fields from the front.
pub(crate) struct Fields<'a>(pub(crate) &'a [u8]);

impl<'a> Fields<'a> {
    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len).ok_or(TRUNCATED)?;
        self.0 = rest;
        Ok(taken)
    }

    /// A number of `len` bytes, at most 8.
    pub(crate) fn uint(&mut self, len: usize) -> Result<u64> {
        let bytes = self.take(len)?;
        Ok(bytes
            .iter()
            .fold(0, |value, byte| value << 8 | u64::from(*byte)))
    }

    /// The identifier of an item, which some boxes have in two sizes.
    fn id(&mut self, is_long: bool) -> Result<u32> {
        Ok(self.uint(if is_long { 4 } else { 2 })? as u32)
    }

    /// The version and flags that many boxes start with.
    fn version(&mut self) -> Result<(u8, u32)> {
        let word = self.uint(4)? as u32;
        Ok(((word >> 24) as u8, word & 0xff_ffff))
    }

    /// The next box: what it is and what it holds.
    fn next_box(&mut self) -> Result<Option<(Kind, Fields<'a>)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let size = self.uint(4)?;
        let kind = self.take(4)?.try_into().map_err(|_| TRUNCATED)?;
        let len = match size {
            0 => self.0.len() as u64,
            1 => self.uint(8)?.checked_sub(16).ok_or(TRUNCATED)?,
            _ => size.checked_sub(8).ok_or(TRUNCATED)?,
        };
        let body = self.take(usize::try_from(len).map_err(|_| TRUNCATED)?)?;
        Ok(Some((kind, Fields(body))))
    }
}

/// Where the bytes of an item are.
struct Place {
    in_idat: bool,
    /// Start and length of each piece; a length of 0 is all there is.
    pieces: Vec<(u64, u64)>,
}

/// A property of an item: what it is, its bytes, and whether an image is wrong
/// without it.
#[derive(Clone, Copy)]
pub(crate) struct Property<'a> {
    pub(crate) kind: Kind,
    pub(crate) data: &'a [u8],
    pub(crate) is_essential: bool,
}

#[derive(Default)]
pub(crate) struct File<'a> {
    input: &'a [u8],
    idat: &'a [u8],
    /// The item to show.
    pub(crate) primary: u32,
    /// In the order of the file.
    items: Vec<(u32, Kind)>,
    places: HashMap<u32, Place>,
    /// What an item refers to, and in which way.
    references: Vec<(Kind, u32, Vec<u32>)>,
    properties: HashMap<u32, Vec<Property<'a>>>,
}

impl<'a> File<'a> {
    pub(crate) fn read(input: &'a [u8]) -> Result<Self> {
        let mut file = File {
            input,
            ..File::default()
        };
        let mut top = Fields(input);
        let mut meta = loop {
            match top.next_box()? {
                Some((kind, body)) if &kind == b"meta" => break body,
                Some(_) => {}
                None => return Err(Error::Corrupt("heic: no meta box")),
            }
        };
        meta.version()?;
        while let Some((kind, mut body)) = meta.next_box()? {
            match &kind {
                b"pitm" => {
                    let (version, _) = body.version()?;
                    file.primary = body.id(version > 0)?;
                }
                b"iinf" => file.read_items(body)?,
                b"iloc" => file.read_places(body)?,
                b"iref" => file.read_references(body)?,
                b"iprp" => file.read_properties(body)?,
                b"idat" => file.idat = body.0,
                _ => {}
            }
        }
        Ok(file)
    }

    fn read_items(&mut self, mut body: Fields<'a>) -> Result<()> {
        let (version, _) = body.version()?;
        body.uint(if version == 0 { 2 } else { 4 })?;
        while let Some((kind, mut body)) = body.next_box()? {
            let (version, _) = body.version()?;
            // Before version 2 an item has no type, and is no image.
            if &kind == b"infe" && version >= 2 {
                let id = body.id(version > 2)?;
                body.take(2)?;
                let kind = body.take(4)?.try_into().map_err(|_| TRUNCATED)?;
                self.items.push((id, kind));
            }
        }
        Ok(())
    }

    fn read_places(&mut self, mut body: Fields<'a>) -> Result<()> {
        let (version, _) = body.version()?;
        let sizes = body.uint(2)? as usize;
        let [offset, length, base, index] = [12, 8, 4, 0].map(|shift| sizes >> shift & 15);
        if version > 2 || [offset, length, base, index].iter().any(|size| *size > 8) {
            return Err(Error::Corrupt("heic: bad item locations"));
        }
        let count = body.id(version == 2)?;
        for _ in 0..count {
            let id = body.id(version == 2)?;
            let method = match version {
                0 => 0,
                _ => body.uint(2)? & 15,
            };
            body.take(2)?;
            let start = body.uint(base)?;
            let mut pieces = Vec::new();
            for _ in 0..body.uint(2)? {
                if version > 0 {
                    body.take(index)?;
                }
                let start = start.saturating_add(body.uint(offset)?);
                pieces.push((start, body.uint(length)?));
            }
            // Bytes of another file, or of another item.
            if method < 2 {
                let in_idat = method == 1;
                self.places.insert(id, Place { in_idat, pieces });
            }
        }
        Ok(())
    }

    fn read_references(&mut self, mut body: Fields<'a>) -> Result<()> {
        let (version, _) = body.version()?;
        while let Some((kind, mut body)) = body.next_box()? {
            let from = body.id(version > 0)?;
            let count = body.uint(2)?;
            let to: Result<_> = (0..count).map(|_| body.id(version > 0)).collect();
            self.references.push((kind, from, to?));
        }
        Ok(())
    }

    fn read_properties(&mut self, mut body: Fields<'a>) -> Result<()> {
        let mut all = Vec::new();
        while let Some((kind, mut body)) = body.next_box()? {
            if &kind == b"ipco" {
                while let Some((kind, body)) = body.next_box()? {
                    all.push((kind, body.0));
                }
            } else if &kind == b"ipma" {
                let (version, flags) = body.version()?;
                for _ in 0..body.uint(4)? {
                    let id = body.id(version > 0)?;
                    for _ in 0..body.uint(1)? {
                        let (index, is_essential) = match flags & 1 {
                            0 => {
                                let byte = body.uint(1)?;
                                (byte & 0x7f, byte & 0x80 != 0)
                            }
                            _ => {
                                let word = body.uint(2)?;
                                (word & 0x7fff, word & 0x8000 != 0)
                            }
                        };
                        // The first is number 1; 0 is none.
                        let Some(index) = (index as usize).checked_sub(1) else {
                            continue;
                        };
                        let (kind, data) = *all
                            .get(index)
                            .ok_or(Error::Corrupt("heic: missing property"))?;
                        self.properties.entry(id).or_default().push(Property {
                            kind,
                            data,
                            is_essential,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn kind(&self, id: u32) -> Option<Kind> {
        let item = self.items.iter().find(|item| item.0 == id)?;
        Some(item.1)
    }

    pub(crate) fn properties(&self, id: u32) -> &[Property<'a>] {
        self.properties.get(&id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn property(&self, id: u32, kind: &Kind) -> Option<&'a [u8]> {
        let mut all = self.properties(id).iter();
        Some(all.find(|property| property.kind == *kind)?.data)
    }

    /// What `from` refers to in the way `kind`.
    pub(crate) fn references(&self, kind: &Kind, from: u32) -> &[u32] {
        let mut all = self.references.iter();
        all.find(|reference| reference.0 == *kind && reference.1 == from)
            .map_or(&[], |reference| &reference.2)
    }

    /// The items that refer to `to` in the way `kind`.
    pub(crate) fn referring(&self, kind: Kind, to: u32) -> impl Iterator<Item = u32> + '_ {
        let all = self.references.iter();
        all.filter(move |reference| reference.0 == kind && reference.2.contains(&to))
            .map(|reference| reference.1)
    }

    /// Whether the data of `items` adds up to more than the file and a little,
    /// so that they share it. A small file could keep a decoder busy for long
    /// that way.
    pub(crate) fn is_shared(&self, items: &[u32]) -> bool {
        let len = |id: &u32| {
            let config = self.property(*id, b"hvcC").map_or(0, <[u8]>::len) as u64;
            let pieces = self.places.get(id).map_or(&[][..], |place| &place.pieces);
            // All there is.
            let whole = |len: u64| {
                if len == 0 {
                    self.input.len() as u64
                } else {
                    len
                }
            };
            let lens = pieces.iter().map(|piece| whole(piece.1));
            lens.fold(config, u64::saturating_add)
        };
        let total = items.iter().map(len).fold(0, u64::saturating_add);
        total > self.input.len() as u64 + (1 << 20)
    }

    /// The bytes of an item.
    pub(crate) fn data(&self, id: u32) -> Result<Cow<'a, [u8]>> {
        let place = self
            .places
            .get(&id)
            .ok_or(Error::Corrupt("heic: item without data"))?;
        let source = match place.in_idat {
            true => self.idat,
            false => self.input,
        };
        let piece = |&(start, len): &(u64, u64)| {
            let rest = source.get(usize::try_from(start).ok()?..)?;
            match len {
                0 => Some(rest),
                _ => rest.get(..usize::try_from(len).ok()?),
            }
        };
        let missing = Error::Corrupt("heic: truncated item");
        if let [one] = &place.pieces[..] {
            return piece(one).map(Cow::Borrowed).ok_or(missing);
        }
        let mut data = Vec::new();
        for one in &place.pieces {
            let bytes = piece(one).ok_or(Error::Corrupt("heic: truncated item"))?;
            // Pieces that overlap could make far more than the file has.
            if data.len() + bytes.len() > source.len() {
                return Err(missing);
            }
            data.extend_from_slice(bytes);
        }
        Ok(Cow::Owned(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_share_no_more_than_a_little() {
        let input = vec![0; 2 << 20];
        let place = Place {
            in_idat: false,
            pieces: vec![(0, 1 << 20)],
        };
        let file = File {
            input: &input,
            places: HashMap::from([(1, place)]),
            ..File::default()
        };
        assert!(!file.is_shared(&[1; 3]));
        assert!(file.is_shared(&[1; 4]));
    }
}
