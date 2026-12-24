//! Tables with merged cells, for the decoders that read them and the encoders
//! that write them.

use crate::{Align, Inline, Slot, Span, Table};

/// What a decoder found at a place of a table. Where columns are joined, the last
/// of these counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    /// Nothing: the row starts after it, or has only covered cells after it.
    Gap,
    /// Covered by the cell before it in the row.
    Covered,
    /// Covered by a cell of a row above.
    Below,
    /// A cell of its own.
    Cell,
}

#[derive(Debug)]
struct Cell {
    content: Vec<Inline>,
    align: Option<Align>,
    mark: Mark,
}

/// Makes a [`Table`] of cells noted one by one in reading order, each saying what
/// covers it, as files do.
///
/// Programs also write a cell as merged when the border of one row is a little
/// off, so a column stays apart from the one before it only if some row needs
/// both: a row where a cell starts in each. A cell covered from above counts as
/// starting where the merged one does: the row still has something there.
///
/// A column has the alignment that all its cells with content have, the header
/// and those merged across columns aside. The header's counts in a table with
/// nothing else.
#[derive(Debug, Default)]
pub struct TableBuilder {
    rows: Vec<Vec<Cell>>,
    row: Vec<Cell>,
    /// Whether the cell in each column of the latest row starts there.
    begins: Vec<bool>,
    /// For each column, the largest `last` that a cell which starts there found:
    /// 0 when it is the first of its row in all of them.
    after: Vec<usize>,
    /// One past the last start in this row.
    last: usize,
}

impl TableBuilder {
    /// A cell starts in the next column of this row.
    pub fn cell(&mut self, content: Vec<Inline>, align: Option<Align>) {
        self.start();
        self.row.push(Cell {
            content,
            align,
            mark: Mark::Cell,
        });
    }

    fn start(&mut self) {
        let column = self.row.len();
        if column >= self.after.len() {
            self.begins.resize(column + 1, false);
            self.after.resize(column + 1, 0);
        }
        self.begins[column] = true;
        self.after[column] = self.after[column].max(self.last);
        self.last = column + 1;
    }

    /// The next column is covered by the cell before it in this row.
    pub fn covered(&mut self) {
        self.pass(Mark::Covered);
    }

    /// The next column has nothing in this row, and nothing covers it.
    pub fn gap(&mut self) {
        self.pass(Mark::Gap);
    }

    /// The next column is covered by a cell of a row above.
    pub fn below(&mut self) {
        if self.begins.get(self.row.len()) == Some(&true) {
            self.start();
            self.push(Mark::Below);
        } else {
            self.pass(Mark::Below);
        }
    }

    fn pass(&mut self, mark: Mark) {
        if let Some(begins) = self.begins.get_mut(self.row.len()) {
            *begins = false;
        }
        self.push(mark);
    }

    fn push(&mut self, mark: Mark) {
        self.row.push(Cell {
            content: Vec::new(),
            align: None,
            mark,
        });
    }

    /// How many columns this row has so far.
    pub fn width(&self) -> usize {
        self.row.len()
    }

    /// The next cell is the first of another row. A row of no cells is none.
    pub fn end_row(&mut self) {
        if !self.row.is_empty() {
            self.rows.push(std::mem::take(&mut self.row));
        }
        self.last = 0;
    }

    /// Whether no row has ended yet.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The table, with the columns that no row keeps apart joined; `None` when no
    /// cell started. The next cell is the first of another table.
    pub fn end(&mut self, header: bool) -> Option<Table> {
        self.end_row();
        let TableBuilder {
            mut rows, after, ..
        } = std::mem::take(self);
        if after.is_empty() {
            return None;
        }
        join(&mut rows, after);
        let (spans, align) = (spans(&rows), align(&rows, header));
        let content = |row: Vec<Cell>| row.into_iter().map(|cell| cell.content).collect();
        Some(Table {
            header,
            align,
            rows: rows.into_iter().map(content).collect(),
            spans,
        })
    }
}

/// Joins the columns that no row keeps apart, going by [`TableBuilder::after`].
fn join(rows: &mut [Vec<Cell>], after: Vec<usize>) {
    // The first of the columns being joined.
    let mut first = 0;
    // Whether each column stays apart from the one before it.
    let apart: Vec<bool> = after
        .into_iter()
        .enumerate()
        .map(|(column, after)| {
            let apart = after > first;
            if apart {
                first = column;
            }
            apart
        })
        .collect();
    for row in rows {
        let mut column = 0;
        row.dedup_by(|cell, before| {
            column += 1;
            let apart = apart.get(column) == Some(&true);
            if !apart {
                // No row has two cells here, so one of these is empty.
                before.content.append(&mut cell.content);
                before.align = before.align.or(cell.align);
                before.mark = before.mark.max(cell.mark);
            }
            !apart
        });
    }
}

/// The merged cells: each goes on while the marks after and below it say so.
fn spans(rows: &[Vec<Cell>]) -> Vec<Span> {
    let mut spans = Vec::new();
    for (row, cells) in rows.iter().enumerate() {
        for (column, cell) in cells.iter().enumerate() {
            if cell.mark != Mark::Cell {
                continue;
            }
            let after = cells[column + 1..].iter();
            let columns = 1 + after.take_while(|cell| cell.mark == Mark::Covered).count();
            let goes_on = |cells: &&Vec<Cell>| {
                let part = cells.get(column..column + columns).unwrap_or_default();
                let covered = |cell: &Cell| matches!(cell.mark, Mark::Covered | Mark::Below);
                part.first().is_some_and(|cell| cell.mark == Mark::Below)
                    && part.iter().all(covered)
            };
            let rows = 1 + rows[row + 1..].iter().take_while(goes_on).count();
            if rows > 1 || columns > 1 {
                spans.push(Span {
                    row,
                    column,
                    rows,
                    columns,
                });
            }
        }
    }
    spans
}

/// The alignment of each column up to the last that has one.
fn align(rows: &[Vec<Cell>], header: bool) -> Vec<Option<Align>> {
    let body = rows.get(usize::from(header)..).unwrap_or_default();
    // `None` for a column before its first cell with content.
    let mut found: Vec<Option<Option<Align>>> = Vec::new();
    for row in if body.is_empty() { rows } else { body } {
        found.resize(found.len().max(row.len()), None);
        for (column, cell) in row.iter().enumerate() {
            let next = row.get(column + 1);
            let merged = next.is_some_and(|next| next.mark == Mark::Covered);
            if !cell.content.is_empty() && !merged {
                let before = found[column].unwrap_or(cell.align);
                found[column] = Some(before.filter(|align| Some(*align) == cell.align));
            }
        }
    }
    let mut align: Vec<_> = found.into_iter().map(Option::flatten).collect();
    align.truncate(
        align
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |at| at + 1),
    );
    align
}

/// What spreadsheets call a column, counted from 0: `A` to `Z`, `AA` and so on.
pub fn letters(column: usize) -> String {
    let mut out = Vec::new();
    let mut left = column + 1;
    while left > 0 {
        left -= 1;
        out.push(char::from(b'A' + (left % 26) as u8));
        left /= 26;
    }
    out.iter().rev().collect()
}

/// The part of a cell that is in one row, for the formats that write a merged cell
/// row by row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    /// Its first column.
    pub column: usize,
    /// How many columns it goes over.
    pub columns: usize,
    /// The cell starts in this row, which has its content.
    pub first: bool,
    /// The cell ends in this row.
    pub last: bool,
}

/// The parts of cells in each row of a [`Table::grid`], in order.
pub fn parts(grid: &[Vec<Slot>]) -> Vec<Vec<Part>> {
    // For each column where a cell from above goes on: how many columns wide it is,
    // and how many rows it has left.
    let mut held: Vec<(usize, usize)> = Vec::new();
    let mut row_parts = |slots: &Vec<Slot>| {
        held.resize(held.len().max(slots.len()), (1, 0));
        let mut parts = Vec::with_capacity(slots.len());
        let mut column = 0;
        while let Some(slot) = slots.get(column) {
            let first = *slot != Slot::Covered;
            if let Slot::Cell { rows, columns } = *slot {
                held[column] = (columns, rows);
            }
            let (columns, left) = &mut held[column];
            *left = left.saturating_sub(1);
            parts.push(Part {
                column,
                columns: *columns,
                first,
                last: *left == 0,
            });
            column += (*columns).max(1);
        }
        parts
    };
    grid.iter().map(&mut row_parts).collect()
}

/// Ends the merged cells of a [`Table::grid`]'s first row there, for formats that
/// keep a header apart from the rows below: what they covered of those are cells of
/// their own.
pub fn end_at_header(grid: &mut [Vec<Slot>]) {
    let Some((head, body)) = grid.split_first_mut() else {
        return;
    };
    for (column, slot) in head.iter_mut().enumerate() {
        if let Slot::Cell { rows, columns } = slot {
            for row in body.iter_mut().take(*rows - 1) {
                row[column..column + *columns].fill(Slot::ONE);
            }
            *rows = 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table that `rows` read as. Each cell is noted by its text: `<` is
    /// covered by the cell before it, `^` by one above and `.` by none; those are
    /// empty. `>`, `|` or `-` before a text aligns it right, in the middle or left.
    fn read(builder: &mut TableBuilder, header: bool, rows: &[&[&str]]) -> Table {
        for row in rows {
            for text in *row {
                let (align, text) = match text.split_at_checked(1) {
                    Some((">", text)) => (Some(Align::Right), text),
                    Some(("|", text)) => (Some(Align::Center), text),
                    Some(("-", text)) => (Some(Align::Left), text),
                    _ => (None, *text),
                };
                match text {
                    "<" => builder.covered(),
                    "^" => builder.below(),
                    "." => builder.gap(),
                    "" => builder.cell(Vec::new(), align),
                    text => builder.cell(vec![Inline::Text(text.into())], align),
                }
            }
            builder.end_row();
        }
        builder.end(header).unwrap()
    }

    /// The texts of the cells.
    fn texts(table: &Table) -> Vec<Vec<String>> {
        let text = |cell: &Vec<Inline>| match cell.as_slice() {
            [] => String::new(),
            [Inline::Text(text)] => text.clone(),
            other => panic!("{other:?}"),
        };
        let row = |row: &Vec<Vec<Inline>>| row.iter().map(text).collect();
        table.rows.iter().map(row).collect()
    }

    fn joined(rows: &[&[&str]]) -> Vec<Vec<String>> {
        texts(&read(&mut TableBuilder::default(), false, rows))
    }

    /// Row, column, rows and columns of each merged cell.
    fn merged(rows: &[&[&str]]) -> Vec<[usize; 4]> {
        let table = read(&mut TableBuilder::default(), false, rows);
        // None of them is wrong.
        let cells = |slot: &&Slot| !matches!(**slot, Slot::Covered | Slot::ONE);
        let counted = table.grid().iter().flatten().filter(cells).count();
        assert_eq!(counted, table.spans.len());
        let span = |span: &Span| [span.row, span.column, span.rows, span.columns];
        table.spans.iter().map(span).collect()
    }

    #[test]
    fn columns_that_a_row_keeps_apart_stay() {
        for rows in [
            // No merged cell, and rows of other lengths.
            &[&["a", "b", "c"][..], &["d"], &["e", "f", "g", "h"]][..],
            &[&["a"], &["b", "c"]],
        ] {
            assert_eq!(joined(rows), rows);
            assert!(merged(rows).is_empty());
        }
        let rows: &[&[&str]] = &[
            &["Item", "Jan", "Fev", "Total"],
            &["A", "sem venda", "<", "0"],
            &["B", "1", "2", "3"],
            &["^", "4", "5", "9"],
        ];
        assert_eq!(
            joined(rows),
            [
                ["Item", "Jan", "Fev", "Total"],
                ["A", "sem venda", "", "0"],
                ["B", "1", "2", "3"],
                ["", "4", "5", "9"],
            ]
        );
        assert_eq!(merged(rows), [[1, 1, 1, 2], [2, 0, 2, 1]]);
        // One row is enough, whatever comes after it.
        let rows: &[&[&str]] = &[&["a", "b", "c"], &["t", "<", "d"]];
        assert_eq!(joined(rows), [["a", "b", "c"], ["t", "", "d"]]);
    }

    #[test]
    fn columns_that_no_row_keeps_apart_are_one() {
        // The border between two columns is a little off in the first row.
        let off: &[&[&str]] = &[
            &["Item", "Value", "<"],
            &["Bolt", "<", "4"],
            &["Nut", "<", "9"],
        ];
        assert_eq!(
            joined(off),
            [["Item", "Value"], ["Bolt", "4"], ["Nut", "9"]]
        );
        assert!(merged(off).is_empty());
        // As wide in every row.
        let wide: &[&[&str]] = &[&["Name", "<", "Qty"], &["Bolt", "<", "4"]];
        assert_eq!(joined(wide), [["Name", "Qty"], ["Bolt", "4"]]);
        assert!(merged(wide).is_empty());
        // Wider than the table.
        let title: Vec<&str> = std::iter::once("t").chain(["<"; 99]).collect();
        let rows: &[&[&str]] = &[&title, &["a", "b", "c"]];
        assert_eq!(joined(rows), [["t", "", ""], ["a", "b", "c"]]);
        assert_eq!(merged(rows), [[0, 0, 1, 3]]);
        // Nothing is left of the table before: no cell starts in the first column.
        let mut builder = TableBuilder::default();
        read(&mut builder, true, rows);
        assert_eq!(texts(&read(&mut builder, true, &[&["^", "a"]])), [["a"]]);
    }

    #[test]
    fn a_cell_covered_from_above_keeps_its_column() {
        let rows: &[&[&str]] = &[&["x", "<", "D"], &["w", "C", "^"]];
        assert_eq!(joined(rows), [["x", "", "D"], ["w", "C", ""]]);
        assert_eq!(merged(rows), [[0, 0, 1, 2], [0, 2, 2, 1]]);
        // Only the first column of a merged cell is where it starts.
        let rows: &[&[&str]] = &[&["a", "D", "<", "b"], &["c", "^", "^", "d"]];
        assert_eq!(joined(rows), [["a", "D", "b"], ["c", "", "d"]]);
        assert_eq!(merged(rows), [[0, 1, 2, 1]]);
        // Also where another cell started further up.
        let rows: &[&[&str]] = &[&["x", "<", "a"], &["b", "D", "<"], &["c", "^", "^"]];
        assert_eq!(joined(rows), [["x", "a"], ["b", "D"], ["c", ""]]);
        assert_eq!(merged(rows), [[1, 1, 2, 1]]);
    }

    #[test]
    fn a_merged_cell_goes_on_only_over_what_it_covers() {
        let full: &[&str] = &["1", "2", "3"];
        for (rows, spans) in [
            // Both ways, as formats that mark each cell and those that count do.
            (
                &[full, &["a", "<", "b"], &["^", "<", "c"], &["^", "^", "d"]][..],
                &[[1, 0, 3, 2]][..],
            ),
            // One below another, and one beside another.
            (
                &[full, &["a", "b", "c"], &["^", "^", "d"], &["e", "f", "^"]],
                &[[1, 0, 2, 1], [1, 1, 2, 1], [2, 2, 2, 1]],
            ),
            // A narrower part below, and a row too short for it.
            (&[full, &["a", "<", "b"], &["^", "c"]], &[[1, 0, 1, 2]]),
            (&[full, &["a", "b", "c"], &["d"], &["e", "f", "^"]], &[]),
            // Nothing covers a gap.
            (&[full, &["a", ".", "c"], &[".", "b", "<"]], &[[2, 1, 1, 2]]),
            // Covered by none.
            (&[full, &["<", "a", "<"], &["^", "b", "^"]], &[[1, 1, 1, 2]]),
        ] {
            assert_eq!(merged(rows), spans, "{rows:?}");
        }
    }

    #[test]
    fn a_column_has_the_alignment_all_its_cells_have() {
        use Align::{Center, Left, Right};
        fn align(header: bool, rows: &[&[&str]]) -> Vec<Option<Align>> {
            read(&mut TableBuilder::default(), header, rows).align
        }
        let head: &[&str] = &["|h", "|h", "|h", "h"];
        assert_eq!(
            align(true, &[head, &["-a", ">b", "|c", "d"], &["-e", ">f"]]),
            [Some(Left), Some(Right), Some(Center)]
        );
        // The header counts in a table without one, and alone.
        assert_eq!(
            align(false, &[head, &["|a", ">b"]]),
            [Some(Center), None, Some(Center)]
        );
        assert_eq!(align(true, &[head]), [Some(Center); 3]);
        // Empty cells and those merged across columns do not count; no alignment does.
        let rows: &[&[&str]] = &[&["a", ">b", ">c"], &["|t", "<", ">1"], &["", "", "d"]];
        assert_eq!(align(false, rows), [None, Some(Right)]);
        // Unless the columns are joined.
        assert_eq!(align(false, &[&[">a", "<", "b"]]), [Some(Right)]);
    }

    #[test]
    fn no_table_until_a_cell_starts() {
        let mut builder = TableBuilder::default();
        builder.covered();
        builder.below();
        builder.end_row();
        builder.end_row();
        assert!(!builder.is_empty());
        assert_eq!(builder.end(false), None);
        assert!(builder.is_empty());
        builder.cell(Vec::new(), None);
        assert_eq!(builder.width(), 1);
        assert_eq!(
            builder.end(false),
            Some(Table::new(false, vec![vec![vec![]]]))
        );
    }

    #[test]
    fn parts_of_merged_cells_row_by_row() {
        let rows: &[&[&str]] = &[&["a", "<", "b"], &["^", "^", "c"], &["d", "e", "f"], &["g"]];
        let mut grid = read(&mut TableBuilder::default(), true, rows).grid();
        let shown = |grid: &[Vec<Slot>]| -> Vec<Vec<(usize, usize, bool, bool)>> {
            let part = |part: &Part| (part.column, part.columns, part.first, part.last);
            let row = |row: &Vec<Part>| row.iter().map(part).collect();
            parts(grid).iter().map(row).collect()
        };
        let whole = |column| (column, 1, true, true);
        assert_eq!(
            shown(&grid),
            [
                vec![(0, 2, true, false), whole(2)],
                vec![(0, 2, false, true), whole(2)],
                vec![whole(0), whole(1), whole(2)],
                vec![whole(0)],
            ]
        );
        end_at_header(&mut grid);
        assert_eq!(
            shown(&grid)[..2],
            [
                vec![(0, 2, true, true), whole(2)],
                vec![whole(0), whole(1), whole(2)],
            ]
        );
        end_at_header(&mut []);
    }
}
