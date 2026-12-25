//! The tables that a tagged file marks: which marked content is in which cell.

use std::collections::{HashMap, HashSet};

use crate::file::File;
use crate::object::{Dict, Obj};

/// The most columns that HTML lets a cell cover, and the most rows.
const MAX_COLUMNS: f64 = 1000.0;
const MAX_ROWS: f64 = 65_534.0;

pub(crate) struct Cell {
    pub(crate) table: usize,
    pub(crate) row: usize,
    /// How many columns and rows it covers.
    pub(crate) columns: usize,
    pub(crate) rows: usize,
    pub(crate) header: bool,
}

#[derive(Default)]
pub(crate) struct Tags {
    /// The file says what its text is.
    pub(crate) tagged: bool,
    pub(crate) tables: usize,
    /// In reading order.
    pub(crate) cells: Vec<Cell>,
    /// The cell of the marked content with an identifier on a page.
    places: HashMap<(*const Dict, u32), usize>,
}

#[derive(Clone, Copy)]
enum Place {
    Outside,
    Table(usize),
    Row(usize),
    Cell(usize),
}

impl Tags {
    pub(crate) fn read(file: &File) -> Tags {
        let mut tags = Tags::default();
        let Some(root) = file.get(&file.catalog, "StructTreeRoot").dict() else {
            return tags;
        };
        tags.tagged = true;
        let roles = file.get(root, "RoleMap").dict();
        // The rows that each table has so far.
        let mut rows: Vec<usize> = Vec::new();
        let mut seen = HashSet::new();
        let mut nodes = vec![(file.get(root, "K"), None, Place::Outside)];
        while let Some((node, page, place)) = nodes.pop() {
            let node = file.resolve(node);
            let dict = match node {
                Obj::Num(id) => {
                    tags.note(page, *id, place);
                    continue;
                }
                Obj::Array(kids) if seen.insert(std::ptr::from_ref(node)) => {
                    nodes.extend(kids.iter().rev().map(|kid| (kid, page, place)));
                    continue;
                }
                Obj::Dict(dict) if seen.insert(std::ptr::from_ref(node)) => dict,
                _ => continue,
            };
            let own = file.get(dict, "Pg").dict().map(std::ptr::from_ref);
            let page = own.or(page);
            if let Some(id) = file.get(dict, "MCID").num() {
                // With `Stm` the content is in a form, which counts for itself.
                if !dict.contains_key(&b"Stm"[..]) {
                    tags.note(page, id, place);
                }
                continue;
            }
            let mut kind = file.get(dict, "S").name().unwrap_or_default();
            // A file may name its own kinds after the standard ones.
            for _ in 0..8 {
                match roles.and_then(|roles| file.resolve(roles.get(kind)?).name()) {
                    Some(role) => kind = role,
                    None => break,
                }
            }
            let place = match (place, kind) {
                (Place::Cell(cell), _) => Place::Cell(cell),
                (_, b"Table") => {
                    rows.push(0);
                    Place::Table(rows.len() - 1)
                }
                (Place::Table(table), b"TR") => {
                    rows[table] += 1;
                    Place::Row(table)
                }
                (Place::Table(_), b"Caption") => Place::Outside,
                (Place::Row(table), b"TH" | b"TD") => {
                    let span = |key, most| {
                        let attributes = file.get(dict, "A");
                        let one = std::iter::once(attributes).chain(attributes.array());
                        let mut dicts = one.filter_map(|one| file.resolve(one).dict());
                        let span = dicts.find_map(|dict| file.get(dict, key).num());
                        span.unwrap_or(1.0).clamp(1.0, most) as usize
                    };
                    tags.cells.push(Cell {
                        table,
                        row: rows[table] - 1,
                        columns: span("ColSpan", MAX_COLUMNS),
                        rows: span("RowSpan", MAX_ROWS),
                        header: kind == b"TH",
                    });
                    Place::Cell(tags.cells.len() - 1)
                }
                (place, _) => place,
            };
            nodes.push((file.get(dict, "K"), page, place));
        }
        tags.tables = rows.len();

        // One column of cells, or one cell, is text in a frame.
        let mut wide = vec![false; rows.len()];
        let mut row = (usize::MAX, 0);
        for cell in &tags.cells {
            wide[cell.table] |= cell.columns > 1 || row == (cell.table, cell.row);
            row = (cell.table, cell.row);
        }
        let cells = &tags.cells;
        tags.places.retain(|_, cell| wide[cells[*cell].table]);
        tags
    }

    fn note(&mut self, page: Option<*const Dict>, id: f64, place: Place) {
        if let (Some(page), Place::Cell(cell)) = (page, place) {
            self.places.insert((page, id as u32), cell);
        }
    }

    /// The cell that the marked content `id` of `page` is in.
    pub(crate) fn cell(&self, page: *const Dict, id: f64) -> Option<usize> {
        self.places.get(&(page, id as u32)).copied()
    }
}
