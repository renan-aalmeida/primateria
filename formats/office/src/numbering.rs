//! How Word numbers lists, as RTF and DOC say it.

use std::collections::{HashMap, HashSet};

/// A level of a list: whether it has bullets, and its first number.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Level {
    pub(crate) bullet: bool,
    pub(crate) start: u64,
}

/// The lists of a file, and the uses of them that its paragraphs name. The uses
/// of a list count on from one another, but one with a first number of its own
/// counts afresh.
#[derive(Default)]
pub(crate) struct Numbering {
    pub(crate) lists: HashMap<i32, Vec<Level>>,
    /// The list of each use, and its own first numbers by level.
    pub(crate) uses: HashMap<i32, (i32, HashMap<u32, u64>)>,
    /// The uses and levels met so far.
    met: HashSet<(i32, u32)>,
    /// The count each list has going at each level, and where it started.
    counts: HashMap<(i32, u32), (u32, u64)>,
    made: u32,
}

impl Numbering {
    /// For the next paragraph, which names `number`: a name for its count, and
    /// where that started, `None` for bullets.
    pub(crate) fn item(&mut self, number: i32, level: u32) -> Option<(String, Option<u64>)> {
        let (list, starts) = self.uses.get(&number)?;
        let kind = self.lists.get(list)?.get(level as usize)?;
        if kind.bullet {
            return Some((format!("bullets {number}"), None));
        }
        let own = starts.get(&level).copied();
        // An item starts the levels below it over.
        self.counts
            .retain(|(other, at), _| other != list || *at <= level);
        if self.met.insert((number, level)) && own.is_some() {
            self.counts.remove(&(*list, level));
        }
        let (count, start) = *self.counts.entry((*list, level)).or_insert_with(|| {
            self.made += 1;
            (self.made, own.unwrap_or(kind.start))
        });
        Some((count.to_string(), Some(start)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_of_a_list_count_on_unless_they_have_a_start() {
        let mut numbering = Numbering::default();
        let level = Level {
            bullet: false,
            start: 1,
        };
        numbering.lists.insert(7, vec![level; 2]);
        for (number, own) in [(1, None), (2, None), (3, Some(5))] {
            let own = own.map(|start| (0, start)).into_iter().collect();
            numbering.uses.insert(number, (7, own));
        }
        let mut item = |number, level| numbering.item(number, level).unwrap();
        let first = item(1, 0);
        assert_eq!(first.1, Some(1));
        let nested = item(1, 1);
        assert_eq!(item(1, 1), nested);
        assert_eq!(item(2, 0), first);
        assert_ne!(item(1, 1), nested);
        let own = item(3, 0);
        assert_eq!(own.1, Some(5));
        assert_eq!(item(3, 0), own);
        assert_eq!(item(1, 0), own);
        assert_eq!(numbering.item(9, 0), None);
    }
}
