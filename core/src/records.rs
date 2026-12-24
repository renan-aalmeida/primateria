//! Data as a document, and the tables of a document as data.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::table::letters;
use crate::text::plain;
use crate::{Block, Document, Error, Inline, Limits, Result, Table, Value};

const NOT_MAPS: Error = Error::WouldLoseData("document: rows must be maps");
const DIFFERENT_COLUMNS: Error = Error::WouldLoseData("document: rows have different columns");

impl Document {
    /// A table for a list of rows, or a level 2 heading and a table for each entry of a
    /// map from names to such lists: the shapes that CSV files and workbooks are read to.
    /// The first row of a table is the keys.
    ///
    /// Every row needs the first one's keys, in any order. `WouldLoseData` for any other
    /// shape, and for lists, maps or bytes in a cell. A null is an empty cell.
    pub fn from_data(data: &Value<'_>) -> Result<Document> {
        let mut blocks = Vec::new();
        match data {
            Value::Array(rows) => blocks.extend(table(rows)?),
            Value::Map(lists) => {
                for (name, rows) in lists {
                    let Value::Array(rows) = rows else {
                        return Err(Error::WouldLoseData(
                            "document: the top level must be a list of rows",
                        ));
                    };
                    blocks.push(Block::Heading {
                        level: 2,
                        content: inlines(name),
                    });
                    blocks.extend(table(rows)?);
                }
            }
            _ => {
                return Err(Error::WouldLoseData(
                    "document: the top level must be a list of rows",
                ))
            }
        }
        Ok(Document { blocks })
    }

    /// The rows of the document's table, or a map from names to rows when it has several:
    /// what [`Document::from_data`] takes. Every value is text.
    ///
    /// The first row of a table is the keys: a column without one has its letters, as in
    /// a spreadsheet, and one that repeats an earlier key gets `#2`. A table's name is the
    /// heading before it, or else `Table` and its number.
    ///
    /// The names of the columns are copied into every row, which may take `max_input_bytes`
    /// for all the tables: more is `LimitExceeded`.
    ///
    /// `UnsupportedFeature` for a document without tables. `WouldLoseData` when it has
    /// anything else, or a table of one row, unless `tables_only`. The names do not count,
    /// nor does the heading before the only table.
    pub fn to_data(&self, tables_only: bool, limits: &Limits) -> Result<Value<'static>> {
        let mut found = Found {
            limits,
            nodes: 0,
            copied: 0,
            heading: None,
            named: true,
            names: HashMap::new(),
            tables: Vec::new(),
            is_more: false,
        };
        found.blocks(&self.blocks)?;
        found.leave_heading();
        if found.tables.is_empty() {
            return Err(Error::UnsupportedFeature("document: no table in it"));
        }
        if found.is_more && !tables_only {
            return Err(Error::WouldLoseData(
                "document: text or pictures that are in no row of a table",
            ));
        }
        limits.check_data_depth(if found.tables.len() > 1 { 3 } else { 2 })?;
        Ok(match found.tables.len() {
            1 => found.tables.remove(0).1,
            _ => Value::Map(found.tables),
        })
    }
}

/// The table of `rows`; `None` without any.
fn table(rows: &[Value<'_>]) -> Result<Option<Block>> {
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let Value::Map(first) = first else {
        return Err(NOT_MAPS);
    };
    let columns: HashMap<&str, usize> = first.iter().map(|(key, _)| &**key).zip(0..).collect();
    if columns.is_empty() {
        return Err(Error::WouldLoseData("document: rows have no columns"));
    }
    if columns.len() < first.len() {
        return Err(Error::WouldLoseData("document: duplicate column name"));
    }
    let mut out = vec![first.iter().map(|(key, _)| inlines(key)).collect()];
    for row in rows {
        let Value::Map(row) = row else {
            return Err(NOT_MAPS);
        };
        let mut cells = vec![None; columns.len()];
        for (key, value) in row {
            let cell = columns.get(&**key).and_then(|&at| cells.get_mut(at));
            let content = match value {
                Value::Null => Vec::new(),
                Value::Bytes(_) => return Err(Error::WouldLoseData("document: binary data")),
                value => {
                    let nested = Error::WouldLoseData("document: nested values");
                    inlines(&value.to_text().ok_or(nested)?)
                }
            };
            if cell.ok_or(DIFFERENT_COLUMNS)?.replace(content).is_some() {
                return Err(DIFFERENT_COLUMNS);
            }
        }
        let cells: Option<Vec<_>> = cells.into_iter().collect();
        out.push(cells.ok_or(DIFFERENT_COLUMNS)?);
    }
    Ok(Some(Block::Table(Table::new(true, out))))
}

/// `text` as it is, a hard break for each line end.
fn inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            out.push(Inline::HardBreak);
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.is_empty() {
            out.push(Inline::Text(line.to_owned()));
        }
    }
    out
}

/// The tables of a document on the way.
struct Found<'l> {
    limits: &'l Limits,
    nodes: u64,
    /// The bytes of the names of columns in all rows.
    copied: usize,
    /// The last heading, and whether a table has it for a name.
    heading: Option<String>,
    named: bool,
    /// How many tables have each name.
    names: HashMap<String, usize>,
    tables: Vec<(Cow<'static, str>, Value<'static>)>,
    /// There is something that is in no table.
    is_more: bool,
}

impl Found<'_> {
    fn blocks(&mut self, blocks: &[Block]) -> Result<()> {
        for block in blocks {
            match block {
                Block::Table(table) => self.table(table)?,
                Block::Heading { content, .. } => {
                    self.leave_heading();
                    self.is_more |= has_picture(content);
                    self.heading = Some(plain(content).trim().replace('\n', " "))
                        .filter(|name| !name.is_empty());
                    self.named = false;
                }
                Block::Quote(inner) => self.blocks(inner)?,
                Block::List { items, .. } => {
                    for item in items {
                        self.blocks(item)?;
                    }
                }
                Block::Paragraph(content) => {
                    self.is_more |= has_picture(content) || !plain(content).trim().is_empty();
                }
                Block::Code { text, .. } => self.is_more |= !text.trim().is_empty(),
                Block::ThematicBreak => {}
            }
        }
        Ok(())
    }

    /// A heading that named no table is lost.
    fn leave_heading(&mut self) {
        self.is_more |= self.heading.is_some() && !self.named;
    }

    fn table(&mut self, table: &Table) -> Result<()> {
        let Some((header, rows)) = table.rows.split_first() else {
            return Ok(());
        };
        let columns = table.columns();
        // Short rows are made as long as the longest.
        let cells = (rows.len() as u64 + 1).saturating_mul(columns as u64);
        self.nodes = self.nodes.saturating_add(cells);
        self.limits.check_data_nodes(self.nodes)?;
        self.is_more |= table.rows.iter().flatten().any(|cell| has_picture(cell));
        // The names of the columns have no row to be in.
        self.is_more |= rows.is_empty();

        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut keys = Vec::with_capacity(columns);
        for column in 0..columns {
            let key = header.get(column).map(|cell| plain(cell));
            let key = key.filter(|key| !key.is_empty());
            keys.push(unique(&mut seen, key.unwrap_or_else(|| letters(column))));
        }
        let distinct: HashSet<&String> = keys.iter().collect();
        if distinct.len() < keys.len() {
            // A column is called `a#2`, and another is the second `a`.
            return Err(Error::UnsupportedFeature("document: duplicate column name"));
        }
        let names: usize = keys.iter().map(String::len).sum();
        self.copied = self.copied.saturating_add(names.saturating_mul(rows.len()));
        if self.copied > self.limits.max_input_bytes {
            return Err(Error::LimitExceeded("document: repeated column names"));
        }
        let rows = rows.iter().map(|row| {
            let value = |column: usize| row.get(column).map(|cell| plain(cell)).unwrap_or_default();
            let entry = |(column, key): (usize, &String)| {
                let value = Value::String(Cow::Owned(value(column)));
                (Cow::Owned(key.clone()), value)
            };
            Value::Map(keys.iter().enumerate().map(entry).collect())
        });
        let rows = Value::Array(rows.collect());

        self.named = true;
        let number = self.tables.len() + 1;
        let name = self.heading.clone();
        let name = unique(
            &mut self.names,
            name.unwrap_or_else(|| format!("Table {number}")),
        );
        self.tables.push((Cow::Owned(name), rows));
        Ok(())
    }
}

/// `name`, or `name#2` and so on when it is in `seen`.
fn unique(seen: &mut HashMap<String, usize>, name: String) -> String {
    let count = seen.entry(name.clone()).or_default();
    *count += 1;
    match *count {
        1 => name,
        count => format!("{name}#{count}"),
    }
}

/// Whether there is a picture in the document itself, which no text says.
fn has_picture(content: &[Inline]) -> bool {
    content.iter().any(|inline| match inline {
        Inline::Image { url, .. } => url.starts_with("data:"),
        Inline::Emphasis(inner) | Inline::Strong(inner) => has_picture(inner),
        Inline::Link { content, .. } => has_picture(content),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Value<'static> {
        Value::String(Cow::Owned(text.to_owned()))
    }

    /// Rows with these keys and values.
    fn rows(keys: &[&str], rows: &[&[&str]]) -> Value<'static> {
        let row = |row: &&[&str]| {
            let entry = |(key, value): (&&str, &&str)| (Cow::Owned(key.to_string()), text(value));
            Value::Map(keys.iter().zip(*row).map(entry).collect())
        };
        Value::Array(rows.iter().map(row).collect())
    }

    fn table(rows: &[&[&str]]) -> Block {
        let row = |row: &&[&str]| row.iter().map(|cell| inlines(cell)).collect();
        Block::Table(Table::new(false, rows.iter().map(row).collect()))
    }

    fn heading(name: &str) -> Block {
        Block::Heading {
            level: 1,
            content: inlines(name),
        }
    }

    fn data(blocks: Vec<Block>) -> Result<Value<'static>> {
        Document { blocks }.to_data(false, &Limits::default())
    }

    #[test]
    fn data_comes_back_from_its_document() {
        let one = rows(&["a", "b"], &[&["1", "x\ny"], &["", " z "]]);
        let lists = vec![
            ("First".into(), one.clone()),
            ("Second".into(), one.clone()),
        ];
        for data in [one, Value::Map(lists)] {
            let document = Document::from_data(&data).unwrap();
            let again = document.to_data(false, &Limits::default()).unwrap();
            assert_eq!(again, data);
        }
        for nothing in [Value::Array(Vec::new()), Value::Map(Vec::new())] {
            assert_eq!(Document::from_data(&nothing).unwrap().blocks, []);
        }
    }

    #[test]
    fn rows_may_have_their_keys_in_any_order() {
        let entry = |key: &'static str, value| (Cow::Borrowed(key), value);
        let data = Value::Array(vec![
            Value::Map(vec![entry("a", Value::Int(1)), entry("b", Value::Null)]),
            Value::Map(vec![
                entry("b", Value::Bool(true)),
                entry("a", Value::Float(2.0)),
            ]),
        ]);
        let Block::Table(table) = Document::from_data(&data).unwrap().blocks.remove(0) else {
            panic!("no table");
        };
        let cells: Vec<Vec<String>> = table
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| plain(cell)).collect())
            .collect();
        assert_eq!(cells, [["a", "b"], ["1", ""], ["2.0", "true"]]);
        assert!(table.header);
    }

    #[test]
    fn data_of_another_shape_is_refused() {
        let map = |key: &'static str, value| Value::Map(vec![(Cow::Borrowed(key), value)]);
        let twice = vec![("a".into(), Value::Null), ("a".into(), Value::Null)];
        for data in [
            Value::Null,
            text("a"),
            map("a", Value::Int(1)),
            Value::Array(vec![Value::Int(1)]),
            Value::Array(vec![Value::Map(Vec::new())]),
            Value::Array(vec![Value::Map(twice)]),
            Value::Array(vec![map("a", Value::Null), map("b", Value::Null)]),
            Value::Array(vec![map("a", Value::Null), Value::Map(Vec::new())]),
            Value::Array(vec![map("a", Value::Null), Value::Null]),
            Value::Array(vec![map("a", Value::Array(Vec::new()))]),
            Value::Array(vec![map("a", Value::Bytes(vec![1]))]),
        ] {
            let error = Document::from_data(&data).unwrap_err();
            assert!(matches!(error, Error::WouldLoseData(_)), "{data:?}");
        }
    }

    #[test]
    fn columns_without_a_name_of_their_own_get_one() {
        let found = data(vec![table(&[
            &["n", "", "n", "n"],
            &["1", "2", "3", "4", "5"],
            &["6"],
        ])]);
        let expected = rows(
            &["n", "B", "n#2", "n#3", "E"],
            &[&["1", "2", "3", "4", "5"], &["6", "", "", "", ""]],
        );
        assert_eq!(found.unwrap(), expected);
        let error = data(vec![table(&[&["n#2", "n", "n"], &["1", "2", "3"]])]).unwrap_err();
        assert!(matches!(error, Error::UnsupportedFeature(_)));
    }

    #[test]
    fn a_table_is_named_by_the_heading_before_it() {
        let one = || table(&[&["a"], &["1"]]);
        let inside = Block::Quote(vec![Block::List {
            start: None,
            tight: true,
            items: vec![vec![one()]],
        }]);
        let blocks = vec![
            one(),
            heading("Sales"),
            one(),
            one(),
            heading("Costs"),
            inside,
        ];
        let Value::Map(tables) = data(blocks).unwrap() else {
            panic!("one table");
        };
        let names: Vec<_> = tables.iter().map(|(name, _)| &**name).collect();
        assert_eq!(names, ["Table 1", "Sales", "Sales#2", "Costs"]);
    }

    #[test]
    fn what_is_in_no_table_is_refused_unless_asked() {
        let one = || table(&[&["a"], &["1"]]);
        let picture = || Inline::Image {
            url: "data:image/png;base64,AA==".into(),
            title: String::new(),
            alt: Vec::new(),
            width: None,
            height: None,
        };
        let pictured = Table::new(false, vec![vec![inlines("a")], vec![vec![picture()]]]);
        for blocks in [
            vec![Block::Paragraph(inlines("text")), one()],
            vec![Block::Paragraph(vec![picture()]), one()],
            vec![heading("Report"), heading("Sales"), one()],
            vec![one(), heading("End")],
            vec![Block::Table(pictured)],
            // Nothing says what the names of its columns are of.
            vec![table(&[&["a", "b"]])],
        ] {
            let document = Document { blocks };
            let error = document.to_data(false, &Limits::default()).unwrap_err();
            assert!(matches!(error, Error::WouldLoseData(_)), "{document:?}");
            assert!(document.to_data(true, &Limits::default()).is_ok());
        }
        let blank = Block::Paragraph(inlines(" "));
        assert!(data(vec![heading("Sales"), blank, Block::ThematicBreak, one()]).is_ok());
        let error = data(vec![Block::Paragraph(inlines("text"))]).unwrap_err();
        assert!(matches!(error, Error::UnsupportedFeature(_)));
    }

    #[test]
    fn column_names_repeated_per_row_are_bounded() {
        let mut rows = vec![vec![inlines(&"k".repeat(1000))]];
        rows.resize(2001, vec![Vec::new()]);
        let document = Document {
            blocks: vec![Block::Table(Table::new(false, rows))],
        };
        let mut limits = Limits::default();
        assert!(document.to_data(false, &limits).is_ok());
        limits.max_input_bytes = 1_999_999;
        let error = document.to_data(false, &limits).unwrap_err();
        assert!(matches!(error, Error::LimitExceeded(_)));
    }

    #[test]
    fn short_rows_count_as_long_ones() {
        let mut rows = vec![vec![Vec::new(); 1000]];
        rows.resize(1000, vec![Vec::new()]);
        let document = Document {
            blocks: vec![Block::Table(Table::new(false, rows))],
        };
        let limits = Limits {
            max_data_nodes: 999_999,
            ..Limits::default()
        };
        let error = document.to_data(false, &limits).unwrap_err();
        assert!(matches!(error, Error::LimitExceeded(_)));
    }
}
