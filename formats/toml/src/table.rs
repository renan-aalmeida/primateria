//! The table tree a TOML document builds, with the TOML 1.0 rules on which
//! table may be defined or extended, and how.
//!
//! Tables live in an arena and are referred to by index. Each records how it
//! came to exist:
//! - `Implicit`: created as a parent by a `[a.b]` header. A later `[a]` may
//!   define it, and dotted keys may extend it (it then counts as `Dotted`).
//! - `Header`: defined by `[x]`, or an element of `[[x]]`. It is never
//!   defined again, and dotted keys never enter it.
//! - `Dotted`: created by a dotted key. Only dotted keys of the same section
//!   extend it: a header never defines it, but may define sub-tables in it.
//!   Dotted keys of a later section cannot reach it, because they start at a
//!   table that the header would have had to define first.
//!
//! Inline tables and static arrays are plain values: nothing extends them.

use std::collections::HashMap;

use primateria_core::{Error, Limits, Result};

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

pub(crate) const ROOT: usize = 0;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Kind {
    #[default]
    Implicit,
    Header,
    Dotted,
}

#[derive(Debug)]
enum Node {
    Value(Value),
    Table(usize),
    /// An array of tables; never empty.
    Array(Vec<usize>),
}

#[derive(Debug, Default)]
struct Table {
    index: HashMap<String, usize>,
    entries: Vec<(String, Node)>,
    kind: Kind,
    /// Nesting of arrays and maps; the root table is 1.
    depth: u32,
}

/// What a key holds in a table, copied out so the tree can be changed.
enum Slot {
    Missing,
    Table(usize),
    /// The last element of an array of tables.
    Array(usize),
    /// The error for treating this value as a table.
    Value(&'static str),
}

pub(crate) struct Tree<'a> {
    tables: Vec<Table>,
    limits: &'a Limits,
    nodes: u64,
}

impl<'a> Tree<'a> {
    /// A tree holding the empty root table.
    pub(crate) fn new(limits: &'a Limits) -> Result<Self> {
        let mut tree = Tree {
            tables: Vec::new(),
            limits,
            nodes: 0,
        };
        tree.new_table(Kind::Header, 1)?;
        Ok(tree)
    }

    /// Counts one more value against `max_data_nodes`.
    pub(crate) fn count(&mut self) -> Result<()> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)
    }

    pub(crate) fn check_depth(&self, depth: u32) -> Result<()> {
        self.limits.check_data_depth(depth)
    }

    pub(crate) fn depth(&self, table: usize) -> u32 {
        self.tables[table].depth
    }

    /// `[keys]`: the table it defines, from here on the current one.
    pub(crate) fn open_table(&mut self, keys: &[String]) -> Result<usize> {
        let (last, parents) = split(keys)?;
        let parent = self.header_parent(parents)?;
        match self.slot(parent, last) {
            Slot::Missing => self.child(parent, last, Kind::Header),
            Slot::Table(id) if self.tables[id].kind == Kind::Implicit => {
                self.tables[id].kind = Kind::Header;
                Ok(id)
            }
            Slot::Table(_) | Slot::Array(_) => Err(Error::Corrupt("toml: table defined twice")),
            Slot::Value(message) => Err(Error::Corrupt(message)),
        }
    }

    /// `[[keys]]`: appends a table to the array of tables and returns it.
    pub(crate) fn open_array(&mut self, keys: &[String]) -> Result<usize> {
        let (last, parents) = split(keys)?;
        let parent = self.header_parent(parents)?;
        let depth = self.tables[parent].depth.saturating_add(2);
        match self.slot(parent, last) {
            Slot::Missing => {
                self.check_depth(depth - 1)?;
                self.count()?;
                let id = self.new_table(Kind::Header, depth)?;
                self.add(parent, last, Node::Array(vec![id]));
                Ok(id)
            }
            Slot::Array(_) => {
                let id = self.new_table(Kind::Header, depth)?;
                let table = &mut self.tables[parent];
                if let Some(&at) = table.index.get(last) {
                    if let Node::Array(elements) = &mut table.entries[at].1 {
                        elements.push(id);
                    }
                }
                Ok(id)
            }
            Slot::Table(_) => Err(Error::Corrupt("toml: table defined twice")),
            Slot::Value(message) => Err(Error::Corrupt(message)),
        }
    }

    /// The table that `parents.last = value` writes into, from `table`:
    /// walks the dotted key's parents, creating `Dotted` tables.
    pub(crate) fn dotted_parent(&mut self, table: usize, parents: &[String]) -> Result<usize> {
        let mut id = table;
        for key in parents {
            id = match self.slot(id, key) {
                Slot::Missing => self.child(id, key, Kind::Dotted)?,
                Slot::Table(child) if self.tables[child].kind != Kind::Header => {
                    self.tables[child].kind = Kind::Dotted;
                    child
                }
                Slot::Table(_) | Slot::Array(_) => {
                    return Err(Error::Corrupt("toml: dotted key redefines a table"))
                }
                Slot::Value(message) => return Err(Error::Corrupt(message)),
            };
        }
        Ok(id)
    }

    /// `Corrupt("toml: duplicate key")` if `table` already has `key`.
    pub(crate) fn insert(&mut self, table: usize, key: &str, value: Value) -> Result<()> {
        if self.tables[table].index.contains_key(key) {
            return Err(Error::Corrupt("toml: duplicate key"));
        }
        self.add(table, key, Node::Value(value));
        Ok(())
    }

    /// A table for an inline table's keys; `finish_inline` makes it a value.
    pub(crate) fn new_inline(&mut self, depth: u32) -> Result<usize> {
        self.new_table(Kind::Dotted, depth)
    }

    /// The inline table as a value. Every table made since `new_inline(table)`
    /// belongs to it, so the arena shrinks back.
    pub(crate) fn finish_inline(&mut self, table: usize) -> Value {
        let value = self.take(table);
        self.tables.truncate(table);
        value
    }

    pub(crate) fn into_value(mut self) -> Value {
        self.take(ROOT)
    }

    /// The table `[parents]` names, for a header: creates `Implicit` tables
    /// and enters the last element of arrays of tables.
    fn header_parent(&mut self, parents: &[String]) -> Result<usize> {
        let mut id = ROOT;
        for key in parents {
            id = match self.slot(id, key) {
                Slot::Missing => self.child(id, key, Kind::Implicit)?,
                Slot::Table(child) | Slot::Array(child) => child,
                Slot::Value(message) => return Err(Error::Corrupt(message)),
            };
        }
        Ok(id)
    }

    fn slot(&self, table: usize, key: &str) -> Slot {
        let table = &self.tables[table];
        let Some(&at) = table.index.get(key) else {
            return Slot::Missing;
        };
        match &table.entries[at].1 {
            Node::Table(id) => Slot::Table(*id),
            Node::Array(elements) => elements.last().map_or(Slot::Missing, |&id| Slot::Array(id)),
            Node::Value(Value::Map(_)) => Slot::Value("toml: inline tables are immutable"),
            Node::Value(Value::Array(_)) => Slot::Value("toml: static arrays are immutable"),
            Node::Value(_) => Slot::Value("toml: key already holds a value"),
        }
    }

    fn new_table(&mut self, kind: Kind, depth: u32) -> Result<usize> {
        self.check_depth(depth)?;
        self.count()?;
        self.tables.push(Table {
            kind,
            depth,
            ..Table::default()
        });
        Ok(self.tables.len() - 1)
    }

    fn child(&mut self, parent: usize, key: &str, kind: Kind) -> Result<usize> {
        let id = self.new_table(kind, self.tables[parent].depth.saturating_add(1))?;
        self.add(parent, key, Node::Table(id));
        Ok(id)
    }

    fn add(&mut self, table: usize, key: &str, node: Node) {
        let table = &mut self.tables[table];
        table.index.insert(key.to_owned(), table.entries.len());
        table.entries.push((key.to_owned(), node));
    }

    /// Moves a table out of the arena as a `Value::Map`, keys in insertion
    /// order. Recursion is bounded by `max_data_depth`.
    fn take(&mut self, table: usize) -> Value {
        let entries = std::mem::take(&mut self.tables[table]).entries;
        let map = entries
            .into_iter()
            .map(|(key, node)| {
                let value = match node {
                    Node::Value(value) => value,
                    Node::Table(id) => self.take(id),
                    Node::Array(ids) => {
                        Value::Array(ids.into_iter().map(|id| self.take(id)).collect())
                    }
                };
                (key.into(), value)
            })
            .collect();
        Value::Map(map)
    }
}

/// `keys` as (last, parents); a key always has at least one part.
fn split(keys: &[String]) -> Result<(&String, &[String])> {
    keys.split_last()
        .ok_or(Error::Corrupt("toml: expected a key"))
}
