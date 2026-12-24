//! XLS workbooks (MS-XLS, the BIFF8 of Excel 97 to 2003) into data, as XLSX.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use crate::cfb::{u16_at, u32_at, Compound};
use crate::xlsx::{
    count_text, is_builtin_date, is_date_code, records, serial_date, workbook_value, Owned,
};

/// Decodes the values Excel saved, in the shape `XlsxDecoder` gives: a sheet is
/// a list of maps keyed by its first row, several sheets a map by name. A whole
/// number is an `Int`, as the format does not tell `5` from `5.0`.
///
/// Errors: `Corrupt("cfb: ...")`/`Corrupt("xls: ...")` for a damaged file;
/// `UnsupportedFeature` for an encrypted workbook, one of Excel 5 or 95, and a
/// duplicate column name; `LimitExceeded("office: repeated column names")` and
/// `LimitExceeded("office: cell text")`, as XLSX.
#[derive(Debug, Default, Clone, Copy)]
pub struct XlsDecoder;

const TRUNCATED: Error = Error::Corrupt("xls: truncated record");
const OLD: Error = Error::UnsupportedFeature("xls: workbook older than Excel 97");

/// Record types.
const FORMULA: u16 = 0x0006;
const EOF: u16 = 0x000A;
const DATE_1904: u16 = 0x0022;
const FILE_PASS: u16 = 0x002F;
const CONTINUE: u16 = 0x003C;
const BOUND_SHEET: u16 = 0x0085;
const MUL_RK: u16 = 0x00BD;
const R_STRING: u16 = 0x00D6;
const XF: u16 = 0x00E0;
const SST: u16 = 0x00FC;
const LABEL_SST: u16 = 0x00FD;
const NUMBER: u16 = 0x0203;
const LABEL: u16 = 0x0204;
const BOOL_ERR: u16 = 0x0205;
const STRING: u16 = 0x0207;
const RK: u16 = 0x027E;
const FORMAT: u16 = 0x041E;
const BOF: u16 = 0x0809;

impl Decoder for XlsDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let file = Compound::open(input)?;
        let Some(stream) = file.read("Workbook")? else {
            return Err(match file.contains("Book") {
                true => OLD,
                false => Error::Corrupt("xls: no workbook"),
            });
        };
        let book = Book::read(&stream)?;
        let (mut nodes, mut copied, mut out) = (1, 0, Vec::new());
        for (name, start) in &book.sheets {
            let rows = book.sheet(&stream, *start, limits, &mut nodes, &mut copied)?;
            let duplicate = Error::UnsupportedFeature("xls: duplicate column name");
            if let Some(rows) = records(rows, duplicate, limits, &mut nodes, &mut copied)? {
                out.push((Cow::Owned(name.clone()), rows));
            }
        }
        Ok(Object::Data(workbook_value(out, limits)?))
    }
}

/// The records of a stream from `at` on.
struct Records<'s> {
    stream: &'s [u8],
    at: usize,
}

impl<'s> Records<'s> {
    fn next(&mut self) -> Option<(u16, &'s [u8])> {
        let kind = u16_at(self.stream, self.at)?;
        let len = usize::from(u16_at(self.stream, self.at + 2)?);
        let data = self.stream.get(self.at + 4..self.at + 4 + len)?;
        self.at += 4 + len;
        Some((kind, data))
    }

    /// The data of a record and of the `CONTINUE` records after it.
    fn continued(&mut self, data: &'s [u8]) -> Text<'s> {
        let mut parts = vec![data];
        while u16_at(self.stream, self.at) == Some(CONTINUE) {
            let Some((_, data)) = self.next() else { break };
            parts.push(data);
        }
        Text {
            parts,
            part: 0,
            at: 0,
        }
    }
}

/// Strings over the records they were split between.
struct Text<'s> {
    parts: Vec<&'s [u8]>,
    part: usize,
    at: usize,
}

impl Text<'_> {
    fn byte(&mut self) -> Result<u8> {
        loop {
            let part = self.parts.get(self.part).ok_or(TRUNCATED)?;
            if let Some(&byte) = part.get(self.at) {
                self.at += 1;
                return Ok(byte);
            }
            (self.part, self.at) = (self.part + 1, 0);
        }
    }

    fn short(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn long(&mut self) -> Result<u32> {
        Ok(u32::from(self.short()?) | u32::from(self.short()?) << 16)
    }

    fn skip(&mut self, mut count: usize) -> Result<()> {
        while count > 0 {
            let part = self.parts.get(self.part).ok_or(TRUNCATED)?;
            let step = count.min(part.len() - self.at);
            (self.at, count) = (self.at + step, count - step);
            if count > 0 {
                (self.part, self.at) = (self.part + 1, 0);
            }
        }
        Ok(())
    }

    /// `count` characters, one byte each unless `wide`. Where a record ends
    /// amid them, the next starts by saying again which.
    fn chars(&mut self, count: usize, mut wide: bool) -> Result<String> {
        let mut units = Vec::new();
        for _ in 0..count {
            while self.parts.get(self.part).ok_or(TRUNCATED)?.len() == self.at {
                (self.part, self.at) = (self.part + 1, 0);
                wide = self.byte()? & 1 != 0;
            }
            units.push(match wide {
                true => self.short()?,
                false => u16::from(self.byte()?),
            });
        }
        Ok(String::from_utf16_lossy(&units))
    }

    /// A string with its length, and formatting that is skipped.
    fn string(&mut self) -> Result<String> {
        let count = usize::from(self.short()?);
        self.after_length(count)
    }

    fn after_length(&mut self, count: usize) -> Result<String> {
        let flags = self.byte()?;
        let runs = if flags & 8 != 0 { self.short()? } else { 0 };
        let phonetic = if flags & 4 != 0 { self.long()? } else { 0 };
        let text = self.chars(count, flags & 1 != 0)?;
        self.skip(4 * usize::from(runs) + phonetic as usize)?;
        Ok(text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Number,
    Date,
    Bool,
}

impl Shown {
    fn by_code(code: &str) -> Shown {
        // As LibreOffice writes `true` and `false`, in its own language:
        // `"TRUE";"TRUE";"FALSE"`, for numbers above, below and at zero.
        if let [above, below, zero] = code.split(';').collect::<Vec<_>>()[..] {
            if above == below && above.starts_with('"') && zero.starts_with('"') {
                return Shown::Bool;
            }
        }
        match is_date_code(code) {
            true => Shown::Date,
            false => Shown::Number,
        }
    }
}

#[derive(Default)]
struct Book {
    /// Names, and where in the stream each starts.
    sheets: Vec<(String, usize)>,
    strings: Vec<String>,
    /// What each cell format shows a number as.
    formats: Vec<Shown>,
    date1904: bool,
}

/// `Workbook` streams of Excel 97 and later start with this version.
fn check_version(data: &[u8]) -> Result<()> {
    match u16_at(data, 0) {
        Some(0x0600) => Ok(()),
        Some(_) => Err(OLD),
        None => Err(TRUNCATED),
    }
}

impl Book {
    fn read(stream: &[u8]) -> Result<Book> {
        let mut records = Records { stream, at: 0 };
        match records.next() {
            Some((BOF, data)) => check_version(data)?,
            _ => return Err(Error::Corrupt("xls: no start of workbook")),
        }
        let mut book = Book::default();
        let (mut codes, mut formats) = (HashMap::new(), Vec::new());
        loop {
            // The globals end before the first sheet.
            let (kind, data) = records.next().ok_or(TRUNCATED)?;
            match kind {
                EOF => break,
                FILE_PASS => return Err(Error::UnsupportedFeature("xls: encrypted workbook")),
                DATE_1904 => book.date1904 = u16_at(data, 0) == Some(1),
                BOUND_SHEET => {
                    const WORKSHEET: u8 = 0;
                    let start = u32_at(data, 0).ok_or(TRUNCATED)?;
                    let mut text = records.continued(data);
                    text.skip(5)?;
                    let kind = text.byte()?;
                    let count = usize::from(text.byte()?);
                    let name = text.after_length(count)?;
                    if kind == WORKSHEET {
                        book.sheets.push((name, start as usize));
                    }
                }
                FORMAT => {
                    let id = u16_at(data, 0).ok_or(TRUNCATED)?;
                    let mut text = records.continued(data);
                    text.skip(2)?;
                    codes.insert(id, Shown::by_code(&text.string()?));
                }
                XF => formats.push(u16_at(data, 2).ok_or(TRUNCATED)?),
                SST => {
                    let mut text = records.continued(data);
                    text.skip(4)?;
                    for _ in 0..text.long()? {
                        book.strings.push(text.string()?);
                    }
                }
                _ => {}
            }
        }
        let shown = |id: &u16| match codes.get(id) {
            Some(&shown) => shown,
            None if is_builtin_date(u32::from(*id)) => Shown::Date,
            None => Shown::Number,
        };
        book.formats = formats.iter().map(shown).collect();
        Ok(book)
    }

    fn sheet(
        &self,
        stream: &[u8],
        start: usize,
        limits: &Limits,
        nodes: &mut u64,
        copied: &mut usize,
    ) -> Result<Vec<Vec<(u32, Owned)>>> {
        let mut records = Records { stream, at: start };
        match records.next() {
            Some((BOF, data)) => check_version(data)?,
            _ => return Err(Error::Corrupt("xls: no start of sheet")),
        }
        let mut rows: BTreeMap<u16, Vec<(u32, Owned)>> = BTreeMap::new();
        // A formula whose text comes in a later record.
        let mut pending = None;
        // Charts on the sheet are sheets of their own inside it.
        let mut depth = 1;
        while depth > 0 {
            let (kind, data) = records.next().ok_or(TRUNCATED)?;
            match kind {
                BOF => depth += 1,
                EOF => depth -= 1,
                _ => {}
            }
            if depth > 1 {
                continue;
            }
            let short = |at: usize| u16_at(data, at).ok_or(TRUNCATED);
            let float = |at: usize| {
                let bytes = data.get(at..at + 8).ok_or(TRUNCATED)?;
                Ok::<f64, Error>(f64::from_le_bytes(bytes.try_into().expect("eight bytes")))
            };
            let mut cell = |row: u16, col: u16, value: Value<'_>| {
                *nodes += 1;
                limits.check_data_nodes(*nodes)?;
                count_text(&value, 1, copied, limits)?;
                let row = rows.entry(row).or_default();
                row.push((u32::from(col), value.into_owned()));
                Ok::<(), Error>(())
            };
            match kind {
                LABEL_SST => {
                    let index = u32_at(data, 6).ok_or(TRUNCATED)? as usize;
                    if let Some(text) = self.strings.get(index) {
                        cell(short(0)?, short(2)?, Value::String(Cow::Borrowed(text)))?;
                    }
                }
                LABEL | R_STRING => {
                    let (row, col) = (short(0)?, short(2)?);
                    let mut text = records.continued(data);
                    text.skip(6)?;
                    cell(row, col, string(text.string()?))?;
                }
                NUMBER => cell(short(0)?, short(2)?, self.number(float(6)?, short(4)?))?,
                RK => {
                    let number = rk(u32_at(data, 6).ok_or(TRUNCATED)?);
                    cell(short(0)?, short(2)?, self.number(number, short(4)?))?;
                }
                MUL_RK => {
                    let (row, first) = (short(0)?, short(2)?);
                    // The last two bytes are the last column.
                    let numbers = data[4..].chunks_exact(6);
                    for (col, number) in (first..=u16::MAX).zip(numbers) {
                        let format = u16::from_le_bytes([number[0], number[1]]);
                        let number = rk(u32_at(number, 2).expect("six bytes"));
                        cell(row, col, self.number(number, format))?;
                    }
                }
                BOOL_ERR => {
                    let (&value, &error) = data.get(6).zip(data.get(7)).ok_or(TRUNCATED)?;
                    cell(short(0)?, short(2)?, bool_or_error(value, error != 0))?;
                }
                FORMULA => {
                    pending = None;
                    let (row, col) = (short(0)?, short(2)?);
                    if short(12)? != 0xFFFF {
                        cell(row, col, self.number(float(6)?, short(4)?))?;
                        continue;
                    }
                    match data[6] {
                        0 => pending = Some((row, col)),
                        kind @ (1 | 2) => cell(row, col, bool_or_error(data[8], kind == 2))?,
                        _ => cell(row, col, string(String::new()))?,
                    }
                }
                STRING => {
                    if let Some((row, col)) = pending.take() {
                        let text = records.continued(data).string()?;
                        cell(row, col, string(text))?;
                    }
                }
                _ => {}
            }
        }
        Ok(rows.into_values().collect())
    }

    fn number(&self, number: f64, format: u16) -> Owned {
        match self.formats.get(usize::from(format)) {
            Some(Shown::Bool) => return Value::Bool(number != 0.0),
            Some(Shown::Date) => {
                if let Some(date) = serial_date(number, self.date1904) {
                    return Value::DateTime(Cow::Owned(date));
                }
            }
            _ => {}
        }
        // Whole numbers are exact up to here.
        const EXACT: f64 = 9_007_199_254_740_992.0;
        match number.fract() == 0.0 && number.abs() <= EXACT {
            true => Value::Int(number as i64),
            false => Value::Float(number),
        }
    }
}

fn string(text: String) -> Owned {
    Value::String(Cow::Owned(text))
}

/// A number in 30 bits: the upper ones of a float or an integer, perhaps to be
/// divided by 100.
fn rk(bits: u32) -> f64 {
    let number = match bits & 2 != 0 {
        true => f64::from(bits as i32 >> 2),
        false => f64::from_bits(u64::from(bits & !3) << 32),
    };
    if bits & 1 != 0 {
        number / 100.0
    } else {
        number
    }
}

fn bool_or_error(value: u8, error: bool) -> Owned {
    if !error {
        return Value::Bool(value != 0);
    }
    let text = match value {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        _ => "#N/A",
    };
    Value::String(Cow::Borrowed(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_numbers() {
        // The examples of MS-XLS 2.5.217 and Microsoft's older BIFF notes.
        assert_eq!(rk(0x3FF0_0000), 1.0);
        assert_eq!(rk(0x3FF0_0001), 0.01);
        assert_eq!(rk(0x004B_5646), 1_234_321.0);
        assert_eq!(rk(0x004B_5647), 12_343.21);
        assert_eq!(rk((-5i32 as u32) << 2 | 2), -5.0);
    }

    #[test]
    fn a_string_goes_on_in_the_next_record_in_its_own_width() {
        let parts: Vec<&[u8]> = vec![&[4, 0, 0, b'a', b'b'], &[1, 0x44, 0x04, b'c', 0]];
        let (part, at) = (0, 0);
        assert_eq!(Text { parts, part, at }.string().unwrap(), "abфc");
    }
}
