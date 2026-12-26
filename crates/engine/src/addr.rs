//! Cell addresses and rectangular ranges. All indices are zero-based.

use serde::{Deserialize, Serialize};

/// Same sheet limits as Excel, so every address fits in an .xlsx file.
pub const MAX_ROWS: u32 = 1_048_576;
pub const MAX_COLS: u32 = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Range {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
}

impl Range {
    pub fn new(r0: u32, c0: u32, r1: u32, c1: u32) -> Self {
        Range { r0: r0.min(r1), c0: c0.min(c1), r1: r0.max(r1), c1: c0.max(c1) }
    }
    pub fn cell(r: u32, c: u32) -> Self {
        Range { r0: r, c0: c, r1: r, c1: c }
    }
    pub fn rows(&self) -> u32 {
        self.r1 - self.r0 + 1
    }
    pub fn cols(&self) -> u32 {
        self.c1 - self.c0 + 1
    }
    pub fn is_cell(&self) -> bool {
        self.r0 == self.r1 && self.c0 == self.c1
    }
    pub fn contains(&self, r: u32, c: u32) -> bool {
        r >= self.r0 && r <= self.r1 && c >= self.c0 && c <= self.c1
    }
    pub fn contains_range(&self, o: &Range) -> bool {
        self.contains(o.r0, o.c0) && self.contains(o.r1, o.c1)
    }
    pub fn intersects(&self, o: &Range) -> bool {
        self.r0 <= o.r1 && o.r0 <= self.r1 && self.c0 <= o.c1 && o.c0 <= self.c1
    }
    pub fn in_bounds(&self) -> bool {
        self.r0 <= self.r1 && self.c0 <= self.c1 && self.r1 < MAX_ROWS && self.c1 < MAX_COLS
    }
    pub fn a1(&self) -> String {
        if self.is_cell() {
            cell_name(self.r0, self.c0)
        } else {
            format!("{}:{}", cell_name(self.r0, self.c0), cell_name(self.r1, self.c1))
        }
    }
}

pub fn col_name(col: u32) -> String {
    let mut n = col + 1;
    let mut out = Vec::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        out.push(b'A' + rem as u8);
        n = (n - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap()
}

pub fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", col_name(col), row + 1)
}

pub fn parse_col(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 {
        return None;
    }
    let mut n = 0u32;
    for b in s.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        n = n * 26 + (b.to_ascii_uppercase() - b'A') as u32 + 1;
    }
    (n <= MAX_COLS).then(|| n - 1)
}

pub fn parse_row(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 7 || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = s.parse().ok()?;
    (n <= MAX_ROWS).then(|| n - 1)
}

/// Parses "B3" or "$B$3" into (row, col).
pub fn parse_cell(s: &str) -> Option<(u32, u32)> {
    let clean: String = s.chars().filter(|c| *c != '$').collect();
    let split = clean.find(|c: char| c.is_ascii_digit())?;
    Some((parse_row(&clean[split..])?, parse_col(&clean[..split])?))
}

/// Parses "A1" or "A1:C5".
pub fn parse_range(s: &str) -> Option<Range> {
    match s.split_once(':') {
        Some((a, b)) => {
            let (r0, c0) = parse_cell(a)?;
            let (r1, c1) = parse_cell(b)?;
            Some(Range::new(r0, c0, r1, c1))
        }
        None => parse_cell(s).map(|(r, c)| Range::cell(r, c)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_names_round_trip() {
        for (n, s) in [(0, "A"), (25, "Z"), (26, "AA"), (701, "ZZ"), (702, "AAA"), (16383, "XFD")] {
            assert_eq!(col_name(n), s);
            assert_eq!(parse_col(s), Some(n));
        }
        assert_eq!(parse_col("XFE"), None);
    }

    #[test]
    fn cells_and_ranges() {
        assert_eq!(parse_cell("$B$3"), Some((2, 1)));
        assert_eq!(parse_cell("A0"), None);
        assert_eq!(parse_cell("A1048577"), None);
        assert_eq!(parse_range("C5:A1"), Some(Range::new(0, 0, 4, 2)));
    }
}
