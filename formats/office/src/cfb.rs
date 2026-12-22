//! Just enough of a compound file (MS-CFB, "OLE2"), the container of the Office
//! 97 to 2003 formats, to read a stream: a file system of sectors, each file a
//! chain of them.

use primateria_core::{Error, Result};

const MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
/// Sector numbers from here up are not sectors.
const SPECIAL: u32 = 0xFFFF_FFFA;
const NONE: u32 = u32::MAX;
/// Bytes of a directory entry, and of a sector of the small streams.
const ENTRY: usize = 128;
const SMALL: usize = 64;

pub(crate) fn u16_at(input: &[u8], at: usize) -> Option<u16> {
    let bytes = input.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

pub(crate) fn u32_at(input: &[u8], at: usize) -> Option<u32> {
    let bytes = input.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn numbers(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let number = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    bytes.chunks_exact(4).map(number)
}

pub(crate) struct Compound<'a> {
    input: &'a [u8],
    sector: usize,
    /// The sector after each.
    next: Vec<u32>,
    /// The same for the sectors of small streams, which are in one stream.
    next_small: Vec<u32>,
    small: Vec<u8>,
    /// Streams up to this long are small.
    cutoff: usize,
    directory: Vec<u8>,
}

const TRUNCATED: Error = Error::Corrupt("cfb: truncated file");
const LOOP: Error = Error::Corrupt("cfb: sector chain has no end");

impl<'a> Compound<'a> {
    pub(crate) fn open(input: &'a [u8]) -> Result<Self> {
        if !input.starts_with(&MAGIC) {
            return Err(Error::Corrupt("cfb: not a compound file"));
        }
        let field = |at: usize| u32_at(input, at).ok_or(TRUNCATED);
        let sector = match u16_at(input, 30) {
            Some(9) => 512,
            Some(12) => 4096,
            Some(_) => return Err(Error::Corrupt("cfb: bad sector size")),
            None => return Err(TRUNCATED),
        };
        let mut file = Self {
            input,
            sector,
            next: Vec::new(),
            next_small: Vec::new(),
            small: Vec::new(),
            cutoff: field(56)? as usize,
            directory: Vec::new(),
        };
        // Where the table of next sectors is: 109 sectors in the header, the
        // rest in a chain of sectors that end in the number of the next.
        let mut table: Vec<u32> = numbers(input.get(76..512).ok_or(TRUNCATED)?).collect();
        let (mut more, most) = (field(68)?, input.len() / sector + 1);
        for _ in 0..most {
            if more >= SPECIAL {
                break;
            }
            let part: Vec<u32> = numbers(file.at(more)?).collect();
            let (last, part) = part.split_last().ok_or(TRUNCATED)?;
            table.extend(part);
            more = *last;
        }
        for number in table.into_iter().filter(|&number| number < SPECIAL) {
            if file.next.len() > input.len() {
                return Err(Error::Corrupt("cfb: sector table larger than the file"));
            }
            let part = file.at(number)?;
            file.next.extend(numbers(part));
        }
        file.directory = file.chain(field(48)?)?;
        file.next_small = numbers(&file.chain(field(60)?)?).collect();
        // The first entry is the root, whose stream holds the small ones.
        if let Some(start) = u32_at(&file.directory, 116) {
            file.small = file.chain(start)?;
        }
        Ok(file)
    }

    /// Sector `number`; the last of a file may be cut short.
    fn at(&self, number: u32) -> Result<&'a [u8]> {
        let start = (number as usize + 1).checked_mul(self.sector);
        let start = start.filter(|&start| start < self.input.len());
        let start = start.ok_or(TRUNCATED)?;
        let end = (start + self.sector).min(self.input.len());
        Ok(&self.input[start..end])
    }

    /// The sectors from `start` on, joined.
    fn chain(&self, start: u32) -> Result<Vec<u8>> {
        let (mut out, mut number) = (Vec::new(), start);
        while number < SPECIAL {
            if out.len() > self.input.len() {
                return Err(LOOP);
            }
            out.extend_from_slice(self.at(number)?);
            number = *self.next.get(number as usize).unwrap_or(&NONE);
        }
        Ok(out)
    }

    /// The directory entries right under the root: not those of documents
    /// embedded in this one, which have streams of the same names.
    fn entries(&self) -> Vec<&[u8]> {
        let entry = |number: u32| {
            let start = (number as usize).checked_mul(ENTRY)?;
            self.directory.get(start..start.checked_add(ENTRY)?)
        };
        let mut seen = vec![false; self.directory.len() / ENTRY];
        let mut out = Vec::new();
        let mut open: Vec<u32> = entry(0)
            .and_then(|root| u32_at(root, 76))
            .into_iter()
            .collect();
        while let Some(number) = open.pop() {
            let Some(entry) = entry(number) else { continue };
            if std::mem::replace(&mut seen[number as usize], true) {
                continue;
            }
            out.push(entry);
            open.extend(numbers(&entry[68..76]));
        }
        out
    }

    fn entry(&self, name: &str) -> Option<&[u8]> {
        const STREAM: u8 = 2;
        self.entries().into_iter().find(|entry| {
            // Up to 32 UTF-16 units with the zero that ends them.
            let units = entry[..64]
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]));
            entry[66] == STREAM && units.take_while(|&unit| unit != 0).eq(name.encode_utf16())
        })
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.entry(name).is_some()
    }

    /// The stream `name`, or `None` when there is none.
    pub(crate) fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let Some(entry) = self.entry(name) else {
            return Ok(None);
        };
        let start = u32_at(entry, 116).expect("in the entry");
        let size = u32_at(entry, 120).expect("in the entry") as usize;
        let mut out = Vec::new();
        if size >= self.cutoff {
            out = self.chain(start)?;
        } else {
            let mut number = start;
            while number < SPECIAL && out.len() < size {
                if out.len() > self.small.len() {
                    return Err(LOOP);
                }
                let at = (number as usize).checked_mul(SMALL).ok_or(TRUNCATED)?;
                let end = (at + SMALL).min(self.small.len());
                out.extend_from_slice(self.small.get(at..end).ok_or(TRUNCATED)?);
                number = *self.next_small.get(number as usize).unwrap_or(&NONE);
            }
        }
        if out.len() < size {
            return Err(TRUNCATED);
        }
        out.truncate(size);
        Ok(Some(out))
    }
}
