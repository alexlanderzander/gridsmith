//! Evaluates parsed formulas against the workbook.

use crate::addr::Range;
use crate::book::{Sheet, State};
use crate::criteria::Criteria;
use crate::lexer::{Op, RefKind, RefTok};
use crate::parser::Expr;
use crate::scalar::scalar_fn;
use crate::value::{ErrorKind, Value};
use std::cell::Cell as StdCell;
use std::cmp::Ordering;

pub(crate) type Res<T> = Result<T, ErrorKind>;

/// Functions that need references, lazy arguments or whole lists. Everything else is in scalar.rs.
const RANGE_FUNCTIONS: &[&str] = &[
    "SUM", "AVERAGE", "COUNT", "COUNTA", "COUNTBLANK", "MIN", "MAX", "PRODUCT", "MEDIAN", "MODE", "MODE.SNGL",
    "STDEV", "STDEV.S", "STDEV.P", "STDEVP", "VAR", "VAR.S", "VAR.P", "VARP", "LARGE", "SMALL", "RANK", "RANK.EQ",
    "PERCENTILE", "PERCENTILE.INC", "QUARTILE", "QUARTILE.INC", "SUMSQ", "SUMPRODUCT", "SUBTOTAL", "SUMIF", "SUMIFS",
    "COUNTIF", "COUNTIFS", "AVERAGEIF", "AVERAGEIFS", "MINIFS", "MAXIFS", "IF", "IFS", "SWITCH", "CHOOSE", "IFERROR",
    "IFNA", "AND", "OR", "XOR", "VLOOKUP", "HLOOKUP", "XLOOKUP", "LOOKUP", "INDEX", "MATCH", "ROW", "COLUMN", "ROWS",
    "COLUMNS", "CONCAT", "TEXTJOIN", "NPV", "IRR", "TODAY", "NOW", "RAND", "RANDBETWEEN", "NETWORKDAYS", "WORKDAY",
    "TRUE", "FALSE", "PI", "NA",
];

pub fn is_supported(name: &str) -> bool {
    RANGE_FUNCTIONS.contains(&name) || crate::scalar::SCALAR_FUNCTIONS.contains(&name)
}

pub fn is_volatile(name: &str) -> bool {
    matches!(name, "TODAY" | "NOW" | "RAND" | "RANDBETWEEN")
}

pub fn function_names() -> Vec<&'static str> {
    let mut v: Vec<_> = RANGE_FUNCTIONS.iter().chain(crate::scalar::SCALAR_FUNCTIONS).copied().collect();
    v.sort_unstable();
    v
}

/// Upper bound on cells expanded into memory by one formula.
const MAX_ARRAY: usize = 4_000_000;

#[derive(Clone, Copy, Debug)]
struct Area {
    sheet: usize,
    range: Range,
}

#[derive(Clone, Debug)]
struct Arr {
    rows: usize,
    cols: usize,
    data: Vec<Value>,
}

impl Arr {
    /// Reads with broadcasting: single rows, columns and cells repeat.
    fn at(&self, r: usize, c: usize) -> Value {
        let r = if self.rows == 1 { 0 } else { r };
        let c = if self.cols == 1 { 0 } else { c };
        if r < self.rows && c < self.cols {
            self.data[r * self.cols + c].clone()
        } else {
            Value::Error(ErrorKind::Na)
        }
    }
}

#[derive(Clone, Debug)]
enum Val {
    V(Value),
    A(Area),
    M(Arr),
    Missing,
}

impl From<Value> for Val {
    fn from(v: Value) -> Self {
        Val::V(v)
    }
}

fn number(n: f64) -> Res<Val> {
    Ok(Val::V(Value::num(n)))
}

pub struct Ctx<'a> {
    pub st: &'a State,
    pub sheet: usize,
    pub row: u32,
    pub col: u32,
    pub now: f64,
    name_depth: StdCell<u32>,
}

thread_local!(static SEED: StdCell<u64> = const { StdCell::new(0) });

fn random() -> f64 {
    SEED.with(|s| {
        let mut x = s.get();
        if x == 0 {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            x = t.map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.set(x);
        (x >> 11) as f64 / (1u64 << 53) as f64
    })
}

impl<'a> Ctx<'a> {
    pub fn new(st: &'a State, sheet: usize, row: u32, col: u32, now: f64) -> Self {
        Ctx { st, sheet, row, col, now, name_depth: StdCell::new(0) }
    }

    /// Evaluates a whole cell formula to the single value the cell shows.
    pub fn eval_cell(&self, e: &Expr) -> Value {
        let v = match self.eval(e) {
            Val::V(v) => v,
            Val::A(a) if a.range.is_cell() => self.cell(a.sheet, a.range.r0, a.range.c0),
            Val::M(m) if m.data.len() == 1 => m.data.into_iter().next().unwrap(),
            // Showing just the first item would look right and be wrong, so say so instead.
            Val::A(_) | Val::M(_) => Value::Error(ErrorKind::Spill),
            Val::Missing => Value::Empty,
        };
        if v == Value::Empty {
            Value::Number(0.0)
        } else {
            v
        }
    }

    fn sheet_at(&self, i: usize) -> &'a Sheet {
        &self.st.sheets[i]
    }

    fn cell(&self, sheet: usize, r: u32, c: u32) -> Value {
        self.sheet_at(sheet).value(r, c).cloned().unwrap_or_default()
    }

    fn resolve(&self, r: &RefTok) -> Res<Area> {
        let sheet = match &r.sheet {
            Some(n) => self.st.sheet_index(n).ok_or(ErrorKind::Ref)?,
            None => self.sheet,
        };
        Ok(Area { sheet, range: r.range() })
    }

    /// Cuts whole-column and whole-row references down to the part of the sheet in use.
    fn clip(&self, a: Area) -> Range {
        let mut r = a.range;
        if r.rows() == crate::addr::MAX_ROWS || r.cols() == crate::addr::MAX_COLS {
            let (rows, cols) = self.sheet_at(a.sheet).used();
            if r.rows() == crate::addr::MAX_ROWS {
                r.r1 = rows.max(1) - 1;
            }
            if r.cols() == crate::addr::MAX_COLS {
                r.c1 = cols.max(1) - 1;
            }
        }
        r
    }

    fn arr(&self, v: Val) -> Res<Arr> {
        Ok(match v {
            Val::V(v) => Arr { rows: 1, cols: 1, data: vec![v] },
            Val::Missing => Arr { rows: 1, cols: 1, data: vec![Value::Empty] },
            Val::M(m) => m,
            Val::A(a) => {
                let r = self.clip(a);
                let (rows, cols) = (r.rows() as usize, r.cols() as usize);
                if rows * cols > MAX_ARRAY {
                    return Err(ErrorKind::Num);
                }
                let mut data = vec![Value::Empty; rows * cols];
                for (row, col, cell) in self.sheet_at(a.sheet).iter_range(&r) {
                    data[(row - r.r0) as usize * cols + (col - r.c0) as usize] = cell.value.clone();
                }
                Arr { rows, cols, data }
            }
        })
    }

    fn is_multi(v: &Val) -> bool {
        match v {
            Val::A(a) => !a.range.is_cell(),
            Val::M(m) => m.data.len() != 1,
            _ => false,
        }
    }

    fn scalar(&self, v: Val) -> Value {
        match v {
            Val::V(v) => v,
            Val::A(a) if a.range.is_cell() => self.cell(a.sheet, a.range.r0, a.range.c0),
            Val::M(m) if m.data.len() == 1 => m.data[0].clone(),
            Val::Missing => Value::Empty,
            _ => Value::Error(ErrorKind::Value),
        }
    }

    /// Applies a function to each position of its arguments, repeating single values.
    fn lift(&self, args: Vec<Val>, f: impl Fn(&[Value]) -> Res<Value>) -> Res<Val> {
        let one = |vals: &[Value]| f(vals).unwrap_or_else(Value::Error);
        if !args.iter().any(Self::is_multi) {
            let vals: Vec<Value> = args.into_iter().map(|a| self.scalar(a)).collect();
            return Ok(Val::V(one(&vals)));
        }
        let arrs = args.into_iter().map(|a| self.arr(a)).collect::<Res<Vec<_>>>()?;
        let rows = arrs.iter().map(|a| a.rows).max().unwrap_or(1);
        let cols = arrs.iter().map(|a| a.cols).max().unwrap_or(1);
        if rows * cols > MAX_ARRAY {
            return Err(ErrorKind::Num);
        }
        let mut data = Vec::with_capacity(rows * cols);
        let mut vals = Vec::with_capacity(arrs.len());
        for r in 0..rows {
            for c in 0..cols {
                vals.clear();
                vals.extend(arrs.iter().map(|a| a.at(r, c)));
                data.push(one(&vals));
            }
        }
        Ok(Val::M(Arr { rows, cols, data }))
    }

    fn eval(&self, e: &Expr) -> Val {
        self.try_eval(e).unwrap_or_else(|e| Val::V(Value::Error(e)))
    }

    fn try_eval(&self, e: &Expr) -> Res<Val> {
        match e {
            Expr::Lit(v) => Ok(Val::V(v.clone())),
            Expr::Missing => Ok(Val::Missing),
            Expr::Array(rows, cols, data) => Ok(Val::M(Arr { rows: *rows, cols: *cols, data: data.clone() })),
            Expr::Ref(r) => self.resolve(r).map(Val::A),
            Expr::Name(n) => {
                let def = self.st.names.get(n).ok_or(ErrorKind::Name)?;
                // Names may refer to each other; stop if they go in circles.
                if self.name_depth.get() > 16 {
                    return Err(ErrorKind::Circ);
                }
                self.name_depth.set(self.name_depth.get() + 1);
                let v = self.eval(&def.expr);
                self.name_depth.set(self.name_depth.get() - 1);
                Ok(v)
            }
            Expr::Pos(e) => Ok(self.eval(e)),
            Expr::Neg(e) => self.lift(vec![self.eval(e)], |v| Ok(Value::num(-v[0].as_num()?))),
            Expr::Percent(e) => self.lift(vec![self.eval(e)], |v| Ok(Value::num(v[0].as_num()? / 100.0))),
            Expr::Bin(op, a, b) => self.lift(vec![self.eval(a), self.eval(b)], |v| binary(*op, &v[0], &v[1])),
            Expr::Call(name, args) => self.call(name, args),
        }
    }

    fn arg(&self, args: &[Expr], i: usize) -> Res<Val> {
        args.get(i).map(|e| self.eval(e)).ok_or(ErrorKind::Value)
    }
    fn val(&self, args: &[Expr], i: usize) -> Res<Value> {
        self.arg(args, i).map(|v| self.scalar(v))
    }
    fn num(&self, args: &[Expr], i: usize) -> Res<f64> {
        self.val(args, i)?.as_num()
    }
    fn num_or(&self, args: &[Expr], i: usize, default: f64) -> Res<f64> {
        match args.get(i) {
            None | Some(Expr::Missing) => Ok(default),
            _ => self.num(args, i),
        }
    }
    fn area(&self, args: &[Expr], i: usize) -> Res<Area> {
        match self.arg(args, i)? {
            Val::A(a) => Ok(a),
            Val::V(Value::Error(e)) => Err(e),
            _ => Err(ErrorKind::Value),
        }
    }

    /// Visits every value in the arguments. `direct` is true for values written in the formula itself.
    fn visit(&self, args: &[Expr], mut f: impl FnMut(&Value, bool) -> Res<()>) -> Res<()> {
        for a in args {
            match self.eval(a) {
                Val::V(v) => f(&v, true)?,
                Val::Missing => f(&Value::Empty, true)?,
                Val::M(m) => m.data.iter().try_for_each(|v| f(v, false))?,
                Val::A(a) => {
                    for (_, _, c) in self.sheet_at(a.sheet).iter_range(&a.range) {
                        f(&c.value, false)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Numbers in the arguments; text and blanks inside ranges are ignored, as in SUM.
    fn numbers(&self, args: &[Expr]) -> Res<Vec<f64>> {
        let mut out = Vec::new();
        self.visit(args, |v, direct| {
            match v {
                Value::Number(n) => out.push(*n),
                Value::Error(e) => return Err(*e),
                v if direct => out.push(v.as_num()?),
                _ => {}
            }
            Ok(())
        })?;
        Ok(out)
    }

    fn call(&self, name: &str, args: &[Expr]) -> Res<Val> {
        match name {
            "SUM" | "AVERAGE" | "MIN" | "MAX" | "PRODUCT" | "MEDIAN" | "MODE" | "MODE.SNGL" | "STDEV" | "STDEV.S"
            | "STDEV.P" | "STDEVP" | "VAR" | "VAR.S" | "VAR.P" | "VARP" | "SUMSQ" => {
                aggregate(name, self.numbers(args)?).and_then(number)
            }
            "COUNT" => {
                let mut n = 0;
                self.visit(args, |v, direct| {
                    n += (matches!(v, Value::Number(_)) || (direct && v.as_num().is_ok())) as u32;
                    Ok(())
                })?;
                number(n as f64)
            }
            "COUNTA" => {
                let mut n = 0;
                self.visit(args, |v, _| {
                    n += (*v != Value::Empty) as u32;
                    Ok(())
                })?;
                number(n as f64)
            }
            "COUNTBLANK" => {
                let a = self.area(args, 0)?;
                let filled = self
                    .sheet_at(a.sheet)
                    .iter_range(&a.range)
                    .filter(|(_, _, c)| c.value != Value::Empty && c.value != Value::Text(String::new()))
                    .count();
                number(a.range.rows() as f64 * a.range.cols() as f64 - filled as f64)
            }
            "LARGE" | "SMALL" => {
                let mut v = self.numbers(&args[..args.len().min(1)])?;
                let k = self.num(args, 1)?.ceil();
                if k < 1.0 || k > v.len() as f64 {
                    return Err(ErrorKind::Num);
                }
                v.sort_by(f64::total_cmp);
                let k = k as usize;
                number(if name == "SMALL" { v[k - 1] } else { v[v.len() - k] })
            }
            "RANK" | "RANK.EQ" => {
                let x = self.num(args, 0)?;
                let v = self.numbers(args.get(1..2).ok_or(ErrorKind::Value)?)?;
                let asc = self.num_or(args, 2, 0.0)? != 0.0;
                if !v.contains(&x) {
                    return Err(ErrorKind::Na);
                }
                number(1.0 + v.iter().filter(|y| if asc { **y < x } else { **y > x }).count() as f64)
            }
            "PERCENTILE" | "PERCENTILE.INC" | "QUARTILE" | "QUARTILE.INC" => {
                let mut v = self.numbers(&args[..args.len().min(1)])?;
                let mut k = self.num(args, 1)?;
                if name.starts_with('Q') {
                    k = k.trunc() / 4.0;
                }
                if v.is_empty() || !(0.0..=1.0).contains(&k) {
                    return Err(ErrorKind::Num);
                }
                v.sort_by(f64::total_cmp);
                let pos = k * (v.len() - 1) as f64;
                let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
                number(v[lo] + (v[hi] - v[lo]) * (pos - lo as f64))
            }
            "SUMPRODUCT" => {
                let arrs = (0..args.len()).map(|i| self.arr(self.arg(args, i)?)).collect::<Res<Vec<_>>>()?;
                let first = arrs.first().ok_or(ErrorKind::Value)?;
                if arrs.iter().any(|a| (a.rows, a.cols) != (first.rows, first.cols)) {
                    return Err(ErrorKind::Value);
                }
                let mut total = 0.0;
                for i in 0..first.data.len() {
                    let mut p = 1.0;
                    for a in &arrs {
                        p *= match &a.data[i] {
                            Value::Number(n) => *n,
                            Value::Error(e) => return Err(*e),
                            _ => 0.0,
                        };
                    }
                    total += p;
                }
                number(total)
            }
            "SUBTOTAL" => self.subtotal(args),
            "SUMIF" | "COUNTIF" | "AVERAGEIF" | "SUMIFS" | "COUNTIFS" | "AVERAGEIFS" | "MINIFS" | "MAXIFS" => {
                self.conditional(name, args)
            }
            "IF" => {
                let cond = self.arg(args, 0)?;
                if Self::is_multi(&cond) {
                    let yes = self.arg(args, 1)?;
                    let no = args.get(2).map_or(Val::V(Value::Bool(false)), |e| self.eval(e));
                    return self.lift(vec![cond, yes, no], |v| {
                        Ok(if v[0].as_bool()? { v[1].clone() } else { v[2].clone() })
                    });
                }
                if self.scalar(cond).as_bool()? {
                    self.arg(args, 1)
                } else {
                    Ok(args.get(2).map_or(Val::V(Value::Bool(false)), |e| self.eval(e)))
                }
            }
            "IFS" => {
                for i in (0..args.len()).step_by(2) {
                    if self.val(args, i)?.as_bool()? {
                        return self.arg(args, i + 1);
                    }
                }
                Err(ErrorKind::Na)
            }
            "SWITCH" => {
                let x = self.val(args, 0)?;
                if let Value::Error(e) = x {
                    return Err(e);
                }
                let mut i = 1;
                while i + 1 < args.len() {
                    if self.val(args, i)?.compare(&x) == Ordering::Equal {
                        return self.arg(args, i + 1);
                    }
                    i += 2;
                }
                self.arg(args, i).map_err(|_| ErrorKind::Na)
            }
            "CHOOSE" => {
                let i = self.num(args, 0)?;
                if i < 1.0 || i >= args.len() as f64 {
                    return Err(ErrorKind::Value);
                }
                self.arg(args, i as usize)
            }
            "IFERROR" | "IFNA" => {
                let only_na = name == "IFNA";
                let v = self.arg(args, 0)?;
                let alt = |e: ErrorKind| !only_na || e == ErrorKind::Na;
                if Self::is_multi(&v) {
                    let other = self.arg(args, 1)?;
                    return self.lift(vec![v, other], |v| {
                        Ok(if matches!(v[0], Value::Error(e) if alt(e)) { v[1].clone() } else { v[0].clone() })
                    });
                }
                match self.scalar(v.clone()) {
                    Value::Error(e) if alt(e) => self.arg(args, 1),
                    _ => Ok(v),
                }
            }
            "AND" | "OR" | "XOR" => {
                let (mut all, mut any, mut odd, mut seen) = (true, false, false, false);
                self.visit(args, |v, direct| {
                    let b = match v {
                        Value::Text(_) | Value::Empty if !direct => return Ok(()),
                        v => v.as_bool()?,
                    };
                    seen = true;
                    all &= b;
                    any |= b;
                    odd ^= b;
                    Ok(())
                })?;
                if !seen {
                    return Err(ErrorKind::Value);
                }
                Ok(Value::Bool(match name {
                    "AND" => all,
                    "OR" => any,
                    _ => odd,
                })
                .into())
            }
            "VLOOKUP" | "HLOOKUP" => {
                let key = self.val(args, 0)?;
                let table = self.arg(args, 1)?;
                let n = self.num(args, 2)?;
                let approx = match args.get(3) {
                    None => true,
                    _ => self.val(args, 3)?.as_bool()?,
                };
                if n < 1.0 {
                    return Err(ErrorKind::Value);
                }
                let (rows, cols) = self.dims(&table);
                let vertical = name == "VLOOKUP";
                if n > if vertical { cols } else { rows } as f64 {
                    return Err(ErrorKind::Ref);
                }
                let n = n as usize;
                let keys = if vertical { self.slice(&table, None, Some(1))? } else { self.slice(&table, Some(1), None)? };
                let i = self.find(&key, &keys, if approx { Mode::Below } else { Mode::Wild })?;
                if vertical {
                    self.slice(&table, Some(i + 1), Some(n))
                } else {
                    self.slice(&table, Some(n), Some(i + 1))
                }
            }
            "MATCH" => {
                let key = self.val(args, 0)?;
                let list = self.arg(args, 1)?;
                let mode = match self.num_or(args, 2, 1.0)? {
                    0.0 => Mode::Wild,
                    m if m > 0.0 => Mode::Below,
                    _ => Mode::Descending,
                };
                number(self.find(&key, &list, mode)? as f64 + 1.0)
            }
            "XLOOKUP" => {
                let key = self.val(args, 0)?;
                let list = self.arg(args, 1)?;
                let out = self.arg(args, 2)?;
                let mode = match self.num_or(args, 4, 0.0)? as i32 {
                    0 => Mode::Exact,
                    -1 => Mode::NextSmaller,
                    1 => Mode::NextLarger,
                    2 => Mode::Wild,
                    _ => return Err(ErrorKind::Value),
                };
                let backwards = self.num_or(args, 5, 1.0)? < 0.0;
                let (rows, cols) = self.dims(&list);
                let found = if backwards { self.find_last(&key, &list, mode) } else { self.find(&key, &list, mode) };
                match found {
                    Ok(i) if cols == 1 && self.dims(&out).0 == rows => self.slice(&out, Some(i + 1), None),
                    Ok(i) if rows == 1 && self.dims(&out).1 == cols => self.slice(&out, None, Some(i + 1)),
                    Ok(_) => Err(ErrorKind::Value),
                    Err(ErrorKind::Na) if args.len() > 3 && args[3] != Expr::Missing => self.arg(args, 3),
                    Err(e) => Err(e),
                }
            }
            "LOOKUP" => {
                let key = self.val(args, 0)?;
                let list = self.arg(args, 1)?;
                let i = self.find(&key, &list, Mode::Below)?;
                let out = if args.len() > 2 { self.arg(args, 2)? } else { list };
                let (rows, _) = self.dims(&out);
                if rows == 1 {
                    self.slice(&out, Some(1), Some(i + 1))
                } else {
                    self.slice(&out, Some(i + 1), Some(1))
                }
            }
            "INDEX" => {
                let table = self.arg(args, 0)?;
                if let Val::V(Value::Error(e)) = table {
                    return Err(e);
                }
                let (rows, cols) = self.dims(&table);
                let (mut r, mut c) = (self.num_or(args, 1, 0.0)?, self.num_or(args, 2, 0.0)?);
                // With one index into a single row, that index picks the column.
                if args.len() == 2 && rows == 1 && cols > 1 {
                    (r, c) = (1.0, r);
                }
                if r < 0.0 || c < 0.0 {
                    return Err(ErrorKind::Value);
                }
                let pick = |n: f64| (n >= 1.0).then_some(n as usize);
                self.slice(&table, pick(r), pick(c))
            }
            "ROW" | "COLUMN" => {
                let r = if args.is_empty() { Range::cell(self.row, self.col) } else { self.area(args, 0)?.range };
                number(if name == "ROW" { r.r0 } else { r.c0 } as f64 + 1.0)
            }
            "ROWS" | "COLUMNS" => {
                let d = self.dims(&self.arg(args, 0)?);
                number(if name == "ROWS" { d.0 } else { d.1 } as f64)
            }
            "CONCAT" | "TEXTJOIN" => {
                let join = name == "TEXTJOIN";
                let sep = if join { self.val(args, 0)?.as_text()? } else { String::new() };
                let skip = join && self.val(args, 1)?.as_bool()?;
                let mut items = Vec::new();
                for a in args.iter().skip(if join { 2 } else { 0 }) {
                    // Expanding gives reading order (row by row), which matters for text.
                    for v in self.arr(self.eval(a))?.data {
                        let t = v.as_text()?;
                        if !(skip && t.is_empty()) {
                            items.push(t);
                        }
                    }
                }
                let s = items.join(&sep);
                if s.len() > 32767 * 4 {
                    return Err(ErrorKind::Value);
                }
                Ok(Value::Text(s).into())
            }
            "NPV" => {
                let rate = self.num(args, 0)?;
                let v = self.numbers(&args[1..])?;
                number(v.iter().enumerate().map(|(i, x)| x / (1.0 + rate).powi(i as i32 + 1)).sum())
            }
            "IRR" => irr(&self.numbers(&args[..args.len().min(1)])?, self.num_or(args, 1, 0.1)?).and_then(number),
            "TODAY" => number(self.now.floor()),
            "NOW" => number(self.now),
            "RAND" => number(random()),
            "RANDBETWEEN" => {
                let (a, b) = (self.num(args, 0)?.ceil(), self.num(args, 1)?.floor());
                if a > b {
                    return Err(ErrorKind::Num);
                }
                number((a + (random() * (b - a + 1.0)).floor()).min(b))
            }
            "NETWORKDAYS" | "WORKDAY" => {
                let start = self.num(args, 0)?.floor();
                let n = self.num(args, 1)?.trunc();
                let holidays = self.numbers(args.get(2..3).unwrap_or(&[]))?;
                let works = |d: f64| !matches!(crate::date::weekday(d), 0 | 6) && !holidays.contains(&d);
                if name == "NETWORKDAYS" {
                    if (start - n).abs() > 3_000_000.0 {
                        return Err(ErrorKind::Num);
                    }
                    let (lo, hi) = (start.min(n) as i64, start.max(n) as i64);
                    let count = (lo..=hi).filter(|d| works(*d as f64)).count() as f64;
                    return number(if n < start { -count } else { count });
                }
                let (mut d, mut left) = (start, n.abs());
                while left > 0.0 {
                    d += n.signum();
                    if !(0.0..crate::date::MAX_SERIAL).contains(&d) {
                        return Err(ErrorKind::Num);
                    }
                    left -= works(d) as u8 as f64;
                }
                number(d)
            }
            "TRUE" => Ok(Value::Bool(true).into()),
            "FALSE" => Ok(Value::Bool(false).into()),
            "PI" => number(std::f64::consts::PI),
            "NA" => Err(ErrorKind::Na),
            _ if crate::scalar::SCALAR_FUNCTIONS.contains(&name) => {
                let vals = args.iter().map(|a| self.eval(a)).collect();
                self.lift(vals, |v| scalar_fn(name, v))
            }
            _ => Err(ErrorKind::Name),
        }
    }

    fn dims(&self, v: &Val) -> (usize, usize) {
        match v {
            Val::A(a) => (a.range.rows() as usize, a.range.cols() as usize),
            Val::M(m) => (m.rows, m.cols),
            _ => (1, 1),
        }
    }

    /// Picks a row and/or column (one-based); None keeps all of them.
    fn slice(&self, v: &Val, row: Option<usize>, col: Option<usize>) -> Res<Val> {
        let (rows, cols) = self.dims(v);
        if row.is_some_and(|r| r > rows) || col.is_some_and(|c| c > cols) {
            return Err(ErrorKind::Ref);
        }
        Ok(match v {
            Val::A(a) => {
                let mut r = a.range;
                if let Some(n) = row {
                    r.r0 += n as u32 - 1;
                    r.r1 = r.r0;
                }
                if let Some(n) = col {
                    r.c0 += n as u32 - 1;
                    r.c1 = r.c0;
                }
                Val::A(Area { sheet: a.sheet, range: r })
            }
            Val::M(m) => {
                let rs = row.map_or(0..rows, |r| r - 1..r);
                let cs = col.map_or(0..cols, |c| c - 1..c);
                let data = rs.clone().flat_map(|r| cs.clone().map(move |c| (r, c))).map(|(r, c)| m.at(r, c)).collect();
                Val::M(Arr { rows: rs.len(), cols: cs.len(), data })
            }
            other => other.clone(),
        })
    }

    /// Calls `f` with each filled position in a one-row or one-column list, in order, until it returns false.
    fn scan(&self, list: &Val, mut f: impl FnMut(usize, &Value) -> bool) -> Res<()> {
        let (rows, cols) = self.dims(list);
        if rows > 1 && cols > 1 {
            return Err(ErrorKind::Na);
        }
        match list {
            Val::A(a) => {
                for (r, c, cell) in self.sheet_at(a.sheet).iter_range(&a.range) {
                    let i = (r - a.range.r0) as usize + (c - a.range.c0) as usize;
                    if cell.value != Value::Empty && !f(i, &cell.value) {
                        break;
                    }
                }
            }
            other => {
                for (i, v) in self.arr(other.clone())?.data.iter().enumerate() {
                    if *v != Value::Empty && !f(i, v) {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn find(&self, key: &Value, list: &Val, mode: Mode) -> Res<usize> {
        self.search(key, list, mode, false)
    }
    fn find_last(&self, key: &Value, list: &Val, mode: Mode) -> Res<usize> {
        self.search(key, list, mode, true)
    }

    fn search(&self, key: &Value, list: &Val, mode: Mode, last: bool) -> Res<usize> {
        if let Value::Error(e) = key {
            return Err(*e);
        }
        let key = if *key == Value::Empty { &Value::Number(0.0) } else { key };
        let same = |v: &Value| std::mem::discriminant(v) == std::mem::discriminant(key);
        let wild = match (mode, key) {
            (Mode::Wild, Value::Text(s)) if s.contains(['*', '?', '~']) => Some(Criteria::text(s)),
            _ => None,
        };
        let mut best: Option<(usize, Value)> = None;
        self.scan(list, |i, v| {
            if !same(v) {
                return true;
            }
            let ord = v.compare(key);
            let equal = match &wild {
                Some(w) => w.matches(v),
                None => ord == Ordering::Equal,
            };
            match mode {
                Mode::Exact | Mode::Wild => {
                    if equal {
                        best = Some((i, v.clone()));
                    }
                    !equal || last
                }
                // Sorted lists: keep the last item that is still on the right side of the key.
                Mode::Below | Mode::Descending => {
                    let stop = if mode == Mode::Below { Ordering::Greater } else { Ordering::Less };
                    if ord == stop {
                        return false;
                    }
                    best = Some((i, v.clone()));
                    true
                }
                Mode::NextSmaller | Mode::NextLarger => {
                    let wrong = if mode == Mode::NextSmaller { Ordering::Greater } else { Ordering::Less };
                    let better = match &best {
                        None => true,
                        Some((_, b)) => {
                            let o = v.compare(b);
                            o == wrong || (last && o == Ordering::Equal)
                        }
                    };
                    if ord != wrong && better {
                        best = Some((i, v.clone()));
                    }
                    last || ord != Ordering::Equal
                }
            }
        })?;
        best.map(|b| b.0).ok_or(ErrorKind::Na)
    }

    fn conditional(&self, name: &str, args: &[Expr]) -> Res<Val> {
        let multi = name.ends_with("IFS");
        let counting = name.starts_with("COUNT");
        // Layouts: SUMIF(range, criteria, [sum]); SUMIFS(sum, range, criteria, …); COUNTIFS(range, criteria, …)
        let pairs_at = if multi && !counting { 1 } else { 0 };
        let pair_args = if multi { &args[pairs_at.min(args.len())..] } else { &args[..args.len().min(2)] };
        if pair_args.is_empty() || pair_args.len() % 2 != 0 {
            return Err(ErrorKind::Value);
        }
        let mut pairs = Vec::new();
        for i in (0..pair_args.len()).step_by(2) {
            pairs.push((self.area(pair_args, i)?, Criteria::from_value(&self.val(pair_args, i + 1)?)));
        }
        let shape = pairs[0].0.range;
        if pairs.iter().any(|(a, _)| (a.range.rows(), a.range.cols()) != (shape.rows(), shape.cols())) {
            return Err(ErrorKind::Value);
        }
        let target = if counting {
            None
        } else if multi {
            let t = self.area(args, 0)?;
            if (t.range.rows(), t.range.cols()) != (shape.rows(), shape.cols()) {
                return Err(ErrorKind::Value);
            }
            Some(t)
        } else if args.len() > 2 {
            Some(self.area(args, 2)?)
        } else {
            Some(pairs[0].0)
        };

        let rest_match = |dr: u32, dc: u32, skip: usize| {
            pairs.iter().enumerate().all(|(i, (a, c))| {
                i == skip
                    || match self.sheet_at(a.sheet).value(a.range.r0 + dr, a.range.c0 + dc) {
                        Some(v) => c.matches(v),
                        None => c.matches(&Value::Empty),
                    }
            })
        };
        let mut hits = 0.0;
        let mut nums = Vec::new();
        let mut hit = |dr: u32, dc: u32| -> Res<()> {
            hits += 1.0;
            if let Some(t) = target {
                match self.sheet_at(t.sheet).value(t.range.r0 + dr, t.range.c0 + dc) {
                    Some(Value::Number(n)) => nums.push(*n),
                    Some(Value::Error(e)) => return Err(*e),
                    _ => {}
                }
            }
            Ok(())
        };
        // Walk only filled cells of a condition that blanks can't satisfy, when there is one.
        if let Some(lead) = pairs.iter().position(|(_, c)| !c.matches(&Value::Empty)) {
            let (a, c) = &pairs[lead];
            for (r, col, cell) in self.sheet_at(a.sheet).iter_range(&a.range) {
                let (dr, dc) = (r - a.range.r0, col - a.range.c0);
                if c.matches(&cell.value) && rest_match(dr, dc, lead) {
                    hit(dr, dc)?;
                }
            }
        } else {
            let mut bounds = shape;
            if target.is_some() && shape.rows() == crate::addr::MAX_ROWS {
                let used = |a: &Area| self.sheet_at(a.sheet).used().0;
                let rows = pairs.iter().map(|(a, _)| used(a)).chain(target.iter().map(used)).max().unwrap_or(1);
                bounds.r1 = rows.max(1) - 1;
            }
            if bounds.rows() as usize * bounds.cols() as usize > MAX_ARRAY {
                return Err(ErrorKind::Num);
            }
            for dr in 0..bounds.rows() {
                for dc in 0..bounds.cols() {
                    if rest_match(dr, dc, usize::MAX) {
                        hit(dr, dc)?;
                    }
                }
            }
        }
        match name {
            "COUNTIF" | "COUNTIFS" => number(hits),
            "SUMIF" | "SUMIFS" => aggregate("SUM", nums).and_then(number),
            "MINIFS" => aggregate("MIN", nums).and_then(number),
            "MAXIFS" => aggregate("MAX", nums).and_then(number),
            _ => aggregate("AVERAGE", nums).and_then(number),
        }
    }

    fn subtotal(&self, args: &[Expr]) -> Res<Val> {
        let code = self.num(args, 0)? as i32 % 100;
        let mut nums = Vec::new();
        let mut filled = 0.0;
        for i in 1..args.len() {
            let a = self.area(args, i)?;
            for (_, _, c) in self.sheet_at(a.sheet).iter_range(&a.range) {
                // Nested subtotals would otherwise be counted twice.
                if matches!(c.expr(), Some(Expr::Call(n, _)) if n == "SUBTOTAL") {
                    continue;
                }
                match &c.value {
                    Value::Number(n) => nums.push(*n),
                    Value::Error(e) if code != 3 && code != 2 => return Err(*e),
                    Value::Empty => continue,
                    _ => {}
                }
                filled += 1.0;
            }
        }
        let f = match code {
            1 => "AVERAGE",
            2 => return number(nums.len() as f64),
            3 => return number(filled),
            4 => "MAX",
            5 => "MIN",
            6 => "PRODUCT",
            7 => "STDEV",
            8 => "STDEVP",
            9 => "SUM",
            10 => "VAR",
            11 => "VARP",
            _ => return Err(ErrorKind::Value),
        };
        aggregate(f, nums).and_then(number)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Exact,
    Wild,
    Below,
    Descending,
    NextSmaller,
    NextLarger,
}

/// Adding opposite numbers can leave a tiny remainder; Excel shows 0 and so do we.
fn add(a: f64, b: f64) -> f64 {
    let r = a + b;
    if r.abs() < a.abs().max(b.abs()) * 1e-15 {
        0.0
    } else {
        r
    }
}

fn binary(op: Op, a: &Value, b: &Value) -> Res<Value> {
    if let Value::Error(e) = a {
        return Err(*e);
    }
    if let Value::Error(e) = b {
        return Err(*e);
    }
    let cmp = |f: fn(Ordering) -> bool| Ok(Value::Bool(f(a.compare(b))));
    match op {
        Op::Add => Ok(Value::num(add(a.as_num()?, b.as_num()?))),
        Op::Sub => Ok(Value::num(add(a.as_num()?, -b.as_num()?))),
        Op::Mul => Ok(Value::num(a.as_num()? * b.as_num()?)),
        Op::Div => {
            let (x, y) = (a.as_num()?, b.as_num()?);
            if y == 0.0 {
                return Err(ErrorKind::Div0);
            }
            Ok(Value::num(x / y))
        }
        Op::Pow => {
            let (x, y) = (a.as_num()?, b.as_num()?);
            match (x == 0.0, y) {
                (true, 0.0) => Err(ErrorKind::Num),
                (true, y) if y < 0.0 => Err(ErrorKind::Div0),
                _ => Ok(Value::num(x.powf(y))),
            }
        }
        Op::Concat => Ok(Value::Text(a.as_text()? + &b.as_text()?)),
        Op::Eq => cmp(Ordering::is_eq),
        Op::Ne => cmp(Ordering::is_ne),
        Op::Lt => cmp(Ordering::is_lt),
        Op::Le => cmp(Ordering::is_le),
        Op::Gt => cmp(Ordering::is_gt),
        Op::Ge => cmp(Ordering::is_ge),
    }
}

fn aggregate(name: &str, mut v: Vec<f64>) -> Res<f64> {
    let n = v.len() as f64;
    let sum = |v: &[f64]| v.iter().sum::<f64>();
    let spread = |v: &[f64], less: f64| {
        if n <= less {
            return Err(ErrorKind::Div0);
        }
        let mean = sum(v) / n;
        Ok(v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - less))
    };
    match name {
        "SUM" => Ok(sum(&v)),
        "SUMSQ" => Ok(v.iter().map(|x| x * x).sum()),
        "AVERAGE" if v.is_empty() => Err(ErrorKind::Div0),
        "AVERAGE" => Ok(sum(&v) / n),
        "MIN" => Ok(v.iter().copied().reduce(f64::min).unwrap_or(0.0)),
        "MAX" => Ok(v.iter().copied().reduce(f64::max).unwrap_or(0.0)),
        "PRODUCT" => Ok(if v.is_empty() { 0.0 } else { v.iter().product() }),
        "MEDIAN" => {
            if v.is_empty() {
                return Err(ErrorKind::Num);
            }
            v.sort_by(f64::total_cmp);
            let m = v.len() / 2;
            Ok(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 })
        }
        "MODE" | "MODE.SNGL" => {
            // Ties go to the value that appears first in the list.
            let mut counts = std::collections::HashMap::new();
            for x in &v {
                *counts.entry(x.to_bits()).or_insert(0) += 1;
            }
            let top = counts.values().copied().max().unwrap_or(0);
            if top < 2 {
                return Err(ErrorKind::Na);
            }
            v.into_iter().find(|x| counts[&x.to_bits()] == top).ok_or(ErrorKind::Na)
        }
        "VAR" | "VAR.S" => spread(&v, 1.0),
        "VARP" | "VAR.P" => spread(&v, 0.0),
        "STDEV" | "STDEV.S" => spread(&v, 1.0).map(f64::sqrt),
        "STDEVP" | "STDEV.P" => spread(&v, 0.0).map(f64::sqrt),
        _ => Err(ErrorKind::Name),
    }
}

fn irr(v: &[f64], guess: f64) -> Res<f64> {
    if !v.iter().any(|x| *x > 0.0) || !v.iter().any(|x| *x < 0.0) {
        return Err(ErrorKind::Num);
    }
    let mut r = guess;
    for _ in 0..100 {
        let (mut f, mut d) = (0.0, 0.0);
        for (i, x) in v.iter().enumerate() {
            let p = (1.0 + r).powi(i as i32);
            f += x / p;
            d -= i as f64 * x / (p * (1.0 + r));
        }
        let next = r - f / d;
        if !next.is_finite() || next <= -1.0 {
            return Err(ErrorKind::Num);
        }
        if (next - r).abs() < 1e-12 {
            return Ok(next);
        }
        r = next;
    }
    Err(ErrorKind::Num)
}

/// Rounds the way people expect from the printed decimals (half away from zero).
pub fn round_half_up(v: f64, digits: i32) -> f64 {
    round_with(v, digits, |x| (x * (1.0 + 1e-15) + 0.5).floor())
}

/// Scales to `digits` decimals, applies `f` to the absolute value, and scales back.
pub fn round_with(v: f64, digits: i32, f: impl Fn(f64) -> f64) -> f64 {
    let d = digits.clamp(-308, 308);
    let p = 10f64.powi(d.abs());
    let x = if d >= 0 { v.abs() * p } else { v.abs() / p };
    if !x.is_finite() || x >= 1e15 {
        return v;
    }
    let r = f(x);
    v.signum() * if d >= 0 { r / p } else { r * p }
}

/// The references a formula depends on, including those behind defined names.
pub fn precedents(e: &Expr, st: &State, home: usize, out: &mut Vec<(usize, Range)>) {
    fn go(e: &Expr, st: &State, home: usize, depth: u32, out: &mut Vec<(usize, Range)>) {
        e.walk(&mut |e| match e {
            Expr::Ref(r) => {
                let sheet = match &r.sheet {
                    Some(n) => st.sheet_index(n),
                    None => Some(home),
                };
                if let Some(s) = sheet {
                    debug_assert!(r.kind != RefKind::Cell || r.range().is_cell());
                    out.push((s, r.range()));
                }
            }
            Expr::Name(n) if depth < 16 => {
                if let Some(d) = st.names.get(n) {
                    go(&d.expr, st, home, depth + 1, out);
                }
            }
            _ => {}
        });
    }
    go(e, st, home, 0, out);
}

/// Functions that work on one cell at a time, repeating for each cell when given a range.
pub fn is_cellwise(name: &str) -> bool {
    crate::scalar::SCALAR_FUNCTIONS.contains(&name)
}
