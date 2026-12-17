//! The document IR: a tree of blocks and inlines, the common ground of
//! Markdown and HTML. It follows the CommonMark model. Raw HTML has no
//! node: decoders keep it as text, so no encoder passes it through.

/// A document: its blocks in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    /// Top-level blocks in reading order.
    pub blocks: Vec<Block>,
}

/// A block-level element.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Block {
    /// A paragraph.
    Paragraph(Vec<Inline>),
    /// `level` is 1 to 6.
    Heading {
        /// 1 to 6.
        level: u8,
        /// The heading text.
        content: Vec<Inline>,
    },
    /// A thematic break (`---`).
    ThematicBreak,
    /// A block quote.
    Quote(Vec<Block>),
    /// `start` is the first number of an ordered list, `None` for a bullet
    /// list. A tight list has no blank lines between its items, and its
    /// paragraphs render without `<p>`.
    List {
        /// First number of an ordered list; `None` for a bullet list.
        start: Option<u64>,
        /// No blank lines between the items.
        tight: bool,
        /// Each item's blocks.
        items: Vec<Vec<Block>>,
    },
    /// `info` is the text after an opening fence, `""` for indented code.
    Code {
        /// Text after the opening fence; `""` for indented code.
        info: String,
        /// The code, as written.
        text: String,
    },
}

/// An element inside a paragraph or heading.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Inline {
    /// Plain text.
    Text(String),
    /// A code span.
    Code(String),
    /// Emphasis (`*a*`).
    Emphasis(Vec<Inline>),
    /// Strong emphasis (`**a**`).
    Strong(Vec<Inline>),
    /// A link.
    Link {
        /// The destination.
        url: String,
        /// The title; `""` when there is none.
        title: String,
        /// The link text.
        content: Vec<Inline>,
    },
    /// An image.
    Image {
        /// The image address.
        url: String,
        /// The title; `""` when there is none.
        title: String,
        /// The alternative text.
        alt: Vec<Inline>,
    },
    /// A line ending inside a paragraph.
    SoftBreak,
    /// A line ending that forces a break: two spaces or a backslash before it.
    HardBreak,
}
