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
    /// A table.
    Table(Table),
}

/// A table, row by row. Rows may hold different numbers of cells: a missing
/// cell is empty. Decoders do not pad short rows, which would let a wide row
/// times many short ones take quadratic memory. A cell holds inline content
/// only: its paragraphs and lines are joined by hard breaks, and a table inside
/// it is only its text.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Table {
    /// The first row is a header row.
    pub header: bool,
    /// Each column's alignment; a column past the end has none.
    pub align: Vec<Option<Align>>,
    /// Each row's cells, each cell's content. Every cell that a span covers is
    /// here, empty.
    pub rows: Vec<Vec<Vec<Inline>>>,
    /// The merged cells.
    pub spans: Vec<Span>,
}

/// Where the text of a column goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Align {
    /// To the left.
    Left,
    /// In the middle.
    Center,
    /// To the right.
    Right,
}

/// `rows` by `columns` cells shown as one, from the cell at `row` and `column`,
/// both counted from 0 in [`Table::rows`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// The row of the first cell.
    pub row: usize,
    /// The column of the first cell.
    pub column: usize,
    /// How many rows it goes over.
    pub rows: usize,
    /// How many columns it goes over.
    pub columns: usize,
}

/// What a cell of [`Table::rows`] is once the spans apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// A cell of its own, over this many rows and columns: 1 and 1 when not
    /// merged.
    Cell {
        /// How many rows it goes over.
        rows: usize,
        /// How many columns it goes over.
        columns: usize,
    },
    /// Part of the merged cell above it or before it.
    Covered,
}

impl Slot {
    pub(crate) const ONE: Slot = Slot::Cell {
        rows: 1,
        columns: 1,
    };
}

impl Table {
    /// A table with no alignment and no merged cell.
    pub fn new(header: bool, rows: Vec<Vec<Vec<Inline>>>) -> Self {
        Table {
            header,
            rows,
            ..Table::default()
        }
    }

    /// The longest row's length.
    pub fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// What each cell of `rows` is, in the same shape, for encoders that can
    /// merge cells.
    ///
    /// A span counts when `rows` has all of its cells, only the first of them has
    /// content, and none is in an earlier span that counts. Any other is ignored,
    /// and its cells are cells of their own.
    pub fn grid(&self) -> Vec<Vec<Slot>> {
        let row = |row: &Vec<Vec<Inline>>| vec![Slot::ONE; row.len()];
        let mut grid: Vec<Vec<Slot>> = self.rows.iter().map(row).collect();
        // shortcut: spans that count share no cell, so looking at them takes as long as
        // the table has cells. Once wrong ones took four times that, the rest are ignored.
        let mut steps = self.rows.iter().map(Vec::len).sum::<usize>() * 5;
        for span in &self.spans {
            let rows = span.row..span.row.saturating_add(span.rows);
            let columns = span.column..span.column.saturating_add(span.columns);
            if rows.is_empty() || columns.is_empty() {
                continue;
            }
            let free = rows.clone().all(|row| {
                let slots = grid.get(row).and_then(|slots| slots.get(columns.clone()));
                let Some(slots) = slots.filter(|slots| slots.len() <= steps) else {
                    return false;
                };
                steps -= slots.len();
                // The first cell of all may have content.
                let empty = columns.start + usize::from(row == rows.start)..columns.end;
                slots.iter().all(|slot| *slot == Slot::ONE)
                    && self.rows[row][empty].iter().all(Vec::is_empty)
            });
            if free {
                for row in rows.clone() {
                    grid[row][columns.clone()].fill(Slot::Covered);
                }
                grid[rows.start][columns.start] = Slot::Cell {
                    rows: span.rows,
                    columns: span.columns,
                };
            }
        }
        grid
    }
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
        /// The width it is shown at, in 1/96 of an inch; `None` when the source does
        /// not say. It is that of the picture upright, whatever a JPEG file says of
        /// how to turn it.
        width: Option<u32>,
        /// The height, likewise.
        height: Option<u32>,
    },
    /// A line ending inside a paragraph.
    SoftBreak,
    /// A line ending that forces a break: two spaces or a backslash before it.
    HardBreak,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of cells with this text; `""` is an empty one.
    fn table(rows: &[&[&str]], spans: &[(usize, usize, usize, usize)]) -> Table {
        let cell = |text: &&str| match *text {
            "" => Vec::new(),
            text => vec![Inline::Text(text.into())],
        };
        let row = |row: &&[&str]| row.iter().map(cell).collect();
        let span = |&(row, column, rows, columns): &_| Span {
            row,
            column,
            rows,
            columns,
        };
        Table {
            spans: spans.iter().map(span).collect(),
            ..Table::new(false, rows.iter().map(row).collect())
        }
    }

    /// `#` for a covered cell, and rows and columns for the others.
    fn shown(table: &Table) -> Vec<String> {
        let slot = |slot: &Slot| match slot {
            Slot::Cell { rows, columns } => format!("{rows}x{columns}"),
            Slot::Covered => "#".to_owned(),
        };
        let row = |row: &Vec<Slot>| row.iter().map(slot).collect::<Vec<_>>().join(" ");
        table.grid().iter().map(row).collect()
    }

    #[test]
    fn a_grid_says_what_each_cell_is() {
        let rows: &[&[&str]] = &[&["t", "", ""], &["a", "b", ""], &["", "", ""], &["c"]];
        let table = table(rows, &[(0, 0, 1, 3), (1, 1, 2, 2)]);
        assert_eq!(shown(&table), ["1x3 # #", "1x1 2x2 #", "1x1 # #", "1x1"]);
        assert_eq!(table.columns(), 3);
        assert_eq!(Table::default().grid(), Vec::<Vec<Slot>>::new());
        assert_eq!(Table::default().columns(), 0);
    }

    #[test]
    fn a_span_that_is_wrong_is_ignored() {
        let rows: &[&[&str]] = &[&["a", "", ""], &["", "x", ""], &["", ""]];
        let plain = ["1x1 1x1 1x1", "1x1 1x1 1x1", "1x1 1x1"];
        for span in [
            // Over content, past the last column, past the last row, past a short row.
            (0, 0, 2, 2),
            (0, 1, 1, 3),
            (1, 0, 3, 1),
            (0, 2, 3, 1),
            // Nowhere, over nothing, and past all numbers.
            (3, 0, 1, 1),
            (0, 3, 1, 1),
            (0, 0, 0, 1),
            (0, 0, 1, 0),
            (0, 0, usize::MAX, 1),
            (0, 1, 1, usize::MAX),
            (usize::MAX, usize::MAX, usize::MAX, usize::MAX),
        ] {
            assert_eq!(shown(&table(rows, &[span])), plain, "{span:?}");
        }
        // The first of two that meet counts, after a wrong one that covers both.
        let spans = [(0, 0, 3, 3), (0, 0, 1, 2), (0, 1, 1, 2)];
        assert_eq!(shown(&table(rows, &spans))[0], "1x2 # 1x1");
    }

    #[test]
    fn many_wrong_spans_take_no_time() {
        let mut rows = vec![vec![Vec::new(); 300]; 300];
        rows[299][299] = vec![Inline::Text("x".into())];
        let mut table = Table::new(false, rows);
        for row in 0..299 {
            for column in 0..300 {
                table.spans.push(Span {
                    row,
                    column,
                    rows: 300 - row,
                    columns: 300 - column,
                });
            }
        }
        let grid = table.grid();
        assert!(grid.iter().flatten().all(|slot| *slot == Slot::ONE));
    }
}
