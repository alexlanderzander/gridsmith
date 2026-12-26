#![allow(dead_code)]
use gridsmith_engine::addr::{parse_cell, parse_range};
use gridsmith_engine::*;

pub struct T(pub Book);

impl T {
    pub fn new() -> Self {
        T(Book::new())
    }
    pub fn with(cells: &[(&str, &str)]) -> Self {
        let mut t = T::new();
        for (a, v) in cells {
            t.set(a, v);
        }
        t
    }
    pub fn set(&mut self, a: &str, v: &str) {
        self.try_set(1, a, v).unwrap();
    }
    pub fn set_on(&mut self, sheet: u32, a: &str, v: &str) {
        self.try_set(sheet, a, v).unwrap();
    }
    pub fn try_set(&mut self, sheet: u32, a: &str, v: &str) -> Result<(), String> {
        let (r, c) = parse_cell(a).unwrap();
        self.0.apply(&Op::SetCells { sheet, cells: vec![(r, c, v.into())] }).map(|_| ())
    }
    pub fn get(&self, a: &str) -> String {
        self.get_on(1, a)
    }
    pub fn get_on(&self, sheet: u32, a: &str) -> String {
        let (r, c) = parse_cell(a).unwrap();
        self.0.text(sheet, r, c)
    }
    pub fn input(&self, a: &str) -> String {
        let (r, c) = parse_cell(a).unwrap();
        self.0.input(1, r, c)
    }
    pub fn op(&mut self, op: Op) {
        self.0.apply(&op).unwrap();
    }
    /// Evaluates a formula in a far-away cell.
    pub fn eval(&mut self, f: &str) -> String {
        self.set("Z99", f);
        let v = self.get("Z99");
        self.op(Op::Clear { sheet: 1, range: rng("Z99"), formats: true });
        v
    }
}

pub fn rng(s: &str) -> Range {
    parse_range(s).unwrap()
}
