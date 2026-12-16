//! The document IR: a tree of blocks and inlines, the common ground of
//! Markdown and HTML. It follows the CommonMark model. Raw HTML has no
//! node: decoders keep it as text, so no encoder passes it through.

/// A document: its blocks in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// `level` is 1 to 6.
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    ThematicBreak,
    Quote(Vec<Block>),
    /// `start` is the first number of an ordered list, `None` for a bullet
    /// list. A tight list has no blank lines between its items, and its
    /// paragraphs render without `<p>`.
    List {
        start: Option<u64>,
        tight: bool,
        items: Vec<Vec<Block>>,
    },
    /// `info` is the text after an opening fence, `""` for indented code.
    Code {
        info: String,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Inline {
    Text(String),
    Code(String),
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Link {
        url: String,
        title: String,
        content: Vec<Inline>,
    },
    Image {
        url: String,
        title: String,
        alt: Vec<Inline>,
    },
    /// A line ending inside a paragraph.
    SoftBreak,
    /// A line ending that forces a break: two spaces or a backslash before it.
    HardBreak,
}
