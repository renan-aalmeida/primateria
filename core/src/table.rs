//! Columns of tables with merged cells, for the decoders that read them.

use crate::Inline;

/// Which columns of a table hold cells of their own, noted cell by cell in
/// reading order.
///
/// Programs also write a cell as merged when the border of one row is a little
/// off, so a column stays apart from the one before it only if some row needs
/// both: a row where a cell starts in each. A cell covered from above counts as
/// starting where the merged one does: the row still has something there.
#[derive(Debug, Default)]
pub struct Columns {
    /// Whether the cell in each column of the latest row starts there.
    begins: Vec<bool>,
    /// For each column, the largest `last` that a cell which starts there found:
    /// 0 when it is the first of its row in all of them.
    after: Vec<usize>,
    /// The next column of this row.
    next: usize,
    /// One past the last start in this row.
    last: usize,
}

impl Columns {
    /// A cell starts in the next column of this row.
    pub fn cell(&mut self) {
        if self.next >= self.after.len() {
            self.begins.resize(self.next + 1, false);
            self.after.resize(self.next + 1, 0);
        }
        self.begins[self.next] = true;
        self.after[self.next] = self.after[self.next].max(self.last);
        self.next += 1;
        self.last = self.next;
    }

    /// The next column is covered by the cell before it in this row.
    pub fn covered(&mut self) {
        if let Some(begins) = self.begins.get_mut(self.next) {
            *begins = false;
        }
        self.next += 1;
    }

    /// The next column is covered by a cell of a row above.
    pub fn below(&mut self) {
        match self.begins.get(self.next) {
            Some(true) => self.cell(),
            _ => self.next += 1,
        }
    }

    /// The next cell is the first of another row.
    pub fn end_row(&mut self) {
        (self.next, self.last) = (0, 0);
    }

    /// Whether no cell started.
    pub fn is_empty(&self) -> bool {
        self.after.is_empty()
    }

    /// Joins, in `rows`, the columns that no row keeps apart, and starts over
    /// for the next table.
    pub fn join(&mut self, rows: &mut [Vec<Vec<Inline>>]) {
        // `next` and `last` stay: a damaged file may end a table inside a row.
        self.begins.clear();
        // The first of the columns being joined.
        let mut first = 0;
        // Whether each column stays apart from the one before it.
        let apart: Vec<bool> = std::mem::take(&mut self.after)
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
                    before.append(cell);
                }
                !apart
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows as they read once joined. Each cell is noted by its text: `<` is
    /// covered by the cell before it and `^` by one above; both are empty.
    fn joined(columns: &mut Columns, rows: &[&[&str]]) -> Vec<Vec<String>> {
        let mut read = Vec::new();
        for row in rows {
            let cell = |text: &&str| match *text {
                "<" => {
                    columns.covered();
                    Vec::new()
                }
                "^" => {
                    columns.below();
                    Vec::new()
                }
                text => {
                    columns.cell();
                    vec![Inline::Text(text.into())]
                }
            };
            read.push(row.iter().map(cell).collect::<Vec<_>>());
            columns.end_row();
        }
        columns.join(&mut read);
        let text = |cell: Vec<Inline>| match cell.as_slice() {
            [] => String::new(),
            [Inline::Text(text)] => text.clone(),
            other => panic!("{other:?}"),
        };
        read.into_iter()
            .map(|row| row.into_iter().map(text).collect())
            .collect()
    }

    #[test]
    fn columns_that_a_row_keeps_apart_stay() {
        for rows in [
            // No merged cell, and rows of other lengths.
            &[&["a", "b", "c"][..], &["d"], &["e", "f", "g", "h"]][..],
            &[&["a"], &["b", "c"]],
        ] {
            assert_eq!(joined(&mut Columns::default(), rows), rows);
        }
        let rows: &[&[&str]] = &[
            &["Item", "Jan", "Fev", "Total"],
            &["A", "sem venda", "<", "0"],
            &["B", "1", "2", "3"],
            &["^", "4", "5", "9"],
        ];
        assert_eq!(
            joined(&mut Columns::default(), rows),
            [
                ["Item", "Jan", "Fev", "Total"],
                ["A", "sem venda", "", "0"],
                ["B", "1", "2", "3"],
                ["", "4", "5", "9"],
            ]
        );
        // One row is enough, whatever comes after it.
        let rows: &[&[&str]] = &[&["a", "b", "c"], &["t", "<", "d"]];
        assert_eq!(
            joined(&mut Columns::default(), rows),
            [["a", "b", "c"], ["t", "", "d"]]
        );
    }

    #[test]
    fn columns_that_no_row_keeps_apart_are_one() {
        let mut columns = Columns::default();
        // The border between two columns is a little off in the first row.
        assert_eq!(
            joined(
                &mut columns,
                &[
                    &["Item", "Value", "<"],
                    &["Bolt", "<", "4"],
                    &["Nut", "<", "9"]
                ]
            ),
            [["Item", "Value"], ["Bolt", "4"], ["Nut", "9"]]
        );
        // As wide in every row.
        assert_eq!(
            joined(&mut columns, &[&["Name", "<", "Qty"], &["Bolt", "<", "4"]]),
            [["Name", "Qty"], ["Bolt", "4"]]
        );
        // Wider than the table.
        let title: Vec<&str> = std::iter::once("t").chain(["<"; 99]).collect();
        assert_eq!(
            joined(&mut columns, &[&title, &["a", "b", "c"]]),
            [["t", "", ""], ["a", "b", "c"]]
        );
        // Nothing is left of the table before: no cell starts in the first column.
        assert_eq!(joined(&mut columns, &[&["^", "a"]]), [["a"]]);
    }

    #[test]
    fn a_cell_covered_from_above_keeps_its_column() {
        let mut columns = Columns::default();
        assert_eq!(
            joined(&mut columns, &[&["x", "<", "D"], &["w", "C", "^"]]),
            [["x", "", "D"], ["w", "C", ""]]
        );
        // Only the first column of a merged cell is where it starts.
        assert_eq!(
            joined(
                &mut columns,
                &[&["a", "D", "<", "b"], &["c", "^", "^", "d"]]
            ),
            [["a", "D", "b"], ["c", "", "d"]]
        );
        // Also where another cell started further up.
        assert_eq!(
            joined(
                &mut columns,
                &[&["x", "<", "a"], &["b", "D", "<"], &["c", "^", "^"]]
            ),
            [["x", "a"], ["b", "D"], ["c", ""]]
        );
    }

    #[test]
    fn empty_until_a_cell_starts() {
        let mut columns = Columns::default();
        columns.covered();
        columns.below();
        columns.end_row();
        assert!(columns.is_empty());
        columns.cell();
        assert!(!columns.is_empty());
        columns.join(&mut []);
        assert!(columns.is_empty());
    }
}
