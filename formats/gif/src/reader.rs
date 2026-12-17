//! Bounds-checked byte cursor with GIF data sub-block helpers.

use primateria_core::{Error, Result};

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    #[cfg(test)]
    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub(crate) fn take(&mut self, len: usize, error: &'static str) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).ok_or(Error::Corrupt(error))?;
        let slice = self.data.get(self.pos..end).ok_or(Error::Corrupt(error))?;
        self.pos = end;
        Ok(slice)
    }

    pub(crate) fn byte(&mut self, error: &'static str) -> Result<u8> {
        Ok(self.take(1, error)?[0])
    }

    pub(crate) fn u16_le(&mut self, error: &'static str) -> Result<u16> {
        let bytes = self.take(2, error)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub(crate) fn read_sub_blocks(&mut self, error: &'static str) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let len = usize::from(self.byte(error)?);
            if len == 0 {
                break;
            }
            out.extend_from_slice(self.take(len, error)?);
        }
        Ok(out)
    }

    pub(crate) fn skip_sub_blocks(&mut self, error: &'static str) -> Result<()> {
        loop {
            let len = usize::from(self.byte(error)?);
            if len == 0 {
                break;
            }
            self.take(len, error)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_is_bounds_checked() {
        let mut reader = Reader::new(b"abc");
        assert_eq!(reader.take(3, "gif: truncated block").unwrap(), b"abc");
        assert!(matches!(
            Reader::new(b"ab").take(3, "gif: truncated block"),
            Err(Error::Corrupt("gif: truncated block"))
        ));
    }

    #[test]
    fn reads_little_endian_u16() {
        let mut reader = Reader::new(&[0x34, 0x12]);
        assert_eq!(reader.u16_le("gif: truncated block").unwrap(), 0x1234);
    }

    #[test]
    fn collects_sub_blocks_until_terminator() {
        let mut reader = Reader::new(&[3, 1, 2, 3, 2, 4, 5, 0, 0xFF]);
        assert_eq!(
            reader.read_sub_blocks("gif: truncated block").unwrap(),
            vec![1, 2, 3, 4, 5]
        );
        assert_eq!(reader.remaining(), 1);
    }

    #[test]
    fn rejects_truncated_sub_block() {
        let mut reader = Reader::new(&[4, 1, 2]);
        assert!(matches!(
            reader.read_sub_blocks("gif: truncated block"),
            Err(Error::Corrupt("gif: truncated block"))
        ));
    }
}
