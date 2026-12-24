/// A font: its tables, as an OpenType file holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Font {
    /// `0x00010000` or `true` for TrueType outlines, `OTTO` for CFF.
    pub flavor: [u8; 4],
    /// Each table's tag and bytes, by tag.
    pub tables: Vec<([u8; 4], Vec<u8>)>,
}

impl Font {
    /// A font of these tables, which it sorts by tag.
    pub fn new(flavor: [u8; 4], mut tables: Vec<([u8; 4], Vec<u8>)>) -> Self {
        tables.sort_by_key(|(tag, _)| *tag);
        Font { flavor, tables }
    }

    /// The bytes of the table named `tag`, such as `b"glyf"`.
    pub fn table(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        let (_, bytes) = self.tables.iter().find(|(name, _)| name == tag)?;
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_and_found_by_tag() {
        let tables = vec![(*b"head", vec![1]), (*b"OS/2", vec![2]), (*b"cmap", vec![])];
        let font = Font::new(*b"OTTO", tables);
        let tags: Vec<_> = font.tables.iter().map(|(tag, _)| tag).collect();
        assert_eq!(tags, [b"OS/2", b"cmap", b"head"]);
        assert_eq!(font.table(b"head"), Some(&[1][..]));
        assert_eq!(font.table(b"glyf"), None);
    }
}
