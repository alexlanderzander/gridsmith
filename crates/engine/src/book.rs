//! The workbook: sheets, cells, recalculation and undo history.
//!
//! Cells live in small shared blocks. Copying a whole workbook state only copies
//! pointers, and an edit duplicates just the blocks it touches. That makes undo,
//! and finding out what an edit changed, cheap.

use crate::addr::*;
use crate::eval::{is_supported, is_volatile, precedents, Ctx};
use crate::graph::{Graph, Key};
use crate::input::value_to_input;
use crate::ops::Op;
use crate::parser::{parse, Expr};
use crate::style::Styles;
use crate::value::{ErrorKind, Value};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

const BLOCK: u32 = 1024;
const MAX_UNDO: usize = 100;

#[derive(Debug)]
pub struct Formula {
    /// Without the leading =
    pub text: String,
    pub expr: Result<Expr, String>,
    /// First function used that this engine doesn't have.
    pub unsupported: Option<String>,
    volatile: bool,
}

impl Formula {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let expr = parse(&text);
        let (mut unsupported, mut volatile) = (None, false);
        if let Ok(e) = &expr {
            e.walk(&mut |e| {
                if let Expr::Call(n, _) = e {
                    volatile |= is_volatile(n);
                    if unsupported.is_none() && !is_supported(n) {
                        unsupported = Some(n.clone());
                    }
                }
            });
        }
        Formula { text, expr, unsupported, volatile }
    }
    /// True when this engine can calculate the formula itself.
    pub fn works(&self) -> bool {
        self.expr.is_ok() && self.unsupported.is_none()
    }
}

#[derive(Clone, Debug, Default)]
pub enum Content {
    #[default]
    Empty,
    Value(Value),
    Formula(Arc<Formula>),
}

impl PartialEq for Content {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (Content::Empty, Content::Empty) => true,
            (Content::Value(a), Content::Value(b)) => a == b,
            (Content::Formula(a), Content::Formula(b)) => Arc::ptr_eq(a, b) || a.text == b.text,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub content: Content,
    /// Result shown in the cell; for constants, the constant itself.
    pub value: Value,
    pub style: u32,
    /// The value came from the original Excel file because the formula can't be calculated here.
    pub kept: bool,
}

impl Cell {
    pub fn constant(v: Value, style: u32) -> Self {
        let content = if v == Value::Empty { Content::Empty } else { Content::Value(v.clone()) };
        Cell { content, value: v, style, kept: false }
    }
    pub fn formula(text: impl Into<String>, style: u32) -> Self {
        Cell { content: Content::Formula(Arc::new(Formula::new(text))), value: Value::Empty, style, kept: false }
    }
    /// A formula from a file with its last known result. The result is kept if we can't calculate it.
    pub fn imported(text: impl Into<String>, cached: Value, style: u32) -> Self {
        let f = Formula::new(text);
        let kept = !f.works();
        Cell { content: Content::Formula(Arc::new(f)), value: cached, style, kept }
    }
    pub fn expr(&self) -> Option<&Expr> {
        match &self.content {
            Content::Formula(f) => f.expr.as_ref().ok(),
            _ => None,
        }
    }
    pub fn formula_text(&self) -> Option<&str> {
        match &self.content {
            Content::Formula(f) => Some(&f.text),
            _ => None,
        }
    }
    /// What the formula bar shows.
    pub fn input(&self, styles: &Styles) -> String {
        match &self.content {
            Content::Empty => String::new(),
            Content::Value(v) => value_to_input(v, &styles.get(self.style).num_fmt),
            Content::Formula(f) => format!("={}", f.text),
        }
    }
    fn is_blank(&self) -> bool {
        self.content == Content::Empty && self.style == 0
    }
}

type Block = BTreeMap<u32, Cell>;

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub id: u32,
    pub name: String,
    /// Keyed by (column, row / 1024), so walking a column is a contiguous scan.
    blocks: BTreeMap<(u32, u32), Arc<Block>>,
    /// Pixels; only sizes that differ from the default.
    pub col_widths: BTreeMap<u32, f64>,
    pub row_heights: BTreeMap<u32, f64>,
    /// Formatting applied to entire columns or rows.
    pub col_styles: BTreeMap<u32, u32>,
    pub row_styles: BTreeMap<u32, u32>,
    pub merges: Vec<Range>,
    pub freeze_rows: u32,
    pub freeze_cols: u32,
}

impl Sheet {
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Sheet { id, name: name.into(), ..Default::default() }
    }
    pub fn get(&self, r: u32, c: u32) -> Option<&Cell> {
        self.blocks.get(&(c, r / BLOCK))?.get(&r)
    }
    pub fn value(&self, r: u32, c: u32) -> Option<&Value> {
        self.get(r, c).map(|x| &x.value)
    }
    pub fn set(&mut self, r: u32, c: u32, cell: Cell) {
        // A blank cell still matters if it overrides formatting of its row or column.
        if cell.is_blank() && self.line_style(r, c) == 0 {
            self.remove(r, c);
            return;
        }
        Arc::make_mut(self.blocks.entry((c, r / BLOCK)).or_default()).insert(r, cell);
    }
    pub fn remove(&mut self, r: u32, c: u32) {
        let key = (c, r / BLOCK);
        if let Some(b) = self.blocks.get_mut(&key).filter(|b| b.contains_key(&r)) {
            let b = Arc::make_mut(b);
            b.remove(&r);
            if b.is_empty() {
                self.blocks.remove(&key);
            }
        }
    }
    fn line_style(&self, r: u32, c: u32) -> u32 {
        self.row_styles.get(&r).or_else(|| self.col_styles.get(&c)).copied().unwrap_or(0)
    }
    /// The style in effect, including row and column formatting.
    pub fn style_at(&self, r: u32, c: u32) -> u32 {
        self.get(r, c).map_or_else(|| self.line_style(r, c), |x| x.style)
    }
    /// Filled cells in a range, column by column.
    pub fn iter_range<'a>(&'a self, r: &Range) -> impl Iterator<Item = (u32, u32, &'a Cell)> + 'a {
        let r = *r;
        let (b0, b1) = (r.r0 / BLOCK, r.r1 / BLOCK);
        self.blocks
            .range((r.c0, b0)..=(r.c1, b1))
            .filter(move |((_, b), _)| (b0..=b1).contains(b))
            .flat_map(move |((c, _), block)| block.range(r.r0..=r.r1).map(move |(row, cell)| (*row, *c, cell)))
    }
    pub fn iter(&self) -> impl Iterator<Item = (u32, u32, &Cell)> {
        self.blocks.iter().flat_map(|((c, _), b)| b.iter().map(move |(r, cell)| (*r, *c, cell)))
    }
    /// Number of rows and columns up to the last filled cell.
    pub fn used(&self) -> (u32, u32) {
        let rows = self.blocks.values().filter_map(|b| b.keys().next_back()).max().map_or(0, |r| r + 1);
        let cols = self.blocks.keys().next_back().map_or(0, |(c, _)| c + 1);
        (rows, cols)
    }
    /// Limits a range to the used part of the sheet; None if nothing is there.
    pub fn clip(&self, r: Range) -> Option<Range> {
        let (rows, cols) = self.used();
        (r.r0 < rows && r.c0 < cols).then(|| Range { r1: r.r1.min(rows - 1), c1: r.c1.min(cols - 1), ..r })
    }
    /// Replaces all cells at once.
    pub fn rebuild(&mut self, cells: Vec<(u32, u32, Cell)>) {
        let mut blocks: BTreeMap<(u32, u32), Block> = BTreeMap::new();
        for (r, c, cell) in cells {
            blocks.entry((c, r / BLOCK)).or_default().insert(r, cell);
        }
        self.blocks = blocks.into_iter().map(|(k, b)| (k, Arc::new(b))).collect();
    }
}

#[derive(Clone, Debug)]
pub struct Name {
    pub name: String,
    pub text: String,
    pub expr: Expr,
}

impl Name {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let expr = parse(&text).unwrap_or(Expr::error(ErrorKind::Name));
        Name { name: name.into(), text, expr }
    }
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub sheets: Vec<Arc<Sheet>>,
    /// Defined names, keyed in upper case.
    pub names: Arc<BTreeMap<String, Name>>,
}

impl State {
    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        self.sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name) || s.name.to_lowercase() == name.to_lowercase())
    }
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.sheets.iter().position(|s| s.id == id)
    }
    pub fn sheet(&self, id: u32) -> Option<&Sheet> {
        self.sheets.iter().find(|s| s.id == id).map(|s| &**s)
    }
}

#[derive(Debug, Clone)]
pub struct CellDiff {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    pub before: Option<Cell>,
    pub after: Option<Cell>,
}

/// Cells whose content, format or kept result differs. Results of formulas are not compared.
pub fn diff(before: &State, after: &State) -> Vec<CellDiff> {
    let mut out = Vec::new();
    let empty = Sheet::default();
    let ids: std::collections::BTreeSet<u32> = before.sheets.iter().chain(&after.sheets).map(|s| s.id).collect();
    for id in ids {
        let (a, b) = (before.sheet(id).unwrap_or(&empty), after.sheet(id).unwrap_or(&empty));
        let keys: std::collections::BTreeSet<_> = a.blocks.keys().chain(b.blocks.keys()).collect();
        for k in keys {
            let (x, y) = (a.blocks.get(k), b.blocks.get(k));
            if matches!((x, y), (Some(x), Some(y)) if Arc::ptr_eq(x, y)) {
                continue;
            }
            let rows: std::collections::BTreeSet<u32> =
                x.iter().chain(y.iter()).flat_map(|b| b.keys().copied()).collect();
            for r in rows {
                let (p, q) = (x.and_then(|b| b.get(&r)), y.and_then(|b| b.get(&r)));
                let same = match (p, q) {
                    (Some(p), Some(q)) => p.content == q.content && p.style == q.style && p.kept == q.kept,
                    _ => false,
                };
                if !same {
                    out.push(CellDiff { sheet: id, row: r, col: k.0, before: p.cloned(), after: q.cloned() });
                }
            }
        }
    }
    out
}

#[derive(Serialize, Debug, Default)]
pub struct Stats {
    pub count: u64,
    pub numbers: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Serialize, Debug)]
pub struct CellView {
    pub r: u32,
    pub c: u32,
    /// Display text
    pub t: String,
    /// Style index
    pub s: u32,
    /// n(umber), t(ext), b(oolean), e(rror) or blank
    pub k: &'static str,
    /// Colour set by the number format
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fc: Option<&'static str>,
    /// Result kept from Excel rather than calculated
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

#[derive(Default)]
pub struct Book {
    pub state: State,
    pub styles: Styles,
    /// Minutes the user's clock is ahead of UTC, for TODAY and NOW.
    pub utc_offset: i32,
    graph: Graph,
    undo: Vec<State>,
    redo: Vec<State>,
}

impl Book {
    /// A new workbook with one empty sheet.
    pub fn new() -> Self {
        let state = State { sheets: vec![Arc::new(Sheet::new(1, "Sheet1"))], names: Default::default() };
        Book { state, ..Default::default() }
    }

    /// Takes over a loaded workbook and calculates it.
    pub fn load(state: State, styles: Styles, utc_offset: i32) -> Self {
        let mut b = Book { state, styles, utc_offset, ..Default::default() };
        b.rebuild();
        b
    }

    pub fn next_sheet_id(&self) -> u32 {
        // Ids in the undo history stay reserved, so undo can't bring back a duplicate.
        let all = self.undo.iter().chain(&self.redo).chain([&self.state]);
        all.flat_map(|s| s.sheets.iter().map(|s| s.id)).max().unwrap_or(0) + 1
    }

    pub(crate) fn sheet_mut(&mut self, idx: usize) -> &mut Sheet {
        Arc::make_mut(&mut self.state.sheets[idx])
    }

    // --- recalculation ---

    fn link(&mut self, key: Key) {
        let Some(idx) = self.state.index_of(key.0) else { return };
        match self.state.sheets[idx].get(key.1, key.2).map(|c| &c.content) {
            Some(Content::Formula(f)) => {
                let mut refs = Vec::new();
                if let Ok(e) = &f.expr {
                    precedents(e, &self.state, idx, &mut refs);
                }
                let refs = refs.into_iter().map(|(i, r)| (self.state.sheets[i].id, r)).collect();
                self.graph.set(key, refs, f.volatile);
            }
            _ => self.graph.remove(key),
        }
    }

    /// Rebuilds all dependencies and calculates every formula.
    pub fn rebuild(&mut self) {
        self.relink();
        let all = self.graph.formulas().collect();
        self.calculate(all, true);
    }

    fn relink(&mut self) {
        self.graph = Graph::default();
        let mut keys = Vec::new();
        for s in &self.state.sheets {
            keys.extend(s.iter().filter(|x| matches!(x.2.content, Content::Formula(_))).map(|(r, c, _)| (s.id, r, c)));
        }
        keys.into_iter().for_each(|k| self.link(k));
    }

    /// Updates dependencies for the given cells and recalculates everything they affect.
    pub(crate) fn changed(&mut self, keys: Vec<Key>) {
        keys.iter().for_each(|k| self.link(*k));
        self.calculate(keys, false);
    }

    /// Refreshes TODAY, NOW and random numbers.
    pub fn refresh(&mut self) {
        self.calculate(Vec::new(), false);
    }

    fn calculate(&mut self, mut queue: Vec<Key>, all: bool) {
        queue.extend(self.graph.volatile.iter().copied());
        // Collect everything affected, counting how many affected inputs each cell waits for.
        let mut waiting: HashMap<Key, u32> = queue.iter().map(|k| (*k, 0)).collect();
        queue = waiting.keys().copied().collect();
        let seeds = waiting.clone();
        while let Some(k) = queue.pop() {
            self.graph.dependents(k, |d| {
                let n = waiting.entry(d).or_insert_with(|| {
                    queue.push(d);
                    0
                });
                *n += 1;
            });
        }
        let ids: HashMap<u32, usize> = self.state.sheets.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
        let now = crate::date::now(self.utc_offset);
        let mut ready: Vec<Key> = waiting.iter().filter(|(_, n)| **n == 0).map(|(k, _)| *k).collect();
        while let Some(k) = ready.pop() {
            waiting.remove(&k);
            if let Some(&i) = ids.get(&k.0) {
                self.evaluate(i, k.1, k.2, now, all || seeds.contains_key(&k));
            }
            self.graph.dependents(k, |d| {
                if let Some(n) = waiting.get_mut(&d) {
                    *n -= 1;
                    if *n == 0 {
                        ready.push(d);
                    }
                }
            });
        }
        // What's left is loops and the cells that depend on them. Only the loops themselves are
        // circular; the rest calculate normally and see the error in their inputs.
        for group in self.graph.loops(waiting.into_keys().collect()) {
            let circular = group.len() > 1 || {
                let mut own = false;
                self.graph.dependents(group[0], |d| own |= d == group[0]);
                own
            };
            for k @ (sheet, r, c) in group {
                let Some(&i) = ids.get(&sheet) else { continue };
                if circular {
                    self.store(i, r, c, Value::Error(ErrorKind::Circ), false);
                } else {
                    self.evaluate(i, r, c, now, all || seeds.contains_key(&k));
                }
            }
        }
    }

    fn evaluate(&mut self, i: usize, r: u32, c: u32, now: f64, keep: bool) {
        let Some(cell) = self.state.sheets[i].get(r, c) else { return };
        let Content::Formula(f) = &cell.content else { return };
        // A result from Excel stays valid until something it depends on changes.
        if cell.kept && keep {
            return;
        }
        let v = match &f.expr {
            Ok(e) => Ctx::new(&self.state, i, r, c, now).eval_cell(e),
            Err(_) => Value::Error(ErrorKind::Name),
        };
        self.store(i, r, c, v, false);
    }

    fn store(&mut self, i: usize, r: u32, c: u32, v: Value, kept: bool) {
        let Some(cell) = self.state.sheets[i].get(r, c) else { return };
        if (cell.value == v && cell.kept == kept) || !matches!(cell.content, Content::Formula(_)) {
            return;
        }
        let cell = Cell { value: v, kept, ..cell.clone() };
        self.sheet_mut(i).set(r, c, cell);
    }

    // --- undo ---

    pub(crate) fn remember(&mut self, before: State) {
        self.undo.push(before);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Steps back; returns the state before stepping, so callers can see what changed.
    pub fn undo(&mut self) -> Option<State> {
        let prev = self.undo.pop()?;
        let was = std::mem::replace(&mut self.state, prev);
        self.redo.push(was.clone());
        self.relink();
        self.refresh();
        Some(was)
    }

    pub fn redo(&mut self) -> Option<State> {
        let next = self.redo.pop()?;
        let was = std::mem::replace(&mut self.state, next);
        self.undo.push(was.clone());
        self.relink();
        self.refresh();
        Some(was)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Replaces the contents (to restore a version) as one undoable step.
    pub fn replace(&mut self, state: State) -> State {
        let before = std::mem::replace(&mut self.state, state);
        self.remember(before.clone());
        self.rebuild();
        before
    }

    // --- reading ---

    pub fn view(&self, sheet: u32, range: Range) -> Vec<CellView> {
        let Some(s) = self.state.sheet(sheet) else { return Vec::new() };
        s.iter_range(&range)
            .map(|(r, c, cell)| {
                let d = crate::format::display(&cell.value, &self.styles.get(cell.style).num_fmt);
                let k = match cell.value {
                    Value::Empty => "",
                    Value::Number(_) => "n",
                    Value::Text(_) => "t",
                    Value::Bool(_) => "b",
                    Value::Error(_) => "e",
                };
                CellView { r, c, t: d.text, s: cell.style, k, fc: d.color, kept: cell.kept }
            })
            .collect()
    }

    pub fn input(&self, sheet: u32, r: u32, c: u32) -> String {
        self.state.sheet(sheet).and_then(|s| s.get(r, c)).map_or(String::new(), |x| x.input(&self.styles))
    }

    /// What the formula bar shows, in the person's own number style.
    pub fn local_input(&self, sheet: u32, r: u32, c: u32) -> String {
        self.state.sheet(sheet).and_then(|s| s.get(r, c)).map_or(String::new(), |x| self.local(x))
    }

    fn local(&self, cell: &Cell) -> String {
        let s = cell.input(&self.styles);
        // Cells formatted as Text take everything literally.
        let literal = matches!(cell.content, Content::Value(Value::Text(_))) && self.styles.get(cell.style).num_fmt == "@";
        if literal { s } else { crate::region::to_local(&s) }
    }

    /// Translates typed text in an operation into the neutral form that is stored.
    pub fn neutral_op(&self, op: Op) -> Op {
        match op {
            Op::SetCells { sheet, mut cells } => {
                if let Some(s) = self.state.sheet(sheet) {
                    for (r, c, text) in &mut cells {
                        if text.starts_with('=') || self.styles.get(s.style_at(*r, *c)).num_fmt != "@" {
                            *text = crate::region::to_neutral(text);
                        }
                    }
                }
                Op::SetCells { sheet, cells }
            }
            Op::Batch { ops } => Op::Batch { ops: ops.into_iter().map(|o| self.neutral_op(o)).collect() },
            op => op,
        }
    }

    pub fn text(&self, sheet: u32, r: u32, c: u32) -> String {
        self.view(sheet, Range::cell(r, c)).pop().map_or(String::new(), |v| v.t)
    }

    /// Totals for the status bar.
    pub fn stats(&self, sheet: u32, ranges: &[Range]) -> Stats {
        let mut st = Stats { min: f64::INFINITY, max: f64::NEG_INFINITY, ..Default::default() };
        if let Some(s) = self.state.sheet(sheet) {
            for (_, _, c) in ranges.iter().flat_map(|r| s.iter_range(r)) {
                st.count += (c.value != Value::Empty) as u64;
                if let Value::Number(n) = c.value {
                    st.numbers += 1;
                    st.sum += n;
                    st.min = st.min.min(n);
                    st.max = st.max.max(n);
                }
            }
        }
        if st.numbers == 0 {
            (st.min, st.max) = (0.0, 0.0);
        }
        st
    }

    /// Where Ctrl+arrow goes: the end of the current block of data, or the start of the next one.
    pub fn edge(&self, sheet: u32, row: u32, col: u32, dr: i32, dc: i32) -> (u32, u32) {
        let Some(s) = self.state.sheet(sheet) else { return (row, col) };
        let down = dr != 0;
        let (pos, line, step) = if down { (row, col, dr.signum()) } else { (col, row, dc.signum()) };
        let last = if down { MAX_ROWS } else { MAX_COLS } - 1;
        let area = if down { Range::new(0, line, last, line) } else { Range::new(line, 0, line, last) };
        let mut filled: Vec<u32> = s
            .iter_range(&area)
            .filter(|(_, _, c)| c.value != Value::Empty)
            .map(|(r, c, _)| if down { r } else { c })
            .collect();
        filled.sort_unstable();
        let has = |p: u32| filled.binary_search(&p).is_ok();
        let next = pos as i64 + step as i64;
        let end = if step > 0 { last } else { 0 };
        let to = if !(0..=last as i64).contains(&next) {
            pos
        } else if has(pos) && has(next as u32) {
            let mut p = next as u32;
            while p != end && has((p as i64 + step as i64) as u32) {
                p = (p as i64 + step as i64) as u32;
            }
            p
        } else if step > 0 {
            filled.iter().copied().find(|p| *p > pos).unwrap_or(end)
        } else {
            filled.iter().rev().copied().find(|p| *p < pos).unwrap_or(end)
        };
        if down { (to, col) } else { (row, to) }
    }

    /// The block of filled cells around a cell, bounded by blank rows and columns.
    pub fn region(&self, sheet: u32, row: u32, col: u32) -> Range {
        let mut g = Range::cell(row, col);
        let Some(s) = self.state.sheet(sheet) else { return g };
        let any = |r: Range| s.iter_range(&r).any(|(_, _, c)| c.value != Value::Empty);
        loop {
            let old = g;
            let (r0, c0) = (g.r0.saturating_sub(1), g.c0.saturating_sub(1));
            let (r1, c1) = ((g.r1 + 1).min(MAX_ROWS - 1), (g.c1 + 1).min(MAX_COLS - 1));
            if r0 < g.r0 && any(Range::new(r0, c0, r0, c1)) {
                g.r0 = r0;
            }
            if r1 > g.r1 && any(Range::new(r1, c0, r1, c1)) {
                g.r1 = r1;
            }
            if c0 < g.c0 && any(Range::new(r0, c0, r1, c0)) {
                g.c0 = c0;
            }
            if c1 > g.c1 && any(Range::new(r0, c1, r1, c1)) {
                g.c1 = c1;
            }
            if g == old {
                return g;
            }
        }
    }

    /// Drops the undo history, for example after filling a new workbook from a file.
    pub fn forget_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Makes the last two operations undo as one, for adjustments that follow an edit.
    pub fn join_last(&mut self) {
        if self.undo.len() > 1 {
            self.undo.pop();
        }
    }

    /// New contents for cells whose contents include `query`, with it replaced (ignoring case).
    pub fn replacements(&self, sheet: u32, query: &str, text: &str, only: Option<(u32, u32)>) -> Vec<(u32, u32, String)> {
        let Some(s) = self.state.sheet(sheet).filter(|_| !query.is_empty()) else { return Vec::new() };
        let q: Vec<char> = query.to_lowercase().chars().collect();
        let same = |a: char, b: char| a.to_lowercase().eq(b.to_lowercase());
        s.iter()
            .filter(|(r, c, _)| only.is_none_or(|o| o == (*r, *c)))
            .filter_map(|(r, c, cell)| {
                let old: Vec<char> = self.local(cell).chars().collect();
                let (mut new, mut i, mut hit) = (String::new(), 0, false);
                while i < old.len() {
                    if old.len() - i >= q.len() && old[i..i + q.len()].iter().zip(&q).all(|(a, b)| same(*a, *b)) {
                        new.push_str(text);
                        i += q.len();
                        hit = true;
                    } else {
                        new.push(old[i]);
                        i += 1;
                    }
                }
                hit.then_some((r, c, new))
            })
            .collect()
    }

    /// Reverses the last operation without offering it for redo.
    pub fn take_back(&mut self) {
        if self.undo().is_some() {
            self.redo.pop();
        }
    }

    /// Cells whose shown text or formula contains `query`, in reading order.
    pub fn find(&self, sheet: u32, query: &str, limit: usize) -> Vec<(u32, u32)> {
        let q = query.to_lowercase();
        let Some(s) = self.state.sheet(sheet).filter(|_| !q.is_empty()) else { return Vec::new() };
        let mut hits: Vec<(u32, u32)> = s
            .iter()
            .filter(|(_, _, c)| {
                let shown = crate::format::display(&c.value, &self.styles.get(c.style).num_fmt).text;
                shown.to_lowercase().contains(&q)
                    || c.formula_text().is_some_and(|_| self.local(c).to_lowercase().contains(&q))
            })
            .map(|(r, c, _)| (r, c))
            .collect();
        hits.sort_unstable();
        hits.truncate(limit);
        hits
    }
}
