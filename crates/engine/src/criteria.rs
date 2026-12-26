//! Conditions used by COUNTIF, SUMIFS and wildcard lookups.

use crate::lexer::Op;
use crate::value::{cmp_num, Value};
use std::cmp::Ordering;

#[derive(Debug, Clone)]
pub struct Criteria {
    op: Op,
    test: Test,
}

#[derive(Debug, Clone)]
enum Test {
    Num(f64),
    Bool(bool),
    Text { lower: String, pattern: Vec<Pat> },
    Blank,
    Error(crate::value::ErrorKind),
}

#[derive(Debug, Clone, PartialEq)]
enum Pat {
    Char(char),
    One,
    Many,
}

fn compile(s: &str) -> Vec<Pat> {
    let mut out = Vec::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        out.push(match c {
            '~' if matches!(it.peek(), Some('*' | '?' | '~')) => Pat::Char(it.next().unwrap()),
            '*' => Pat::Many,
            '?' => Pat::One,
            c => Pat::Char(c),
        });
    }
    out
}

/// Linear-time wildcard matching: only the most recent * is ever retried.
fn wildcard(p: &[Pat], s: &[char]) -> bool {
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < s.len() {
        match p.get(i) {
            Some(Pat::Many) => {
                star = Some((i, j));
                i += 1;
            }
            Some(Pat::One) => {
                i += 1;
                j += 1;
            }
            Some(Pat::Char(c)) if *c == s[j] => {
                i += 1;
                j += 1;
            }
            _ => match star {
                Some((si, sj)) => {
                    i = si + 1;
                    j = sj + 1;
                    star = Some((si, sj + 1));
                }
                None => return false,
            },
        }
    }
    p[i..].iter().all(|x| *x == Pat::Many)
}

impl Criteria {
    pub fn text(s: &str) -> Self {
        let lower = s.to_lowercase();
        Criteria { op: Op::Eq, test: Test::Text { pattern: compile(&lower), lower } }
    }

    pub fn from_value(v: &Value) -> Self {
        let eq = |test| Criteria { op: Op::Eq, test };
        let s = match v {
            Value::Empty => return eq(Test::Num(0.0)),
            Value::Number(n) => return eq(Test::Num(*n)),
            Value::Bool(b) => return eq(Test::Bool(*b)),
            Value::Error(e) => return eq(Test::Error(*e)),
            Value::Text(s) => s.as_str(),
        };
        let (op, rest, explicit) = [
            ("<>", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("<", Op::Lt),
            (">", Op::Gt),
            ("=", Op::Eq),
        ]
        .into_iter()
        .find_map(|(t, op)| s.strip_prefix(t).map(|r| (op, r, true)))
        .unwrap_or((Op::Eq, s, false));
        if rest.is_empty() && explicit {
            return Criteria { op, test: Test::Blank };
        }
        if let Some((n, _)) = crate::input::parse_numeric(rest) {
            return Criteria { op, test: Test::Num(n) };
        }
        if rest.eq_ignore_ascii_case("true") || rest.eq_ignore_ascii_case("false") {
            return Criteria { op, test: Test::Bool(rest.eq_ignore_ascii_case("true")) };
        }
        if let Some(e) = crate::value::ErrorKind::parse(rest) {
            return Criteria { op, test: Test::Error(e) };
        }
        Criteria { op, ..Self::text(rest) }
    }

    pub fn matches(&self, v: &Value) -> bool {
        let equal = match (&self.test, v) {
            (Test::Num(n), Value::Number(x)) => cmp_num(*x, *n) == Ordering::Equal,
            (Test::Num(n), Value::Text(s)) => {
                crate::input::parse_numeric(s).is_some_and(|(x, _)| cmp_num(x, *n) == Ordering::Equal)
            }
            (Test::Bool(b), Value::Bool(x)) => b == x,
            (Test::Error(e), Value::Error(x)) => e == x,
            (Test::Blank, v) => *v == Value::Empty,
            (Test::Text { lower, pattern }, v) => match v {
                Value::Text(s) if pattern.iter().all(|p| matches!(p, Pat::Char(_))) => {
                    s.to_lowercase().chars().eq(pattern.iter().map(|p| match p {
                        Pat::Char(c) => *c,
                        _ => unreachable!(),
                    }))
                }
                Value::Text(s) => wildcard(pattern, &s.to_lowercase().chars().collect::<Vec<_>>()),
                Value::Empty => lower.is_empty(),
                _ => false,
            },
            _ => false,
        };
        let order = match (&self.test, v) {
            (Test::Num(n), Value::Number(x)) => Some(cmp_num(*x, *n)),
            (Test::Text { lower, .. }, Value::Text(s)) => Some(s.to_lowercase().cmp(lower)),
            _ => None,
        };
        match self.op {
            Op::Eq => equal,
            Op::Ne => !equal,
            Op::Lt => order == Some(Ordering::Less),
            Op::Le => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            Op::Gt => order == Some(Ordering::Greater),
            _ => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn criteria() {
        let m = |c: &str, v: Value| Criteria::from_value(&Value::text(c)).matches(&v);
        assert!(m(">=5", Value::Number(5.0)));
        assert!(!m(">5", Value::text("9")));
        assert!(m("ap*", Value::text("Apple")));
        assert!(m("a?c", Value::text("abc")));
        assert!(m("a~*", Value::text("A*")));
        assert!(!m("a~*", Value::text("ab")));
        assert!(m("<>x", Value::Empty));
        assert!(m("<>", Value::Number(1.0)));
        assert!(!m("<>", Value::Empty));
        assert!(m("=", Value::Empty));
        let long: String = "a".repeat(5000);
        assert!(!m("*a*a*a*a*a*b", Value::text(long)));
    }
}
