//! Every change to a workbook is one of these operations. They serialize to JSON, so the
//! same stream can drive the change log now and shared editing later.

use crate::addr::*;
use crate::book::*;
use crate::date;
use crate::input::{parse_input, Typed};
use crate::lexer::{rewrite_refs, shift_relative, End, Op as Operator, RefKind, RefTok, Rewrite};
use crate::parser::{parse_typed, Expr};
use crate::style::Border;
use crate::value::{ErrorKind, Value};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// (row, column, text as typed)
    SetCells { sheet: u32, cells: Vec<(u32, u32, String)> },
    /// Clears contents, or formats as well when `formats` is set.
    Clear { sheet: u32, range: Range, #[serde(default)] formats: bool },
    SetStyle { sheet: u32, range: Range, patch: serde_json::Map<String, serde_json::Value> },
    /// kind: all, outside, none, top, bottom, left or right
    SetBorders { sheet: u32, range: Range, kind: String, border: Border },
    InsertRows { sheet: u32, at: u32, count: u32 },
    DeleteRows { sheet: u32, at: u32, count: u32 },
    InsertCols { sheet: u32, at: u32, count: u32 },
    DeleteCols { sheet: u32, at: u32, count: u32 },
    Paste {
        from_sheet: u32,
        from: Range,
        sheet: u32,
        to: Range,
        #[serde(default)]
        cut: bool,
        #[serde(default)]
        values_only: bool,
    },
    /// Extends `from` over `to` (which contains it), continuing series.
    Fill { sheet: u32, from: Range, to: Range },
    Sort { sheet: u32, range: Range, col: u32, ascending: bool },
    Merge { sheet: u32, range: Range },
    Unmerge { sheet: u32, range: Range },
    SetColWidth { sheet: u32, from: u32, to: u32, width: f64 },
    SetRowHeight { sheet: u32, from: u32, to: u32, height: f64 },
    Freeze { sheet: u32, rows: u32, cols: u32 },
    AddSheet { name: Option<String>, index: Option<usize> },
    DuplicateSheet { sheet: u32 },
    RenameSheet { sheet: u32, name: String },
    DeleteSheet { sheet: u32 },
    MoveSheet { sheet: u32, index: usize },
    /// Several operations that succeed, fail and undo together.
    Batch { ops: Vec<Op> },
}

type Res<T> = Result<T, String>;

/// Largest area that one operation may fill cell by cell.
const MAX_AREA: u64 = 1_000_000;

fn check_area(r: &Range) -> Res<()> {
    if !r.in_bounds() {
        return Err("That's outside the sheet.".into());
    }
    if r.rows() as u64 * r.cols() as u64 > MAX_AREA {
        return Err("That selection is too large for this action. Try a smaller area.".into());
    }
    Ok(())
}

pub fn check_sheet_name(name: &str) -> Res<()> {
    let n = name.chars().count();
    if n == 0 || name.trim().is_empty() {
        return Err("A sheet name can't be blank.".into());
    }
    if n > 31 {
        return Err("A sheet name can have at most 31 characters.".into());
    }
    if name.contains(['[', ']', ':', '*', '?', '/', '\\']) || name.starts_with('\'') || name.ends_with('\'') {
        return Err("A sheet name can't contain [ ] : * ? / \\ or start or end with an apostrophe.".into());
    }
    Ok(())
}

fn text_of(cell: &Cell, new: String) -> Cell {
    Cell { content: Content::Formula(Arc::new(Formula::new(new))), ..cell.clone() }
}

/// Copies a cell to a new place, adjusting relative references.
fn shifted(cell: &Cell, dr: i64, dc: i64) -> Cell {
    match cell.formula_text() {
        Some(t) if dr != 0 || dc != 0 => Cell { kept: false, ..text_of(cell, shift_relative(t, dr, dc)) },
        _ => cell.clone(),
    }
}

/// Moves an index for an insertion (n > 0) or deletion (n < 0) at `at`. None if it was deleted.
fn moved(i: u32, at: u32, n: i64) -> Option<u32> {
    if i < at {
        Some(i)
    } else if n < 0 && (i as i64) < at as i64 - n {
        None
    } else {
        Some((i as i64 + n) as u32)
    }
}

/// Moves a first/last pair, shrinking it when part of it is deleted.
fn moved_span(a: u32, b: u32, at: u32, n: i64, max: u32) -> Option<(u32, u32)> {
    if n > 0 {
        let a = moved(a, at, n)?;
        return (a < max).then(|| (a, moved(b, at, n).unwrap().min(max - 1)));
    }
    let end = (at as i64 - n) as u32;
    let a2 = moved(a, at, n).unwrap_or(at);
    let b2 = match moved(b, at, n) {
        Some(b) => b,
        None if at == 0 => return None,
        None => at - 1,
    };
    ((a < at || b >= end) && a2 <= b2).then_some((a2, b2))
}

fn shift_ref(r: &RefTok, at: u32, n: i64, rows: bool) -> Rewrite {
    // Whole columns aren't affected by inserting rows, and vice versa.
    if (rows && r.kind == RefKind::Cols) || (!rows && r.kind == RefKind::Rows) {
        return Rewrite::Keep;
    }
    let range = r.range();
    let span = if rows {
        moved_span(range.r0, range.r1, at, n, MAX_ROWS)
    } else {
        moved_span(range.c0, range.c1, at, n, MAX_COLS)
    };
    let Some((a, b)) = span else { return Rewrite::RefError };
    let mut new = r.clone();
    let set = |e: &mut End, v: u32| if rows { e.row = v } else { e.col = v };
    let get = |e: &End| if rows { e.row } else { e.col };
    let ordered = get(&r.a) <= get(&r.b);
    set(&mut new.a, if ordered { a } else { b });
    set(&mut new.b, if ordered { b } else { a });
    if new == *r {
        Rewrite::Keep
    } else {
        Rewrite::Replace(new)
    }
}

impl Book {
    fn idx(&self, id: u32) -> Res<usize> {
        self.state.index_of(id).ok_or_else(|| "That sheet no longer exists.".to_string())
    }

    /// Applies an operation as one undoable step. Returns the state from before it.
    /// If it fails, nothing changes.
    pub fn apply(&mut self, op: &Op) -> Res<State> {
        let before = self.state.clone();
        match self.run(op) {
            Ok(()) => {
                self.remember(before.clone());
                Ok(before)
            }
            Err(e) => {
                self.state = before;
                if matches!(op, Op::Batch { .. }) {
                    self.rebuild();
                }
                Err(e)
            }
        }
    }

    fn run(&mut self, op: &Op) -> Res<()> {
        match op {
            Op::SetCells { sheet, cells } => {
                let i = self.idx(*sheet)?;
                let mut keys = Vec::with_capacity(cells.len());
                for (r, c, text) in cells {
                    if *r >= MAX_ROWS || *c >= MAX_COLS {
                        return Err("That's outside the sheet.".into());
                    }
                    let cell = self.typed_cell(i, *r, *c, text)?;
                    self.sheet_mut(i).set(*r, *c, cell);
                    keys.push((*sheet, *r, *c));
                }
                self.changed(keys);
            }
            Op::Clear { sheet, range, formats } => {
                let i = self.idx(*sheet)?;
                let s = &self.state.sheets[i];
                let cells: Vec<_> = s.iter_range(range).map(|(r, c, x)| (r, c, x.style)).collect();
                let s = self.sheet_mut(i);
                if *formats {
                    if range.rows() == MAX_ROWS {
                        s.col_styles.retain(|c, _| !(range.c0..=range.c1).contains(c));
                    }
                    if range.cols() == MAX_COLS {
                        s.row_styles.retain(|r, _| !(range.r0..=range.r1).contains(r));
                    }
                    s.merges.retain(|m| !m.intersects(range));
                }
                for (r, c, style) in &cells {
                    let style = if *formats { 0 } else { *style };
                    s.set(*r, *c, Cell { style, ..Default::default() });
                }
                self.changed(cells.into_iter().map(|(r, c, _)| (*sheet, r, c)).collect());
            }
            Op::SetStyle { sheet, range, patch } => {
                let mut cache: HashMap<u32, u32> = HashMap::new();
                self.restyle(*sheet, *range, |styles, base, _, _| match cache.get(&base) {
                    Some(s) => Ok(*s),
                    None => {
                        let s = styles.patch(base, patch)?;
                        cache.insert(base, s);
                        Ok(s)
                    }
                })?;
            }
            Op::SetBorders { sheet, range, kind, border } => {
                check_area(range)?;
                let g = *range;
                self.restyle(*sheet, g, |styles, base, r, c| {
                    let mut s = styles.get(base).clone();
                    let b = || Some(border.clone());
                    let edges = [
                        (&mut s.borders.top, r == g.r0, "top"),
                        (&mut s.borders.bottom, r == g.r1, "bottom"),
                        (&mut s.borders.left, c == g.c0, "left"),
                        (&mut s.borders.right, c == g.c1, "right"),
                    ];
                    for (edge, outer, name) in edges {
                        match kind.as_str() {
                            "all" => *edge = b(),
                            "none" => *edge = None,
                            "outside" if outer => *edge = b(),
                            k if k == name && outer => *edge = b(),
                            _ => {}
                        }
                    }
                    Ok(styles.add(s))
                })?;
            }
            Op::InsertRows { sheet, at, count } => self.shift(*sheet, *at, *count as i64, true)?,
            Op::DeleteRows { sheet, at, count } => self.shift(*sheet, *at, -(*count as i64), true)?,
            Op::InsertCols { sheet, at, count } => self.shift(*sheet, *at, *count as i64, false)?,
            Op::DeleteCols { sheet, at, count } => self.shift(*sheet, *at, -(*count as i64), false)?,
            Op::Paste { from_sheet, from, sheet, to, cut, values_only } => {
                self.paste(*from_sheet, *from, *sheet, *to, *cut, *values_only)?
            }
            Op::Fill { sheet, from, to } => self.fill(*sheet, *from, *to)?,
            Op::Sort { sheet, range, col, ascending } => self.sort(*sheet, *range, *col, *ascending)?,
            Op::Merge { sheet, range } => {
                let i = self.idx(*sheet)?;
                if !range.in_bounds() || range.is_cell() {
                    return Err("Select more than one cell to merge.".into());
                }
                // Like Excel, only the top-left cell keeps its contents.
                let cells: Vec<_> = self.state.sheets[i].iter_range(range).map(|(r, c, x)| (r, c, x.style)).collect();
                let s = self.sheet_mut(i);
                s.merges.retain(|m| !m.intersects(range));
                s.merges.push(*range);
                let mut keys = Vec::new();
                for (r, c, style) in cells.into_iter().filter(|(r, c, _)| (*r, *c) != (range.r0, range.c0)) {
                    s.set(r, c, Cell { style, ..Default::default() });
                    keys.push((*sheet, r, c));
                }
                self.changed(keys);
            }
            Op::Unmerge { sheet, range } => {
                let i = self.idx(*sheet)?;
                self.sheet_mut(i).merges.retain(|m| !m.intersects(range));
            }
            Op::SetColWidth { sheet, from, to, width } => {
                let i = self.idx(*sheet)?;
                let w = width.clamp(0.0, 1800.0);
                for c in *from..=(*to).min(MAX_COLS - 1) {
                    self.sheet_mut(i).col_widths.insert(c, w);
                }
            }
            Op::SetRowHeight { sheet, from, to, height } => {
                let i = self.idx(*sheet)?;
                if to.saturating_sub(*from) as u64 > MAX_AREA / 10 {
                    return Err("That's too many rows to resize at once.".into());
                }
                let h = height.clamp(0.0, 546.0);
                for r in *from..=(*to).min(MAX_ROWS - 1) {
                    self.sheet_mut(i).row_heights.insert(r, h);
                }
            }
            Op::Freeze { sheet, rows, cols } => {
                let i = self.idx(*sheet)?;
                let s = self.sheet_mut(i);
                (s.freeze_rows, s.freeze_cols) = ((*rows).min(1000), (*cols).min(200));
            }
            Op::AddSheet { name, index } => {
                let name = match name {
                    Some(n) => n.clone(),
                    None => {
                        let mut n = self.state.sheets.len() + 1;
                        while self.state.sheet_index(&format!("Sheet{n}")).is_some() {
                            n += 1;
                        }
                        format!("Sheet{n}")
                    }
                };
                self.check_free(&name, None)?;
                let sheet = Arc::new(Sheet::new(self.next_sheet_id(), name));
                let at = index.unwrap_or(usize::MAX).min(self.state.sheets.len());
                self.state.sheets.insert(at, sheet);
                self.rebuild(); // formulas may already mention the new name
            }
            Op::DuplicateSheet { sheet } => {
                let i = self.idx(*sheet)?;
                let mut s = (*self.state.sheets[i]).clone();
                let base: String = s.name.chars().take(26).collect();
                let name = (2..).map(|n| format!("{base} ({n})")).find(|n| self.state.sheet_index(n).is_none());
                s.name = name.unwrap();
                s.id = self.next_sheet_id();
                self.state.sheets.insert(i + 1, Arc::new(s));
                self.rebuild();
            }
            Op::RenameSheet { sheet, name } => {
                let i = self.idx(*sheet)?;
                self.check_free(name, Some(*sheet))?;
                let old = self.state.sheets[i].name.clone();
                self.sheet_mut(i).name = name.clone();
                self.rewrite_all(|_, r| match &r.sheet {
                    Some(s) if s.to_lowercase() == old.to_lowercase() => {
                        Rewrite::Replace(RefTok { sheet: Some(name.clone()), ..r.clone() })
                    }
                    _ => Rewrite::Keep,
                });
                self.rebuild();
            }
            Op::DeleteSheet { sheet } => {
                let i = self.idx(*sheet)?;
                if self.state.sheets.len() == 1 {
                    return Err("A workbook needs at least one sheet.".into());
                }
                let old = self.state.sheets.remove(i).name.to_lowercase();
                self.rewrite_all(|_, r| match &r.sheet {
                    Some(s) if s.to_lowercase() == old => Rewrite::RefError,
                    _ => Rewrite::Keep,
                });
                self.rebuild();
            }
            Op::Batch { ops } => {
                for op in ops {
                    if matches!(op, Op::Batch { .. }) {
                        return Err("Batches can't contain other batches.".into());
                    }
                    self.run(op)?;
                }
            }
            Op::MoveSheet { sheet, index } => {
                let i = self.idx(*sheet)?;
                let s = self.state.sheets.remove(i);
                let at = (*index).min(self.state.sheets.len());
                self.state.sheets.insert(at, s);
            }
        }
        Ok(())
    }

    fn check_free(&self, name: &str, own: Option<u32>) -> Res<()> {
        check_sheet_name(name)?;
        match self.state.sheet_index(name) {
            Some(i) if Some(self.state.sheets[i].id) != own => Err(format!("There's already a sheet named {name}.")),
            _ => Ok(()),
        }
    }

    fn typed_cell(&mut self, i: usize, r: u32, c: u32, text: &str) -> Res<Cell> {
        if text.chars().count() > 32767 {
            return Err("A cell can hold at most 32,767 characters.".into());
        }
        let style = self.state.sheets[i].style_at(r, c);
        let fmt = self.styles.get(style).num_fmt.clone();
        if fmt == "@" && !text.is_empty() {
            // Cells formatted as Text take everything literally.
            return Ok(Cell::constant(Value::text(text.strip_prefix('\'').unwrap_or(text)), style));
        }
        let (typed, implied) = parse_input(text);
        let (mut cell, implied) = match typed {
            Typed::Value(v) => (Cell::constant(v, style), implied.map(str::to_string)),
            Typed::Formula(f) => {
                let (text, expr) =
                    parse_typed(&f).map_err(|m| format!("There's a problem with this formula: {m}."))?;
                let implied = self.formula_format(i, &expr);
                (Cell::formula(text, style), implied)
            }
        };
        if let Some(f) = implied.filter(|_| fmt.eq_ignore_ascii_case("general")) {
            let patch = [("num_fmt".to_string(), serde_json::Value::String(f))].into_iter().collect();
            cell.style = self.styles.patch(style, &patch)?;
        }
        Ok(cell)
    }

    /// The number format a formula's result naturally has, taken from what it refers to.
    fn formula_format(&self, home: usize, e: &Expr) -> Option<String> {
        match e {
            Expr::Ref(r) => {
                let i = match &r.sheet {
                    Some(n) => self.state.sheet_index(n)?,
                    None => home,
                };
                let g = r.range();
                let f = &self.styles.get(self.state.sheets[i].style_at(g.r0, g.c0)).num_fmt;
                (!f.eq_ignore_ascii_case("general") && f != "@").then(|| f.clone())
            }
            Expr::Bin(op @ (Operator::Add | Operator::Sub), a, b) => {
                let (x, y) = (self.formula_format(home, a), self.formula_format(home, b));
                let is_date = |f: &Option<String>| f.as_deref().is_some_and(crate::format::is_date_format);
                // The gap between two dates is a number of days, not a date.
                if *op == Operator::Sub && is_date(&x) && is_date(&y) {
                    return None;
                }
                x.or(y)
            }
            Expr::Bin(op @ (Operator::Mul | Operator::Div), a, b) => {
                // Price times quantity is still money; a ratio of two amounts is just a number.
                let plain = |f: &String| !f.contains('%') && !crate::format::is_date_format(f);
                let x = self.formula_format(home, a).filter(plain);
                match (x, self.formula_format(home, b).filter(plain)) {
                    (Some(x), None) => Some(x),
                    (None, Some(y)) if *op == Operator::Mul => Some(y),
                    _ => None,
                }
            }
            Expr::Neg(e) => self.formula_format(home, e),
            Expr::Call(n, args) => match n.as_str() {
                "TODAY" | "DATE" | "EDATE" | "EOMONTH" | "WORKDAY" | "DATEVALUE" => Some("yyyy-mm-dd".into()),
                "NOW" => Some("yyyy-mm-dd hh:mm".into()),
                "TIME" | "TIMEVALUE" => Some("hh:mm".into()),
                "PMT" | "FV" | "PV" | "NPV" => Some("#,##0.00".into()),
                "IRR" => Some("0.00%".into()),
                "SUM" | "MIN" | "MAX" | "AVERAGE" | "MEDIAN" | "ROUND" | "ABS" => {
                    args.first().and_then(|a| self.formula_format(home, a))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn restyle(
        &mut self,
        sheet: u32,
        range: Range,
        mut f: impl FnMut(&mut crate::style::Styles, u32, u32, u32) -> Res<u32>,
    ) -> Res<()> {
        let i = self.idx(sheet)?;
        if !range.in_bounds() {
            return Err("That's outside the sheet.".into());
        }
        let mut styles = std::mem::take(&mut self.styles);
        let result = (|| {
            let s = self.sheet_mut(i);
            let (full_cols, full_rows) = (range.rows() == MAX_ROWS, range.cols() == MAX_COLS);
            if full_cols || full_rows {
                // Formatting whole columns or rows is stored once, plus cells that already exist.
                let cells: Vec<_> = s.iter_range(&range).map(|(r, c, x)| (r, c, x.clone())).collect();
                if full_cols {
                    for c in range.c0..=range.c1 {
                        let base = s.col_styles.get(&c).copied().unwrap_or(0);
                        s.col_styles.insert(c, f(&mut styles, base, 0, c)?);
                    }
                } else {
                    check_area(&Range { c1: 0, ..range })?;
                    for r in range.r0..=range.r1 {
                        let base = s.row_styles.get(&r).copied().unwrap_or(0);
                        s.row_styles.insert(r, f(&mut styles, base, r, 0)?);
                    }
                }
                for (r, c, mut cell) in cells {
                    cell.style = f(&mut styles, cell.style, r, c)?;
                    s.set(r, c, cell);
                }
                return Ok(());
            }
            check_area(&range)?;
            for r in range.r0..=range.r1 {
                for c in range.c0..=range.c1 {
                    let style = f(&mut styles, s.style_at(r, c), r, c)?;
                    let cell = s.get(r, c).cloned().unwrap_or_default();
                    s.set(r, c, Cell { style, ..cell });
                }
            }
            Ok(())
        })();
        self.styles = styles;
        result
    }

    /// Rewrites references in every formula and defined name. The closure gets the
    /// index of the sheet the formula is on (None for names).
    fn rewrite_all(&mut self, f: impl Fn(Option<usize>, &RefTok) -> Rewrite) {
        for i in 0..self.state.sheets.len() {
            let updates: Vec<_> = self.state.sheets[i]
                .iter()
                .filter_map(|(r, c, cell)| {
                    let new = rewrite_refs(cell.formula_text()?, |t| f(Some(i), t))?;
                    Some((r, c, text_of(cell, new)))
                })
                .collect();
            if !updates.is_empty() {
                let s = self.sheet_mut(i);
                updates.into_iter().for_each(|(r, c, cell)| s.set(r, c, cell));
            }
        }
        let names: Vec<_> = self
            .state
            .names
            .iter()
            .filter_map(|(k, n)| Some((k.clone(), Name::new(n.name.clone(), rewrite_refs(&n.text, |t| f(None, t))?))))
            .collect();
        if !names.is_empty() {
            Arc::make_mut(&mut self.state.names).extend(names);
        }
    }

    fn shift(&mut self, sheet: u32, at: u32, n: i64, rows: bool) -> Res<()> {
        let i = self.idx(sheet)?;
        let max = if rows { MAX_ROWS } else { MAX_COLS };
        if n == 0 || at >= max || n.unsigned_abs() > (max - if n < 0 { at } else { 0 }) as u64 {
            return Err("That's outside the sheet.".into());
        }
        let used = self.state.sheets[i].used();
        let last = if rows { used.0 } else { used.1 };
        if n > 0 && last > at && last as i64 + n > max as i64 {
            return Err("Inserting here would push cells off the end of the sheet.".into());
        }
        let s = self.sheet_mut(i);
        let cells = s
            .iter()
            .filter_map(|(r, c, cell)| {
                let (r, c) = if rows { (moved(r, at, n)?, c) } else { (r, moved(c, at, n)?) };
                Some((r, c, cell.clone()))
            })
            .collect();
        s.rebuild(cells);
        fn move_keys<T: Copy>(m: &mut BTreeMap<u32, T>, at: u32, n: i64, max: u32) {
            *m = m.iter().filter_map(|(k, v)| Some((moved(*k, at, n).filter(|k| *k < max)?, *v))).collect();
        }
        if rows {
            move_keys(&mut s.row_heights, at, n, max);
            move_keys(&mut s.row_styles, at, n, max);
        } else {
            move_keys(&mut s.col_widths, at, n, max);
            move_keys(&mut s.col_styles, at, n, max);
        }
        s.merges = std::mem::take(&mut s.merges)
            .into_iter()
            .filter_map(|mut m| {
                if rows {
                    (m.r0, m.r1) = moved_span(m.r0, m.r1, at, n, max)?;
                } else {
                    (m.c0, m.c1) = moved_span(m.c0, m.c1, at, n, max)?;
                }
                (!m.is_cell()).then_some(m)
            })
            .collect();
        let name = s.name.to_lowercase();
        self.rewrite_all(|home, r| {
            let hit = match &r.sheet {
                Some(s) => s.to_lowercase() == name,
                None => home == Some(i),
            };
            if hit { shift_ref(r, at, n, rows) } else { Rewrite::Keep }
        });
        self.rebuild();
        Ok(())
    }

    fn paste(&mut self, from_sheet: u32, from: Range, sheet: u32, to: Range, cut: bool, values_only: bool) -> Res<()> {
        let (si, di) = (self.idx(from_sheet)?, self.idx(sheet)?);
        // Whole-column copies only need the part of the sheet that's in use.
        let src_sheet = self.state.sheets[si].clone();
        let from = if from.rows() == MAX_ROWS || from.cols() == MAX_COLS {
            src_sheet.clip(from).unwrap_or(Range::cell(from.r0, from.c0))
        } else {
            from
        };
        check_area(&from)?;
        let (h, w) = (from.rows(), from.cols());
        // Pasting onto a larger selection repeats the copy if it fits evenly.
        let whole = to.rows() == MAX_ROWS || to.cols() == MAX_COLS;
        let tile = !cut && !whole && to.rows() % h == 0 && to.cols() % w == 0;
        let (th, tw) = if tile { (to.rows(), to.cols()) } else { (h, w) };
        if to.r0 as u64 + th as u64 > MAX_ROWS as u64 || to.c0 as u64 + tw as u64 > MAX_COLS as u64 {
            return Err("There isn't enough room to paste here.".into());
        }
        let dest = Range::new(to.r0, to.c0, to.r0 + th - 1, to.c0 + tw - 1);
        check_area(&dest)?;

        let mut out = Vec::with_capacity(th as usize * tw as usize);
        for r in 0..th {
            for c in 0..tw {
                let (sr, sc) = (from.r0 + r % h, from.c0 + c % w);
                let (tr, tc) = (dest.r0 + r, dest.c0 + c);
                let mut cell = src_sheet.get(sr, sc).cloned().unwrap_or_default();
                if values_only {
                    cell = Cell::constant(cell.value.clone(), self.state.sheets[di].style_at(tr, tc));
                } else {
                    cell.style = src_sheet.style_at(sr, sc);
                    if !cut {
                        cell = shifted(&cell, tr as i64 - sr as i64, tc as i64 - sc as i64);
                    }
                }
                out.push((tr, tc, cell));
            }
        }
        let merges: Vec<Range> = src_sheet.merges.iter().filter(|m| from.contains_range(m)).copied().collect();
        if cut {
            let old: Vec<_> = src_sheet.iter_range(&from).map(|(r, c, _)| (r, c)).collect();
            let s = self.sheet_mut(si);
            old.into_iter().for_each(|(r, c)| s.remove(r, c));
            s.merges.retain(|m| !from.contains_range(m));
        }
        let s = self.sheet_mut(di);
        if !values_only {
            s.merges.retain(|m| !m.intersects(&dest));
            for m in merges {
                for (tr, tc) in (0..th / h).flat_map(|a| (0..tw / w).map(move |b| (a * h, b * w))) {
                    let (r, c) = (m.r0 - from.r0 + dest.r0 + tr, m.c0 - from.c0 + dest.c0 + tc);
                    s.merges.push(Range::new(r, c, r + m.rows() - 1, c + m.cols() - 1));
                }
            }
        }
        out.into_iter().for_each(|(r, c, cell)| s.set(r, c, cell));

        if !cut {
            self.changed(dest_keys(sheet, dest));
            return Ok(());
        }
        // After a move, formulas keep pointing at the same data in its new place.
        let (dr, dc) = (dest.r0 as i64 - from.r0 as i64, dest.c0 as i64 - from.c0 as i64);
        let src_name = self.state.sheets[si].name.clone();
        let dst_name = self.state.sheets[di].name.clone();
        let relocate = |t: &RefTok, was_on: Option<usize>, now_on: Option<usize>| {
            let target = match &t.sheet {
                Some(n) if n.to_lowercase() == src_name.to_lowercase() => Some(si),
                Some(_) => return Rewrite::Keep,
                None => was_on,
            };
            let mut n = t.clone();
            let end = if target == Some(si) && from.contains_range(&t.range()) {
                for e in [&mut n.a, &mut n.b] {
                    e.row = (e.row as i64 + dr) as u32;
                    e.col = (e.col as i64 + dc) as u32;
                }
                Some(di)
            } else {
                target
            };
            let name = if end == Some(di) { &dst_name } else { &src_name };
            if t.sheet.is_some() || end != now_on {
                if end == Some(di) || end == Some(si) {
                    n.sheet = Some(name.clone());
                }
            }
            if n == *t { Rewrite::Keep } else { Rewrite::Replace(n) }
        };
        for i in 0..self.state.sheets.len() {
            let updates: Vec<_> = self.state.sheets[i]
                .iter()
                .filter_map(|(r, c, cell)| {
                    let was = if i == di && dest.contains(r, c) { si } else { i };
                    let new = rewrite_refs(cell.formula_text()?, |t| relocate(t, Some(was), Some(i)))?;
                    Some((r, c, text_of(cell, new)))
                })
                .collect();
            if !updates.is_empty() {
                let s = self.sheet_mut(i);
                updates.into_iter().for_each(|(r, c, cell)| s.set(r, c, cell));
            }
        }
        let names: Vec<_> = self
            .state
            .names
            .iter()
            .filter_map(|(k, n)| {
                Some((k.clone(), Name::new(n.name.clone(), rewrite_refs(&n.text, |t| relocate(t, None, None))?)))
            })
            .collect();
        if !names.is_empty() {
            Arc::make_mut(&mut self.state.names).extend(names);
        }
        self.rebuild();
        Ok(())
    }

    fn fill(&mut self, sheet: u32, from: Range, to: Range) -> Res<()> {
        let i = self.idx(sheet)?;
        check_area(&to)?;
        if !to.contains_range(&from) || (to.r0, to.r1) != (from.r0, from.r1) && (to.c0, to.c1) != (from.c0, from.c1) {
            return Err("Fill can only go in one direction at a time.".into());
        }
        let down = (to.c0, to.c1) == (from.c0, from.c1);
        let s = self.state.sheets[i].clone();
        // Work line by line: columns when filling up or down, rows when filling sideways.
        let (lines, len) = if down { (from.c0..=from.c1, from.rows()) } else { (from.r0..=from.r1, from.cols()) };
        let (start, first, last) = if down { (from.r0, to.r0, to.r1) } else { (from.c0, to.c0, to.c1) };
        let mut out = Vec::new();
        for line in lines {
            let at = |p: u32| if down { (p, line) } else { (line, p) };
            let cells: Vec<Cell> = (0..len)
                .map(|k| {
                    let (r, c) = at(start + k);
                    let mut x = s.get(r, c).cloned().unwrap_or_default();
                    x.style = s.style_at(r, c);
                    x
                })
                .collect();
            let series = Series::detect(&cells, &|c| crate::format::is_date_format(&self.styles.get(c.style).num_fmt));
            for p in (first..=last).filter(|p| !(start..start + len).contains(p)) {
                let k = p as i64 - start as i64;
                let from_k = k.rem_euclid(len as i64);
                let base = &cells[from_k as usize];
                let d = k - from_k;
                let cell = match series.at(k) {
                    Some(v) => Cell::constant(v, base.style),
                    None if down => shifted(base, d, 0),
                    None => shifted(base, 0, d),
                };
                let (r, c) = at(p);
                out.push((r, c, cell));
            }
        }
        let keys = out.iter().map(|(r, c, _)| (sheet, *r, *c)).collect();
        let s = self.sheet_mut(i);
        out.into_iter().for_each(|(r, c, cell)| s.set(r, c, cell));
        self.changed(keys);
        Ok(())
    }

    fn sort(&mut self, sheet: u32, range: Range, col: u32, ascending: bool) -> Res<()> {
        let i = self.idx(sheet)?;
        let s = self.state.sheets[i].clone();
        let Some(range) = s.clip(range) else { return Ok(()) };
        check_area(&range)?;
        if s.merges.iter().any(|m| m.intersects(&range)) {
            return Err("Unmerge the cells in this area before sorting it.".into());
        }
        let mut rows: Vec<u32> = (range.r0..=range.r1).collect();
        let blank = Value::Empty;
        rows.sort_by(|a, b| {
            let (x, y) = (s.value(*a, col).unwrap_or(&blank), s.value(*b, col).unwrap_or(&blank));
            match (x == &blank, y == &blank) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater, // blanks go last either way
                (false, true) => Ordering::Less,
                _ if ascending => x.compare(y),
                _ => y.compare(x),
            }
        });
        let mut out = Vec::new();
        for (k, src) in rows.iter().enumerate() {
            let dst = range.r0 + k as u32;
            if dst == *src {
                continue;
            }
            for c in range.c0..=range.c1 {
                let cell = s.get(*src, c).cloned().unwrap_or_default();
                out.push((dst, c, shifted(&cell, dst as i64 - *src as i64, 0)));
            }
        }
        let keys = out.iter().map(|(r, c, _)| (sheet, *r, *c)).collect();
        let s = self.sheet_mut(i);
        out.into_iter().for_each(|(r, c, cell)| s.set(r, c, cell));
        self.changed(keys);
        Ok(())
    }
}

fn dest_keys(sheet: u32, r: Range) -> Vec<(u32, u32, u32)> {
    (r.r0..=r.r1).flat_map(|row| (r.c0..=r.c1).map(move |c| (sheet, row, c))).collect()
}

/// A pattern that dragging the fill handle continues.
enum Series {
    Linear { first: f64, step: f64 },
    /// Text ending in a number, such as "Week 1": prefix, number, step, zero-padded width
    Numbered(String, i64, i64, usize),
    /// Month and day names: the list, starting position, step, abbreviated?
    Names(&'static [&'static str], i64, i64, bool),
    None,
}

impl Series {
    /// One series covering several cells, if they are evenly spaced.
    fn stepped(each: &[Series]) -> Option<Series> {
        match each {
            [Series::Numbered(p, a, _, w), Series::Numbered(_, b, _, _), ..] => {
                let fits = |(k, s): (usize, &Series)| matches!(s, Series::Numbered(q, n, _, _) if q == p && *n == a + (b - a) * k as i64);
                each.iter().enumerate().all(fits).then(|| Series::Numbered(p.clone(), *a, b - a, *w))
            }
            [Series::Names(list, a, _, short), Series::Names(_, b, _, _), ..] => {
                let len = list.len() as i64;
                let step = (b - a).rem_euclid(len);
                // Dec, Nov, Oct counts backwards.
                let step = if step > len / 2 { step - len } else { step };
                let fits = |(k, s): (usize, &Series)| {
                    matches!(s, Series::Names(l, n, _, _) if std::ptr::eq(*l, *list) && (a + step * k as i64 - n).rem_euclid(len) == 0)
                };
                each.iter().enumerate().all(fits).then_some(Series::Names(list, *a, step, *short))
            }
            _ => None,
        }
    }

    fn detect(cells: &[Cell], is_date: &dyn Fn(&Cell) -> bool) -> Series {
        let vals: Option<Vec<&Value>> =
            cells.iter().map(|c| if let Content::Value(v) = &c.content { Some(v) } else { None }).collect();
        let Some(vals) = vals else { return Series::None };
        let nums: Option<Vec<f64>> = vals.iter().map(|v| if let Value::Number(n) = v { Some(*n) } else { None }).collect();
        if let Some(n) = nums {
            if n.len() == 1 {
                return if is_date(&cells[0]) { Series::Linear { first: n[0], step: 1.0 } } else { Series::None };
            }
            let step = n[1] - n[0];
            let even = n.windows(2).all(|w| (w[1] - w[0] - step).abs() <= step.abs().max(1.0) * 1e-9);
            return if even { Series::Linear { first: n[0], step } } else { Series::None };
        }
        if vals.len() > 1 {
            // "Jan, Feb" or "Week 1, Week 3": each cell alone is a series, a fixed step apart.
            let each: Vec<Series> = cells.iter().map(|c| Series::detect(std::slice::from_ref(c), is_date)).collect();
            return Series::stepped(&each).unwrap_or(Series::None);
        }
        let [Value::Text(s)] = vals[..] else { return Series::None };
        for list in [&date::MONTHS[..], &date::DAYS[..]] {
            for (i, name) in list.iter().enumerate() {
                if name.eq_ignore_ascii_case(s) || name[..3].eq_ignore_ascii_case(s) {
                    return Series::Names(list, i as i64, 1, s.len() == 3);
                }
            }
        }
        let digits = s.bytes().rev().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || digits > 9 || digits == s.len() {
            return Series::None;
        }
        let (prefix, n) = s.split_at(s.len() - digits);
        Series::Numbered(prefix.to_string(), n.parse().unwrap(), 1, if n.starts_with('0') { digits } else { 0 })
    }

    /// The value `k` places after the first cell.
    fn at(&self, k: i64) -> Option<Value> {
        match self {
            Series::Linear { first, step } => {
                // Trim noise such as 0.30000000000000004.
                let v = first + step * k as f64;
                Some(crate::value::number_to_text(v).parse().map_or(Value::Error(ErrorKind::Num), Value::num))
            }
            Series::Numbered(p, n, step, w) => Some(Value::Text(format!("{p}{:0w$}", (n + step * k).abs(), w = *w))),
            Series::Names(list, i, step, short) => {
                let name = list[(i + step * k).rem_euclid(list.len() as i64) as usize];
                Some(Value::text(if *short { &name[..3] } else { name }))
            }
            Series::None => None,
        }
    }
}
