//! Finds the tables of a page.
//!
//! A tagged file says what is in which cell. In others a table is a grid of drawn
//! lines, or rows of text that leave the same gaps free from top to bottom. Both lean
//! on the order in which producers write a table: cell by cell, row by row.

use std::collections::HashMap;
use std::ops::Range;

use primateria_core::{Limits, Result};

use crate::content::{Line, Rule};
use crate::layout::ends_early;
use crate::tags::Tags;

/// Drawn lines this close are the same, or touch, in points.
const SNAP: f64 = 3.0;
/// The least gap between columns, in text sizes, in a file whose spaces are gaps too.
pub(crate) const WIDE_GUTTER: f64 = 1.0;
/// A row of a table without lines is less than this below the one before, in text sizes.
const MAX_DROP: f64 = 5.0;
/// How many times each line may be looked at, for a table that starts there or before.
const MAX_TRIES: usize = 10;
/// How many times text may show that two columns are one.
const MAX_JOINS: usize = 8;
/// More columns than this without lines are a drawing.
const MAX_COLUMNS: usize = 100;
/// At least half of the gaps between columns are wider than this, in text sizes: words
/// that are spread out to fill a line are not.
const WIDE: f64 = 0.5;
const MAX_GRIDS: usize = 100;
const MAX_GRID_CELLS: usize = 50_000;
const MAX_GRID_COLUMNS: usize = 1000;
/// Horizontal times vertical lines of a page: with more it is a drawing.
const MAX_CROSSINGS: usize = 2_000_000;
/// A grid with less text than one part for this many cells is a drawing.
const MAX_EMPTY: usize = 20;
/// The tables of tagged files where cells are put in their columns lack at most these.
const MAX_MISSING: usize = 50;

pub(crate) enum Slot {
    Cell(Vec<Line>),
    /// Covered by the cell before it.
    Covered,
    /// Covered by a cell above.
    Below,
}

/// Where the text of a column starts and ends.
type Ends = (f64, f64);
const NONE: Ends = (f64::MAX, f64::MIN);

#[derive(Default)]
pub(crate) struct Table {
    pub(crate) rows: Vec<Vec<Slot>>,
    /// The file says that the first row is a header.
    pub(crate) header: bool,
    /// Where the text of each column starts and ends, for [`join_pages`].
    ends: Vec<Ends>,
}

impl Table {
    /// The lines of its cells, each with its column.
    pub(crate) fn lines(&self) -> impl DoubleEndedIterator<Item = (usize, &Line)> {
        self.rows.iter().flat_map(|row| cells(row))
    }

    fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Adds the rows of the next page, without a header that is shown again.
    fn append(&mut self, next: Table) {
        let again = text(&next.rows[0]) == text(&self.rows[0]);
        let mut rows = next.rows.into_iter().skip(usize::from(again)).peekable();
        if let (Some(last), Some(first)) = (self.rows.last_mut(), rows.peek()) {
            if is_cut(last, first, &self.ends) {
                for (slot, more) in last.iter_mut().zip(rows.next().into_iter().flatten()) {
                    if let (Slot::Cell(lines), Slot::Cell(mut more)) = (slot, more) {
                        lines.append(&mut more);
                    }
                }
            }
        }
        self.rows.extend(rows);
        for (end, more) in self.ends.iter_mut().zip(next.ends) {
            *end = (end.0.min(more.0), end.1.max(more.1));
        }
    }

    /// Where the text of each column starts and ends, in the rows that `counts` takes.
    /// Cells that go over more columns do not count.
    fn ends(&self, counts: impl Fn(&[Slot]) -> bool) -> Vec<(f64, f64)> {
        let mut ends = vec![NONE; self.columns()];
        for row in self.rows.iter().filter(|row| counts(row)) {
            let wide = |column| matches!(row.get(column + 1), Some(Slot::Covered));
            for (column, line) in cells(row).filter(|(column, _)| !wide(*column)) {
                let end = &mut ends[column];
                *end = (end.0.min(line.x0), end.1.max(line.x1));
            }
        }
        ends
    }
}

/// The lines of a row, each with its column.
pub(crate) fn cells(row: &[Slot]) -> impl DoubleEndedIterator<Item = (usize, &Line)> {
    row.iter().enumerate().flat_map(|(column, slot)| {
        let lines = match slot {
            Slot::Cell(lines) => &lines[..],
            Slot::Covered | Slot::Below => &[],
        };
        lines.iter().map(move |line| (column, line))
    })
}

pub(crate) enum Item {
    Line(Line),
    Table(Table),
}

/// How to tell the gaps between columns from others.
pub(crate) struct Look<'a> {
    /// Columns are at least this far from each other, in text sizes.
    pub(crate) gutter: f64,
    /// Whether a line is code, whose gaps are not those of a table.
    pub(crate) is_code: &'a dyn Fn(&Line) -> bool,
}

/// The lines in their order, with each table where its first line was.
pub(crate) fn find(
    lines: Vec<Line>,
    rules: &[Rule],
    tags: &Tags,
    look: &Look,
    limits: &Limits,
) -> Result<Vec<Item>> {
    let items = if tags.tables > 0 {
        // A file that marks tables marks them all.
        return from_tags(lines, tags, limits);
    } else {
        from_rules(lines, rules, limits)?
    };
    // One that is tagged and marks none has none that only looks like one.
    let items = if tags.tagged {
        items
    } else {
        from_gaps(items, look, limits)?
    };
    Ok(join_pages(items))
}

fn from_tags(lines: Vec<Line>, tags: &Tags, limits: &Limits) -> Result<Vec<Item>> {
    let mut texts: Vec<Vec<Line>> = tags.cells.iter().map(|_| Vec::new()).collect();
    let mut place = vec![None; tags.tables];
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let Some(cell) = line.cell else {
            out.push(Item::Line(line));
            continue;
        };
        place[tags.cells[cell].table].get_or_insert_with(|| {
            out.push(Item::Table(Table::default()));
            out.len() - 1
        });
        texts[cell].push(line);
    }
    // For each column of each table, how many more rows a cell above covers.
    let mut held: Vec<Vec<usize>> = vec![Vec::new(); tags.tables];
    let mut slots = 0;
    for (cell, mut lines) in tags.cells.iter().zip(texts) {
        if cell.header {
            once(&mut lines);
        }
        let Some(Item::Table(table)) = place[cell.table].and_then(|at| out.get_mut(at)) else {
            continue;
        };
        let held = &mut held[cell.table];
        table.header |= table.rows.is_empty();
        while table.rows.len() <= cell.row {
            if let Some(row) = table.rows.last_mut() {
                below(row, held, true);
            }
            table.rows.push(Vec::new());
            slots += 1 + held.len() as u64;
            limits.check_data_nodes(slots)?;
        }
        table.header &= cell.row > 0 || cell.header;
        let row = &mut table.rows[cell.row];
        below(row, held, false);
        let first = row.len();
        row.push(Slot::Cell(lines));
        row.extend((1..cell.columns).map(|_| Slot::Covered));
        held.resize(held.len().max(row.len()), 0);
        for held in &mut held[first..row.len()] {
            *held = cell.rows - 1;
        }
        slots += (cell.columns + held.len()) as u64;
        limits.check_data_nodes(slots)?;
    }
    for (place, mut held) in place.into_iter().zip(held) {
        if let Some(Item::Table(table)) = place.and_then(|at| out.get_mut(at)) {
            if let Some(row) = table.rows.last_mut() {
                below(row, &mut held, true);
            }
            slots += (table.rows.len() * table.columns()) as u64;
            limits.check_data_nodes(slots)?;
            fill(table);
        }
    }
    Ok(out)
}

/// Leaves out a header that is shown again on the next pages.
fn once(lines: &mut Vec<Line>) {
    let mut pages = lines.chunk_by(|a, b| a.page == b.page);
    let text = |lines: &[Line]| lines.iter().map(Line::text).collect::<String>();
    let Some(first) = pages.next() else {
        return;
    };
    let (count, shown) = (first.len(), text(first));
    if pages.all(|page| text(page) == shown) {
        lines.truncate(count);
    }
}

/// Puts the cells of short rows under those of the whole ones: Chrome has no tags for
/// cells without text.
fn fill(table: &mut Table) {
    let columns = table.columns();
    let ends = table.ends(|row| row.len() == columns);
    for row in &mut table.rows {
        let above = row
            .iter()
            .take_while(|slot| matches!(slot, Slot::Below))
            .count();
        let cells = row[above..].iter().map(|slot| match slot {
            Slot::Cell(lines) => lines.first().map(|line| (line.x0, line.x1)),
            Slot::Covered | Slot::Below => None,
        });
        let Some(cells) = cells.collect::<Option<Vec<_>>>() else {
            continue;
        };
        let missing = (columns - row.len()).min(MAX_MISSING);
        let mut before = 0;
        for (n, (x0, x1)) in (above..).zip(cells) {
            // How far it is from a column, which is less than zero over one.
            let away = |by: usize| {
                let end = ends[n + by];
                (x0 - end.1).max(end.0 - x1)
            };
            let by = (before..=missing).min_by(|&a, &b| away(a).total_cmp(&away(b)));
            for _ in before..by.unwrap_or(before) {
                row.insert(n + before, Slot::Cell(Vec::new()));
            }
            before = by.unwrap_or(before);
        }
        row.resize_with(columns, || Slot::Cell(Vec::new()));
    }
}

/// Adds to `row` what the cells above cover next: up to the next column that is free,
/// or for a whole row, all that they do.
fn below(row: &mut Vec<Slot>, held: &mut [usize], whole: bool) {
    let last = held.iter().rposition(|&rows| rows > 0);
    while last.is_some_and(|last| row.len() <= last) && (whole || held[row.len()] > 0) {
        let held = &mut held[row.len()];
        row.push(match held {
            0 => Slot::Cell(Vec::new()),
            _ => Slot::Below,
        });
        *held = held.saturating_sub(1);
    }
}

/// Above the baseline, which a line can be drawn on.
fn middle(line: &Line) -> f64 {
    line.y + 0.25 * line.size
}

/// Cells between drawn lines.
struct Grid {
    /// The left end of each column and the right one of the last.
    xs: Vec<f64>,
    /// The top of each row and the bottom of the last.
    ys: Vec<f64>,
    /// Whether there is a line at the left of each cell, and at its top.
    left: Vec<bool>,
    top: Vec<bool>,
    /// The first cell of those merged with each.
    first: Vec<usize>,
    /// What it holds: each part of a line with its row and column.
    parts: Vec<(usize, usize, Line)>,
    /// How many parts are in it, and how many have a line drawn through them.
    filled: usize,
    crossed: usize,
    /// The rows and columns with text.
    used: (Vec<bool>, Vec<bool>),
}

/// The horizontal and vertical lines of a page, each as its height or place, and its ends.
type Straight = (f64, f64, f64);

/// Puts lines at about the same place at the same one, and joins those that touch.
fn snap(mut lines: Vec<Straight>) -> Vec<Straight> {
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut place = f64::NEG_INFINITY;
    let mut before = place;
    for line in &mut lines {
        if line.0 - before > SNAP {
            place = line.0;
        }
        before = line.0;
        line.0 = place;
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    lines.dedup_by(|line, before| {
        let joined = line.0 == before.0 && line.1 <= before.2 + SNAP;
        if joined {
            before.2 = before.2.max(line.2);
        }
        joined
    });
    lines
}

/// The places in order, without those that are about the same.
fn places(places: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut places: Vec<f64> = places.collect();
    places.sort_by(f64::total_cmp);
    places.dedup_by(|place, before| *place - *before <= SNAP);
    places
}

/// The grids that the lines of a page make.
fn grids(rules: &[Rule], line: &Line) -> Vec<Grid> {
    let (mut across, mut down) = (Vec::new(), Vec::new());
    for rule in rules {
        let [a, b] = rule.ends.map(|end| line.turn(end));
        let (width, height) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        if width > height {
            across.push((a.1, a.0.min(b.0), a.0.max(b.0)));
        } else if height > 0.0 {
            down.push((a.0, a.1.min(b.1), a.1.max(b.1)));
        }
    }
    let (across, down) = (snap(across), snap(down));
    if across.len().saturating_mul(down.len()) > MAX_CROSSINGS {
        return Vec::new();
    }
    // Lines that touch are of one grid: each points to another of it, or to itself.
    let mut same: Vec<usize> = (0..across.len() + down.len()).collect();
    fn root(same: &mut [usize], mut at: usize) -> usize {
        while same[at] != at {
            same[at] = same[same[at]];
            at = same[at];
        }
        at
    }
    for (n, &(x, bottom, top)) in down.iter().enumerate() {
        let first = across.partition_point(|line| line.0 < bottom - SNAP);
        let lines = across.iter().enumerate().skip(first);
        for (m, &(_, x0, x1)) in lines.take_while(|(_, line)| line.0 <= top + SNAP) {
            if (x0 - SNAP..=x1 + SNAP).contains(&x) {
                let (a, b) = (root(&mut same, m), root(&mut same, across.len() + n));
                same[b] = a;
            }
        }
    }
    let mut parts: HashMap<usize, (Vec<Straight>, Vec<Straight>)> = HashMap::new();
    for (m, line) in across.iter().enumerate() {
        parts.entry(root(&mut same, m)).or_default().0.push(*line);
    }
    for (n, line) in down.iter().enumerate() {
        let root = root(&mut same, across.len() + n);
        parts.entry(root).or_default().1.push(*line);
    }
    let mut grids: Vec<Grid> = parts.into_values().filter_map(grid).collect();
    grids.sort_by(|a, b| {
        b.ys[0]
            .total_cmp(&a.ys[0])
            .then(a.xs[0].total_cmp(&b.xs[0]))
    });
    if grids.len() > MAX_GRIDS {
        return Vec::new();
    }
    grids
}

fn grid((across, down): (Vec<Straight>, Vec<Straight>)) -> Option<Grid> {
    // The outer lines may be missing, but the others reach as far. A column or row too
    // narrow for text is only a line that is a little off.
    let outer = |lines: &[Straight], ends: [f64; 2]| {
        let is_far = |end: &f64| lines.iter().all(|line| (line.0 - end).abs() > 2.0 * SNAP);
        ends.into_iter().filter(is_far).collect::<Vec<_>>()
    };
    let ends = across.iter().flat_map(|line| [line.1, line.2]);
    let (left, right) = ends.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    let xs = places(
        down.iter()
            .map(|line| line.0)
            .chain(outer(&down, [left, right])),
    );
    let ends = down.iter().flat_map(|line| [line.1, line.2]);
    let (bottom, top) = ends.fold((f64::MAX, f64::MIN), |(a, b), y| (a.min(y), b.max(y)));
    let mut ys = places(
        across
            .iter()
            .map(|line| line.0)
            .chain(outer(&across, [bottom, top])),
    );
    ys.reverse();
    let (columns, rows) = (xs.len().checked_sub(1)?, ys.len().checked_sub(1)?);
    if !(2..=MAX_GRID_COLUMNS).contains(&columns) || rows < 2 || columns * rows > MAX_GRID_CELLS {
        return None;
    }
    let mut grid = Grid {
        left: vec![false; columns * rows],
        top: vec![false; columns * rows],
        first: (0..columns * rows).collect(),
        parts: Vec::new(),
        filled: 0,
        crossed: 0,
        used: (vec![false; rows], vec![false; columns]),
        xs,
        ys,
    };
    let middle = |ends: &[f64]| (ends[0] + ends[1]) / 2.0;
    let across_at: Vec<f64> = grid.xs.windows(2).map(middle).collect();
    let down_at: Vec<f64> = grid.ys.windows(2).map(middle).collect();
    for (x, bottom, top) in down {
        let column = grid.xs.partition_point(|&other| other < x - SNAP);
        let from = down_at.partition_point(|&y| y > top);
        for row in (from..rows).take_while(|&row| down_at[row] >= bottom) {
            if column < columns {
                grid.left[row * columns + column] = true;
            }
        }
    }
    for (y, x0, x1) in across {
        let row = grid.ys.partition_point(|&other| other > y + SNAP);
        let from = across_at.partition_point(|&x| x < x0);
        for column in (from..columns).take_while(|&column| across_at[column] <= x1) {
            if row < rows {
                grid.top[row * columns + column] = true;
            }
        }
    }
    for row in 0..rows {
        grid.left[row * columns] = true;
    }
    grid.top[..columns].fill(true);
    for at in 0..columns * rows {
        grid.first[at] = match (grid.left[at], grid.top[at]) {
            (false, _) => grid.first[at - 1],
            (true, false) => grid.first[at - columns],
            (true, true) => at,
        };
    }
    Some(grid)
}

impl Grid {
    fn columns(&self) -> usize {
        self.xs.len() - 1
    }

    /// The cell with this place in it.
    fn cell(&self, (x0, x1): (f64, f64), y: f64) -> Spot {
        let x = (x0 + x1) / 2.0;
        let column = self.xs.partition_point(|&left| left <= x).checked_sub(1)?;
        let row = self.ys.partition_point(|&top| top >= y).checked_sub(1)?;
        if column >= self.columns() || row + 1 >= self.ys.len() {
            return None;
        }
        let first = self.first[row * self.columns() + column];
        Some((first / self.columns(), first % self.columns()))
    }

    /// Whether a line is drawn through the text from `x0` to `x1`, as in a diagram.
    fn is_crossed(&self, (x0, x1): (f64, f64), y: f64) -> bool {
        let Some(row) = self.ys.partition_point(|&top| top >= y).checked_sub(1) else {
            return false;
        };
        let columns = self.columns();
        let left = self.left.get(row * columns..).unwrap_or_default();
        let mut drawn = self.xs.iter().zip(left).take(columns);
        drawn.any(|(&x, &left)| left && x0 + SNAP < x && x < x1 - SNAP)
    }

    /// The cell of each part of `line` between gaps.
    fn cells(&self, line: &Line) -> Vec<Spot> {
        let y = middle(line);
        line.chunks().map(|part| self.cell(part, y)).collect()
    }

    /// Whether it is a table: it has text in two rows and two columns, with no lines
    /// drawn through it. Others are drawings and frames.
    fn is_table(&self) -> bool {
        let count = |used: &[bool]| used.iter().filter(|used| **used).count();
        count(&self.used.0) > 1
            && count(&self.used.1) > 1
            && self.crossed * 6 < self.filled
            && self.filled * MAX_EMPTY >= self.first.len()
    }

    fn table(mut self, slots: &mut u64, limits: &Limits) -> Result<Table> {
        let columns = self.columns();
        let mut table = Table::default();
        let mut parts: Vec<Vec<(usize, Line)>> = self.used.0.iter().map(|_| Vec::new()).collect();
        for (row, column, line) in std::mem::take(&mut self.parts) {
            parts[row].push((column, line));
        }
        for (row, parts) in parts.into_iter().enumerate() {
            let (count, places) = split_row(&parts, columns);
            *slots += (count * columns) as u64;
            limits.check_data_nodes(*slots)?;
            let first = table.rows.len();
            for n in 0..count {
                let slots = (0..columns).map(|column| {
                    let at = row * columns + column;
                    match (self.left[at], self.top[at] || n > 0) {
                        (true, true) => Slot::Cell(Vec::new()),
                        (false, _) => Slot::Covered,
                        (true, false) => Slot::Below,
                    }
                });
                table.rows.push(slots.collect());
            }
            for ((column, line), n) in parts.into_iter().zip(places) {
                if let Slot::Cell(lines) = &mut table.rows[first + n][column] {
                    add(lines, line);
                }
            }
        }
        Ok(table)
    }
}

/// Puts a line in a cell: text in another font can come after what is to its right.
fn add(lines: &mut Vec<Line>, line: Line) {
    let after = |other: &&Line| (other.y - line.y).abs() < 0.5 * line.size && other.x0 > line.x0;
    let after = lines.iter().rev().take(50).take_while(after);
    let at = lines.len() - after.count();
    lines.insert(at, line);
}

/// The rows of text between two drawn lines, as many tables only draw some: how many
/// they are, and the one of each part.
fn split_row(parts: &[(usize, Line)], columns: usize) -> (usize, Vec<usize>) {
    let mut places = Vec::with_capacity(parts.len());
    // The first column of each row, and whether it has another.
    let mut rows: Vec<(usize, bool)> = Vec::new();
    let (mut before, mut low) = (usize::MAX, f64::MAX);
    for (column, line) in parts {
        match rows.last_mut() {
            Some(row) if *column >= before || line.y >= low - 0.5 * line.size => {
                row.1 |= row.0 != *column;
            }
            _ => {
                rows.push((*column, false));
                low = f64::MAX;
            }
        }
        (before, low) = (*column, low.min(line.y));
        places.push(rows.len() - 1);
    }
    // Few are cells whose text is written line by line.
    if rows.len() < 3
        || rows.len() * columns > parts.len() * MAX_EMPTY
        || rows.iter().filter(|row| row.1).count() * 5 < rows.len() * 3
    {
        places.fill(0);
        return (1, places);
    }
    (rows.len(), places)
}

/// The row and column of a part of a line, if it is in a grid.
type Spot = Option<(usize, usize)>;

fn from_rules(lines: Vec<Line>, rules: &[Rule], limits: &Limits) -> Result<Vec<Item>> {
    let mut out = Vec::with_capacity(lines.len());
    let mut slots = 0;
    let mut lines = lines.into_iter().peekable();
    while let Some(first) = lines.next() {
        let page = first.page;
        let mut on_page = vec![first];
        while let Some(line) = lines.next_if(|line| line.page == page) {
            on_page.push(line);
        }
        let from = rules.partition_point(|rule| rule.page < page);
        let to = rules.partition_point(|rule| rule.page <= page);
        // The first line of a page has the direction of its tables.
        let grids = grids(&rules[from..to], &on_page[0]);
        from_grids(on_page, grids, &mut out, &mut slots, limits)?;
    }
    Ok(out)
}

/// The lines of a page, with those in a grid as a table.
fn from_grids(
    lines: Vec<Line>,
    mut grids: Vec<Grid>,
    out: &mut Vec<Item>,
    slots: &mut u64,
    limits: &Limits,
) -> Result<()> {
    if grids.is_empty() {
        out.extend(lines.into_iter().map(Item::Line));
        return Ok(());
    }
    // The grid of each line, and the cells of its parts.
    let mut places: Vec<Option<(usize, Vec<Spot>)>> = Vec::with_capacity(lines.len());
    for line in &lines {
        let y = middle(line);
        let mut place = None;
        for (n, grid) in grids.iter_mut().enumerate() {
            let inside = grid.ys[0] >= y && grid.ys.last().is_some_and(|&bottom| y >= bottom);
            if !inside || !line.follows(&lines[0]) {
                continue;
            }
            let cells = grid.cells(line);
            if cells.iter().all(Option::is_none) {
                continue;
            }
            for (part, cell) in line.chunks().zip(&cells) {
                if let Some((row, column)) = *cell {
                    (grid.used.0[row], grid.used.1[column]) = (true, true);
                    grid.filled += 1;
                    grid.crossed += usize::from(grid.is_crossed(part, y));
                }
            }
            place = Some((n, cells));
            break;
        }
        places.push(place);
    }
    // Where the table of each is.
    let mut at: Vec<Option<usize>> = grids.iter().map(|_| None).collect();
    let is_table: Vec<bool> = grids.iter().map(Grid::is_table).collect();
    for (line, place) in lines.into_iter().zip(places) {
        let Some((n, cells)) = place.filter(|(n, _)| is_table[*n]) else {
            out.push(Item::Line(line));
            continue;
        };
        // The gap before part `n` is number `n - 1`.
        let cuts = (1..cells.len()).filter(|&n| cells[n] != cells[n - 1]);
        let cuts: Vec<usize> = cuts.map(|n| n - 1).collect();
        let mut cells = cells;
        cells.dedup();
        for (part, cell) in line.cut(&cuts).into_iter().zip(cells) {
            let Some((row, column)) = cell else {
                out.push(Item::Line(part));
                continue;
            };
            at[n].get_or_insert_with(|| {
                out.push(Item::Table(Table::default()));
                out.len() - 1
            });
            grids[n].parts.push((row, column, part));
        }
    }
    for (grid, at) in grids.into_iter().zip(at) {
        if let Some(at) = at {
            out[at] = Item::Table(grid.table(slots, limits)?);
        }
    }
    Ok(())
}

/// The text of a row of a table without drawn lines.
struct Row {
    /// Its first line.
    first: usize,
    /// The heights of its lowest line and of its last, and the last's column.
    low: f64,
    last: f64,
    column: usize,
    filled: usize,
}

/// Joins what is closer than `least`.
fn merge(mut parts: Vec<(f64, f64)>, least: f64) -> Vec<(f64, f64)> {
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    parts.dedup_by(|part, before| {
        let joined = part.0 - before.1 < least;
        if joined {
            before.1 = before.1.max(part.1);
        }
        joined
    });
    parts
}

/// The height of a row's highest line: its first may be in the middle of taller cells.
fn top(lines: &[Line], before: f64) -> f64 {
    let line = &lines[0];
    if before - line.y < MAX_DROP * line.size {
        return line.y;
    }
    let row = lines[1..]
        .iter()
        .take(100)
        .take_while(|next| next.follows(line) && next.x0 > line.x1);
    row.map(|next| next.y).fold(line.y, f64::max)
}

/// The columns that the lines from the first on have in common, and how many lines do.
fn columns(lines: &[Line], look: &Look, tries: &mut usize) -> Option<(usize, Vec<(f64, f64)>)> {
    let is_code = |line: &Line| look.gutter == WIDE_GUTTER && (look.is_code)(line);
    let first = lines
        .first()
        .filter(|line| line.gaps.len() < MAX_COLUMNS && !is_code(line))?;
    let least = look.gutter * first.size;
    let mut columns = merge(first.chunks().collect(), least);
    if columns.len() < 2 && !has_beside(lines, least) {
        return None;
    }
    let mut end = 1;
    let mut low = first.y;
    let mut joins = 0;
    while let Some(line) = lines.get(end).filter(|_| is_below(lines, end, low)) {
        if line.gaps.len() + columns.len() > 2 * MAX_COLUMNS {
            break;
        }
        let both = columns.iter().copied().chain(line.chunks()).collect();
        let next = merge(both, least);
        // Text over the gap between two columns is not of the table, unless they are one
        // in which no row has text at both places.
        let mut old = 0;
        let mut apart = next.iter().filter_map(|column| {
            let from = old;
            old += columns[from..].partition_point(|old| old.1 <= column.1);
            (old > from + 1).then(|| (from, old - 1))
        });
        let mut places = None;
        let is_text = apart.any(|(from, to)| {
            joins += 1;
            let places = places.get_or_insert_with(|| {
                *tries = tries.saturating_sub(end);
                rows(&lines[..end], &columns).1
            });
            joins > MAX_JOINS || together(places, from, to)
        });
        if is_text {
            break;
        }
        columns = next;
        low = low.min(line.y);
        end += 1;
    }
    *tries = tries.saturating_sub(end);
    Some((end, columns))
}

/// Whether line `end` can be of the table that starts at the first, by its place and size.
/// `low` is the height of the lowest line before it.
fn is_below(lines: &[Line], end: usize, low: f64) -> bool {
    let (first, before, line) = (&lines[0], &lines[end - 1], &lines[end]);
    // Code is smaller than the text around it, and emoji are larger.
    let same = (0.65..1.55).contains(&(line.size / first.size));
    // Up is only to the next cell of the row.
    let goes_on = line.y < before.y + 0.5 * line.size || line.x0 > before.x0;
    let drop = low - top(&lines[end..], low);
    line.follows(before) && same && goes_on && drop < MAX_DROP * first.size
}

/// The lines from the first on that are more of a table with these columns, which ends
/// the page before: how many they are, and the columns with their text.
fn more(lines: &[Line], from: &[Ends], look: &Look) -> Option<(usize, Vec<Ends>)> {
    let first = &lines[0];
    let mut columns = from.to_vec();
    let mut end = 0;
    let mut low = first.y;
    while let Some(line) = lines
        .get(end)
        .filter(|_| end == 0 || is_below(lines, end, low))
    {
        let both = columns.iter().copied().chain(line.chunks()).collect();
        let next = merge(both, look.gutter * first.size);
        if next.len() != columns.len() {
            break;
        }
        columns = next;
        low = low.min(line.y);
        end += 1;
    }
    let own = ends(&lines[..end], &columns);
    (end > 0 && are_near(from, &own, first.size)).then_some((end, columns))
}

/// The first rows of a table that goes on at line `start`, the first of its page, when they
/// are too few to be one: the number of their first line.
fn above(lines: &[Line], start: usize, run: &Run, look: &Look) -> Option<usize> {
    let end = start - usize::from(is_page_number(lines.get(start.checked_sub(1)?)?));
    let last = &lines[end.checked_sub(1)?];
    if last.page + 1 != lines[start].page {
        return None;
    }
    let mut columns = run.columns.clone();
    let mut first = end;
    while let Some(line) = first.checked_sub(1).map(|at| &lines[at]) {
        let same = (0.65..1.55).contains(&(line.size / last.size));
        let is_near = first == end || line.y - lines[first].y < MAX_DROP * line.size;
        let both = columns.iter().copied().chain(line.chunks()).collect();
        let next = merge(both, look.gutter * line.size);
        if !line.follows(last) || !same || !is_near || next.len() != columns.len() {
            break;
        }
        columns = next;
        first -= 1;
    }
    // What is over the first whole row is not of the table.
    let (rows, _) = rows(&lines[first..end], &columns);
    let first = first + rows.iter().find(|row| row.filled > 1)?.first;
    let own = ends(&lines[first..end], &columns);
    are_near(&run.columns, &own, last.size).then_some(first)
}

/// Where the text in each of these columns starts and ends.
fn ends(lines: &[Line], columns: &[Ends]) -> Vec<Ends> {
    let mut ends = vec![NONE; columns.len()];
    for (x0, x1) in lines.iter().flat_map(Line::chunks) {
        let column = columns.partition_point(|column| column.0 <= x0).max(1) - 1;
        ends[column] = (ends[column].0.min(x0), ends[column].1.max(x1));
    }
    ends
}

/// Whether the text of each column starts, ends or has its middle at about the same place.
fn are_near(a: &[Ends], b: &[Ends], size: f64) -> bool {
    let near = |(a, b): (&Ends, &Ends)| {
        let middle = (a.0 + a.1 - b.0 - b.1) / 2.0;
        let places = [a.0 - b.0, a.1 - b.1, middle];
        a.0 > a.1 || b.0 > b.1 || places.iter().any(|by| by.abs() < size)
    };
    a.len() == b.len() && a.iter().zip(b).all(near)
}

/// Whether the first cell, of a few lines, has another one beside it.
fn has_beside(lines: &[Line], least: f64) -> bool {
    let mut right = f64::MIN;
    for (line, next) in lines.iter().zip(&lines[1..]).take(8) {
        right = right.max(line.x1);
        if !line.gaps.is_empty() || !next.follows(line) {
            return false;
        }
        let drop = (line.y - next.y) / line.size;
        if next.x0 > right + least && drop < 0.5 {
            return true;
        }
        if next.x0 > right || !(0.5..1.45).contains(&drop) {
            return false;
        }
    }
    false
}

/// Whether a row has text in more than one of the columns `from` to `to`.
fn together(places: &Places, from: usize, to: usize) -> bool {
    let mut before = None;
    let mut inside = places
        .iter()
        .flatten()
        .filter(|place| (from..=to).contains(&place.1));
    inside.any(|&(row, column)| {
        let other = before.replace((row, column));
        other.is_some_and(|other| other.0 == row && other.1 != column)
    })
}

/// Joins the columns next to each other that no row has text in both of, such as a
/// header in the middle and the short text at the left under it.
fn join(columns: &[(f64, f64)], places: &Places) -> Vec<(f64, f64)> {
    // For each column, the nearest one before it that a row has text in both of.
    let mut near = vec![None; columns.len()];
    let mut before = (usize::MAX, 0);
    for &(row, column) in places.iter().flatten() {
        if before.0 == row && before.1 != column {
            near[column] = near[column].max(Some(before.1));
        }
        before = (row, column);
    }
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut from = 0;
    for (n, column) in columns.iter().enumerate() {
        match out.last_mut() {
            Some(last) if near[n] < Some(from) => last.1 = column.1,
            _ => {
                from = n;
                out.push(*column);
            }
        }
    }
    out
}

/// The row and column of each line's parts.
type Places = Vec<Vec<(usize, usize)>>;

fn rows(lines: &[Line], columns: &[(f64, f64)]) -> (Vec<Row>, Places) {
    let mut rows: Vec<Row> = Vec::new();
    let mut places = Vec::with_capacity(lines.len());
    for (n, line) in lines.iter().enumerate() {
        let mut place = Vec::with_capacity(line.gaps.len() + 1);
        for (x0, _) in line.chunks() {
            let column = columns.partition_point(|column| column.0 <= x0).max(1) - 1;
            let above = rows.len().checked_sub(2).map(|n| rows[n].low);
            let same = rows.last_mut().filter(|row| {
                let below = |y: f64| (y - line.y) / line.size;
                match column.cmp(&row.column) {
                    std::cmp::Ordering::Less => false,
                    // The next line of the same cell.
                    std::cmp::Ordering::Equal => {
                        !place.is_empty() || (-0.5..1.45).contains(&below(row.last))
                    }
                    std::cmp::Ordering::Greater => {
                        below(row.low) < 1.0
                            && above.is_none_or(|above| line.y < above - 0.5 * line.size)
                    }
                }
            });
            match same {
                Some(row) => {
                    row.filled += usize::from(column > row.column);
                    (row.low, row.last) = (row.low.min(line.y), line.y);
                    row.column = column;
                }
                None => rows.push(Row {
                    first: n,
                    low: line.y,
                    last: line.y,
                    column,
                    filled: 1,
                }),
            }
            place.push((rows.len() - 1, column));
        }
        places.push(place);
    }
    (rows, places)
}

/// Whether the lines are a block of code, and not a table with code in its cells.
fn is_code(lines: &[Line], look: &Look) -> bool {
    let code = lines.iter().filter(|line| (look.is_code)(line)).count();
    // Where gaps are spaces, code has them too.
    code == lines.len() || look.gutter == WIDE_GUTTER && code * 2 > lines.len()
}

/// Whether the rows are a table, not a list or a table of contents, which are lined up too.
fn is_table(lines: &[Line], rows: &[Row], places: &Places, columns: usize, look: &Look) -> bool {
    let full = rows.iter().filter(|row| row.filled > 1).count();
    if columns < 2 || full < 3 || full * 5 < rows.len() * 3 || is_code(lines, look) {
        return false;
    }
    let (mut wide, mut cuts) = (0, 0);
    let mut firsts: Vec<String> = Vec::new();
    let mut lasts: Vec<String> = Vec::new();
    for (line, place) in lines.iter().zip(places) {
        let text = line.text();
        let starts = std::iter::once(0).chain(line.gaps.iter().map(|gap| gap.at));
        let ends = line.gaps.iter().map(|gap| gap.at).chain([text.len()]);
        for ((start, end), (_, column)) in starts.zip(ends).zip(place) {
            let part = text.get(start..end).unwrap_or_default().trim().to_owned();
            if !part.is_empty() && part.chars().all(|c| matches!(c, '.' | '…' | ' ' | '·')) {
                return false;
            }
            if *column == 0 {
                firsts.push(part);
            } else if column + 1 == columns {
                lasts.push(part);
            }
        }
        for (gap, pair) in line.gaps.iter().zip(place.windows(2)) {
            if pair[0].1 != pair[1].1 {
                cuts += 1;
                wide += usize::from(gap.x1 - gap.x0 > WIDE * line.size);
            }
        }
    }
    let is_marker = |text: &String| {
        let bare = text
            .trim_start_matches('(')
            .trim_end_matches(['.', ')', ':', ',']);
        let short = text.chars().count() < 6;
        // Such as `•` and `①`.
        !text.contains(|c: char| c.is_alphabetic() || c.is_ascii_digit())
            || short && bare.len() < text.len() && bare.chars().all(char::is_alphanumeric)
    };
    let numbers = |texts: &[String]| -> Option<Vec<u32>> {
        texts.iter().map(|text| text.parse().ok()).collect()
    };
    let contents = numbers(&lasts).is_some_and(|pages| pages.is_sorted());
    let counted = numbers(&firsts).is_some_and(|lines| {
        lines
            .windows(2)
            .all(|pair| pair[0].checked_add(1) == Some(pair[1]))
    });
    // The number of each line of code or of each item, and not of a row with more.
    let counted = counted && rows.iter().filter(|row| row.filled > 2).count() * 2 < rows.len();
    let contents = columns == 2 && contents;
    let markers = firsts.iter().filter(|text| is_marker(text)).count();
    // A list can have a heading or a paragraph in it.
    let is_list = markers == firsts.len() || columns == 2 && markers * 2 > firsts.len();
    wide * 2 >= cuts && !contents && !counted && !is_list
}

/// A table in lines that no others are drawn around.
struct Run {
    range: Range<usize>,
    columns: Vec<Ends>,
    /// How many rows it has, and the place of each part of its lines.
    rows: usize,
    places: Places,
}

impl Run {
    /// The table that starts at line `start`, or else where it does not go on.
    fn new(
        lines: &[Line],
        start: usize,
        before: Option<&Run>,
        look: &Look,
        tries: &mut usize,
    ) -> std::result::Result<Run, usize> {
        let below = &lines[start..];
        // It can end with few rows on the next page.
        let more = before.and_then(|run| more(below, &run.columns, look));
        let is_more = more.is_some();
        let found = more.or_else(|| columns(below, look, tries));
        let found = found.filter(|found| found.1.len() <= MAX_COLUMNS);
        let (count, mut columns) = found.ok_or(start + 1)?;
        if !is_more {
            columns = join(&columns, &rows(&below[..count], &columns).1);
        }
        let (mut found, mut places) = rows(&below[..count], &columns);
        let mut count = count;
        // A line below the table that is under one column.
        while found.last().is_some_and(|row| row.filled < 2) {
            if let Some(row) = found.pop() {
                count = row.first;
            }
        }
        places.truncate(count);
        if is_more && count == 0 {
            return Run::new(lines, start, None, look, tries);
        }
        let lines = &below[..count];
        if !is_more && !is_table(lines, &found, &places, columns.len(), look) {
            // One can start after what this is, or in its last row if that has more cells.
            let next = match &found[..] {
                [.., before, last] if last.filled > before.filled => last.first,
                _ => count,
            };
            return Err(start + next.max(1));
        }
        Ok(Run {
            range: start..start + count,
            columns,
            rows: found.len(),
            places,
        })
    }
}

/// The tables of `lines` that no lines are drawn around.
fn aligned(lines: &[Line], look: &Look) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut start = 0;
    let mut tries = MAX_TRIES * lines.len();
    while start < lines.len() && tries > 0 {
        // The one that ends the page before, but for its number.
        let before = out.last().filter(|run| {
            let last = &lines[run.range.end - 1];
            let between = &lines[run.range.end..start];
            last.page + 1 == lines[start].page
                && between.len() < 2
                && between
                    .iter()
                    .all(|line| line.page == last.page && is_page_number(line))
        });
        match Run::new(lines, start, before, look, &mut tries) {
            Ok(run) => {
                let from = out.last().map_or(0, |run| run.range.end);
                let first = above(&lines[..run.range.end], start, &run, look);
                if let Some(first) = first.filter(|&first| first >= from) {
                    let end = start - usize::from(is_page_number(&lines[start - 1]));
                    let (rows, places) = rows(&lines[first..end], &run.columns);
                    out.push(Run {
                        range: first..end,
                        columns: run.columns.clone(),
                        rows: rows.len(),
                        places,
                    });
                }
                start = run.range.end;
                out.push(run);
            }
            Err(next) => start = next,
        }
    }
    out
}

fn from_gaps(items: Vec<Item>, look: &Look, limits: &Limits) -> Result<Vec<Item>> {
    let mut out = Vec::with_capacity(items.len());
    let mut lines: Vec<Line> = Vec::new();
    let mut slots = 0;
    let mut flush = |lines: &mut Vec<Line>, out: &mut Vec<Item>| -> Result<()> {
        let found = aligned(lines, look);
        let mut rest = lines.drain(..);
        let mut at = 0;
        for Run {
            range,
            columns,
            rows,
            places,
        } in found
        {
            slots += (rows * columns.len()) as u64;
            limits.check_data_nodes(slots)?;
            let row = |_| columns.iter().map(|_| Slot::Cell(Vec::new())).collect();
            let mut table = Table {
                rows: (0..rows).map(row).collect(),
                ..Table::default()
            };
            out.extend(rest.by_ref().take(range.start - at).map(Item::Line));
            at = range.end;
            for (line, place) in rest.by_ref().take(range.len()).zip(places) {
                let cut = |n: &usize| place[*n].1 != place[*n + 1].1;
                let cuts: Vec<usize> = (0..place.len() - 1).filter(cut).collect();
                let parts = std::iter::once(0).chain(cuts.iter().map(|n| n + 1));
                let parts: Vec<_> = parts.map(|n| place[n]).collect();
                for (part, (row, column)) in line.cut(&cuts).into_iter().zip(parts) {
                    if let Slot::Cell(lines) = &mut table.rows[row][column] {
                        add(lines, part);
                    }
                }
            }
            out.push(Item::Table(table));
        }
        out.extend(rest.map(Item::Line));
        Ok(())
    };
    for item in items {
        match item {
            Item::Line(line) => lines.push(line),
            table => {
                flush(&mut lines, &mut out)?;
                out.push(table);
            }
        }
    }
    flush(&mut lines, &mut out)?;
    Ok(out)
}

/// The text of a row, to know a header that is shown again.
fn text(row: &[Slot]) -> String {
    cells(row).map(|(_, line)| line.text()).collect()
}

/// Joins a table that goes on at the top of the next page.
fn join_pages(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    for item in items {
        let mut next = match item {
            Item::Table(table) => table,
            line => {
                out.push(line);
                continue;
            }
        };
        next.ends = next.ends(|_| true);
        let is_number = |item: &Item| matches!(item, Item::Line(line) if is_page_number(line));
        let number = usize::from(out.last().is_some_and(is_number));
        let at = out.len() - number;
        match out[..at].last_mut() {
            Some(Item::Table(table)) if goes_on(table, &next) => table.append(next),
            _ => out.push(Item::Table(next)),
        }
    }
    out
}

/// A number alone in a line, such as `3`, `- 3 -` and `3/9`.
fn is_page_number(line: &Line) -> bool {
    let text = line.text();
    text.len() < 12
        && text.contains(|c: char| c.is_ascii_digit())
        && !text.contains(char::is_alphabetic)
}

/// Whether a row goes on in the first one of the next page: only one of them has the
/// first cell, and the text of another, which is of more than one line or the only one
/// there, runs on.
fn is_cut(last: &[Slot], first: &[Slot], ends: &[Ends]) -> bool {
    let is_empty = |row: &[Slot]| cells(row).next().is_none_or(|cell| cell.0 > 0);
    let is_only = cells(first).all(|cell| Some(cell.0) == cells(first).next().map(|cell| cell.0));
    let runs_on = |((a, b), end): ((&Slot, &Slot), &Ends)| match (a, b) {
        (Slot::Cell(a), Slot::Cell(b)) => match (a.last(), b.first()) {
            (Some(last), Some(first)) => {
                (is_only || a.len() + b.len() > 2) && !ends_early(last, first, end.1)
            }
            _ => false,
        },
        _ => false,
    };
    // Merged cells have no place for more text.
    let has_place = |cell: (usize, &Line)| matches!(last.get(cell.0), Some(Slot::Cell(_)));
    is_empty(last) != is_empty(first)
        && cells(first).all(has_place)
        && last.iter().zip(first).zip(ends).any(runs_on)
}

fn goes_on(table: &Table, next: &Table) -> bool {
    let (Some((_, last)), Some((_, first))) = (table.lines().next_back(), next.lines().next())
    else {
        return false;
    };
    last.page + 1 == first.page && are_near(&table.ends, &next.ends, first.size)
}
