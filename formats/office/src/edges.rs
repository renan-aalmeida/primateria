//! The tables of RTF and DOC files. Each row says on its own where its cells end,
//! so that a cell merged across columns may be just a wider one: which columns it
//! is over comes from the edges of all the rows.

use primateria_core::table::TableBuilder;
use primateria_core::{Block, Limits, Result};

use crate::docx::{Cell, TableReader};

/// How far apart, in twips, two edges are not the same: a tenth of an inch.
const APART: i64 = 144;

/// What covers a cell.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) enum Cover {
    #[default]
    Nothing,
    /// The cell before it.
    Before,
    /// One in a row above.
    Above,
}

/// What a file says of a row besides its text.
#[derive(Debug, Default, Clone)]
pub(crate) struct Layout {
    pub(crate) header: bool,
    /// Where the first cell starts and where each one ends, in twips.
    pub(crate) edges: Vec<i32>,
    pub(crate) covers: Vec<Cover>,
}

struct Row {
    header: bool,
    /// Those of its cells only, however many the file says.
    edges: Vec<i32>,
    cells: Vec<(Cell, Cover)>,
}

/// The rows of the table being read.
#[derive(Default)]
pub(crate) struct Rows {
    rows: Vec<Row>,
    table: TableReader,
}

impl Rows {
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Where the cells of the latest row end.
    pub(crate) fn edges(&self) -> &[i32] {
        self.rows.last().map_or(&[], |row| &row.edges)
    }

    pub(crate) fn push(&mut self, cells: Vec<Cell>, layout: &Layout) {
        let covers = layout.covers.iter().copied();
        let covers = covers.chain(std::iter::repeat(Cover::Nothing));
        self.rows.push(Row {
            header: layout.header,
            edges: layout.edges.iter().copied().take(cells.len() + 1).collect(),
            cells: cells.into_iter().zip(covers).collect(),
        });
    }

    /// The table; `None` without a cell. The next row is of another one.
    pub(crate) fn end(&mut self, limits: &Limits) -> Result<Option<Block>> {
        let rows = std::mem::take(&mut self.rows);
        let table = &mut self.table;
        table.start();
        let columns = columns(&rows);
        for row in rows {
            if row.header {
                table.header();
            }
            // The column that starts at an edge, by its number in the row.
            let column = |edge: usize| match &columns {
                Some(starts) => starts.partition_point(|&start| start <= row.edges[edge]) - 1,
                None => edge,
            };
            table.cover(TableBuilder::gap, column(0), limits)?;
            for (at, (cell, cover)) in row.cells.into_iter().enumerate() {
                let columns = column(at + 1) - column(at);
                table.cell = cell;
                match cover {
                    Cover::Before => table.cover(TableBuilder::covered, columns, limits)?,
                    Cover::Above => {
                        table.cover(TableBuilder::below, 1, limits)?;
                        table.cover(TableBuilder::covered, columns - 1, limits)?;
                    }
                    Cover::Nothing => {
                        table.end_cell();
                        table.cover(TableBuilder::covered, columns - 1, limits)?;
                    }
                }
            }
            table.end_row();
        }
        Ok(table.end())
    }
}

/// Where each column starts, and the last one ends. `None` when a row does not say
/// where its cells are: then each of them is a column.
fn columns(rows: &[Row]) -> Option<Vec<i32>> {
    // Each edge, and the one before it in its row.
    let mut edges = Vec::new();
    for Row {
        edges: own, cells, ..
    } in rows
    {
        if own.len() <= cells.len() || own.windows(2).any(|edge| edge[0] >= edge[1]) {
            return None;
        }
        edges.push((own[0], None));
        edges.extend(own.windows(2).map(|edge| (edge[1], Some(edge[0]))));
    }
    edges.sort_unstable();
    let mut starts: Vec<i32> = Vec::new();
    for (edge, before) in edges {
        // A cell is never narrower than a column.
        let apart = |&start: &i32| {
            i64::from(edge) - i64::from(start) >= APART
                || before.is_some_and(|before| before >= start)
        };
        if starts.last().is_none_or(apart) {
            starts.push(edge);
        }
    }
    Some(starts)
}

#[cfg(test)]
mod tests {
    use primateria_core::{Error, Inline, Table};

    use super::*;
    use crate::docx::Piece;

    /// The table with a row for each of `rows`: its first edge, and the text and the
    /// end of each cell. A text of `<` or `^` is a cell covered from there.
    fn read(rows: &[(i32, &[(&str, i32)])], limits: &Limits) -> Result<Option<Block>> {
        let mut table = Rows::default();
        for (first, cells) in rows {
            let mut layout = Layout {
                edges: vec![*first],
                ..Layout::default()
            };
            let mut contents = Vec::new();
            for (text, end) in *cells {
                layout.edges.push(*end);
                let mut cell = Cell::default();
                layout.covers.push(match *text {
                    "<" => Cover::Before,
                    "^" => Cover::Above,
                    text => {
                        let piece = Piece::Text {
                            text: text.into(),
                            bold: false,
                            italic: false,
                            code: false,
                            link: None,
                        };
                        cell.paragraph(vec![piece], None);
                        Cover::Nothing
                    }
                });
                contents.push(cell);
            }
            table.push(contents, &layout);
        }
        table.end(limits)
    }

    /// The text of each cell, and row, column, rows and columns of each merged one.
    fn table(rows: &[(i32, &[(&str, i32)])]) -> (Vec<Vec<String>>, Vec<[usize; 4]>) {
        let Ok(Some(Block::Table(Table { rows, spans, .. }))) = read(rows, &Limits::default())
        else {
            panic!("{rows:?}");
        };
        let text = |cell: &Vec<Inline>| match cell.as_slice() {
            [] => String::new(),
            [Inline::Text(text)] => text.clone(),
            other => panic!("{other:?}"),
        };
        let row = |row: &Vec<Vec<Inline>>| row.iter().map(text).collect();
        let span = |span: &primateria_core::Span| [span.row, span.column, span.rows, span.columns];
        (
            rows.iter().map(row).collect(),
            spans.iter().map(span).collect(),
        )
    }

    #[test]
    fn a_wider_cell_is_over_the_columns_of_other_rows() {
        let (rows, spans) = table(&[
            (
                0,
                &[("Item", 586), ("Jan", 1141), ("Fev", 1696), ("Total", 2387)],
            ),
            (0, &[("A", 586), ("sem venda", 1696), ("0", 2387)]),
            (0, &[("B", 586), ("1", 1141), ("2", 1696), ("3", 2387)]),
            (0, &[("^", 586), ("4", 1141), ("5", 1696), ("9", 2387)]),
        ]);
        assert_eq!(
            rows,
            [
                ["Item", "Jan", "Fev", "Total"],
                ["A", "sem venda", "", "0"],
                ["B", "1", "2", "3"],
                ["", "4", "5", "9"],
            ]
        );
        assert_eq!(spans, [[1, 1, 1, 2], [2, 0, 2, 1]]);
        // Both ways, and with the cells it covers written down.
        let (rows, spans) = table(&[
            (0, &[("a", 1000), ("b", 2000), ("c", 3000)]),
            (0, &[("d", 1000), ("<", 2000), ("e", 3000)]),
            (0, &[("^", 2000), ("f", 3000)]),
        ]);
        assert_eq!(rows, [["a", "b", "c"], ["d", "", "e"], ["", "", "f"]]);
        assert_eq!(spans, [[1, 0, 2, 2]]);
    }

    #[test]
    fn edges_a_little_off_are_the_same() {
        let (rows, spans) = table(&[
            (-108, &[("a", 1000), ("b", 2000)]),
            (0, &[("c", 1143), ("d", 1990)]),
        ]);
        assert_eq!(rows, [["a", "b"], ["c", "d"]]);
        assert!(spans.is_empty());
        // Cells as wide as their text take no columns from each other.
        let (rows, spans) = table(&[
            (0, &[("a", 3000), ("b", 6000), ("c", 9000)]),
            (0, &[("d", 2500), ("e", 5000), ("f", 9000)]),
        ]);
        assert_eq!(rows, [["a", "b", "c"], ["d", "e", "f"]]);
        assert!(spans.is_empty());
        // A narrow cell has a column all the same.
        let narrow: &[(&str, i32)] = &[("a", 50), ("b", 100), ("c", 1000)];
        assert_eq!(table(&[(0, narrow), (0, narrow)]).0, [["a", "b", "c"]; 2]);
    }

    #[test]
    fn a_row_that_starts_late_or_ends_early_keeps_its_columns() {
        let (rows, _) = table(&[
            (0, &[("a", 1000), ("b", 2000), ("c", 3000)]),
            (1000, &[("d", 2000)]),
        ]);
        assert_eq!(rows, [vec!["a", "b", "c"], vec!["", "d"]]);
    }

    #[test]
    fn cells_with_no_edges_are_counted() {
        for edges in [[0, 0, 0], [900, 500, 1000], [i32::MIN, i32::MAX, 0]] {
            let row = [("a", edges[0]), ("b", edges[1]), ("c", edges[2])];
            let (rows, _) = table(&[(0, &row), (0, &[("d", 1000)])]);
            assert_eq!(rows, [vec!["a", "b", "c"], vec!["d"]]);
        }
        let mut table = Rows::default();
        table.push(vec![Cell::default(), Cell::default()], &Layout::default());
        assert!(table.edges().is_empty());
        let expected = Table::new(false, vec![vec![vec![]; 2]]);
        let read = table.end(&Limits::default()).unwrap();
        assert_eq!(read, Some(Block::Table(expected)));
        assert!(table.is_empty() && table.end(&Limits::default()).unwrap().is_none());
    }

    #[test]
    fn covered_cells_count_as_nodes() {
        let narrow: Vec<(&str, i32)> = (1..=100).map(|end| ("a", end * 1000)).collect();
        let rows: Vec<(i32, &[(&str, i32)])> = std::iter::once((0, narrow.as_slice()))
            .chain([(0, &[("w", 100_000)][..]); 9])
            .collect();
        let limits = |max_data_nodes| Limits {
            max_data_nodes,
            ..Limits::default()
        };
        assert!(read(&rows, &limits(900)).is_ok());
        let past = read(&rows, &limits(800));
        assert!(matches!(past, Err(Error::LimitExceeded("data nodes"))));
    }
}
