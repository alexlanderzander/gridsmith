//! Tracks which formulas depend on which cells, so an edit recalculates only what it affects.

use crate::addr::Range;
use std::collections::{HashMap, HashSet};

/// (sheet id, row, column)
pub type Key = (u32, u32, u32);

/// Ranges up to this many cells are stored cell by cell, which makes lookups immediate.
const SMALL: u64 = 16;
/// Ranges wider than this are kept in one list per sheet instead of one per column.
const WIDE: u32 = 64;

#[derive(Default)]
pub struct Graph {
    precedents: HashMap<Key, Vec<(u32, Range)>>,
    points: HashMap<Key, HashSet<Key>>,
    columns: HashMap<(u32, u32), Vec<(Range, Key)>>,
    wide: HashMap<u32, Vec<(Range, Key)>>,
    pub volatile: HashSet<Key>,
}

fn small(r: &Range) -> bool {
    r.rows() as u64 * r.cols() as u64 <= SMALL
}

fn cells(r: Range) -> impl Iterator<Item = (u32, u32)> {
    (r.r0..=r.r1).flat_map(move |row| (r.c0..=r.c1).map(move |c| (row, c)))
}

impl Graph {
    pub fn set(&mut self, key: Key, precedents: Vec<(u32, Range)>, volatile: bool) {
        self.remove(key);
        for (sheet, r) in &precedents {
            if small(r) {
                for (row, c) in cells(*r) {
                    self.points.entry((*sheet, row, c)).or_default().insert(key);
                }
            } else if r.cols() > WIDE {
                self.wide.entry(*sheet).or_default().push((*r, key));
            } else {
                for c in r.c0..=r.c1 {
                    self.columns.entry((*sheet, c)).or_default().push((*r, key));
                }
            }
        }
        if volatile {
            self.volatile.insert(key);
        }
        self.precedents.insert(key, precedents);
    }

    pub fn remove(&mut self, key: Key) {
        let Some(old) = self.precedents.remove(&key) else { return };
        self.volatile.remove(&key);
        for (sheet, r) in old {
            if small(&r) {
                for (row, c) in cells(r) {
                    if let Some(s) = self.points.get_mut(&(sheet, row, c)) {
                        s.remove(&key);
                        if s.is_empty() {
                            self.points.remove(&(sheet, row, c));
                        }
                    }
                }
            } else if r.cols() > WIDE {
                if let Some(v) = self.wide.get_mut(&sheet) {
                    v.retain(|(_, k)| *k != key);
                }
            } else {
                for c in r.c0..=r.c1 {
                    if let Some(v) = self.columns.get_mut(&(sheet, c)) {
                        v.retain(|(_, k)| *k != key);
                    }
                }
            }
        }
    }

    pub fn formulas(&self) -> impl Iterator<Item = Key> + '_ {
        self.precedents.keys().copied()
    }

    pub fn dependents(&self, (sheet, row, col): Key, mut f: impl FnMut(Key)) {
        if let Some(s) = self.points.get(&(sheet, row, col)) {
            s.iter().for_each(|k| f(*k));
        }
        let lists = [self.columns.get(&(sheet, col)), self.wide.get(&sheet)];
        for (r, k) in lists.into_iter().flatten().flatten() {
            if r.contains(row, col) {
                f(*k);
            }
        }
    }

    /// Groups cells that depend on each other (Tarjan's algorithm, without recursion).
    /// Every group comes after the groups it depends on.
    pub fn loops(&self, nodes: HashSet<Key>) -> Vec<Vec<Key>> {
        let next = |k: Key| {
            let mut v = Vec::new();
            self.dependents(k, |d| {
                if nodes.contains(&d) {
                    v.push(d);
                }
            });
            v
        };
        let mut order: HashMap<Key, usize> = HashMap::new();
        let mut low: HashMap<Key, usize> = HashMap::new();
        let mut open: HashSet<Key> = HashSet::new();
        let (mut stack, mut groups) = (Vec::new(), Vec::new());
        for root in &nodes {
            if order.contains_key(root) {
                continue;
            }
            let mut work = vec![(*root, None::<Vec<Key>>)];
            while let Some((k, todo)) = work.pop() {
                let mut todo = todo.unwrap_or_else(|| {
                    let n = order.len();
                    order.insert(k, n);
                    low.insert(k, n);
                    stack.push(k);
                    open.insert(k);
                    next(k)
                });
                match todo.pop() {
                    Some(d) if !order.contains_key(&d) => {
                        work.push((k, Some(todo)));
                        work.push((d, None));
                    }
                    Some(d) => {
                        if open.contains(&d) {
                            let l = low[&k].min(order[&d]);
                            low.insert(k, l);
                        }
                        work.push((k, Some(todo)));
                    }
                    None => {
                        if let Some((parent, _)) = work.last() {
                            let l = low[parent].min(low[&k]);
                            low.insert(*parent, l);
                        }
                        if low[&k] == order[&k] {
                            let at = stack.iter().rposition(|x| *x == k).unwrap();
                            let group = stack.split_off(at);
                            for x in &group {
                                open.remove(x);
                            }
                            groups.push(group);
                        }
                    }
                }
            }
        }
        groups.reverse();
        groups
    }
}
