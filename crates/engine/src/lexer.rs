//! Tokenizer for Excel formula syntax. Tokens keep their source position so that
//! references can be rewritten in place without disturbing the rest of the text.

use crate::addr::*;
use crate::value::ErrorKind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RefKind {
    Cell,
    Range,
    Cols,
    Rows,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct End {
    pub row: u32,
    pub col: u32,
    pub abs_row: bool,
    pub abs_col: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RefTok {
    pub sheet: Option<String>,
    pub kind: RefKind,
    pub a: End,
    pub b: End,
}

impl RefTok {
    pub fn range(&self) -> Range {
        Range::new(self.a.row, self.a.col, self.b.row, self.b.col)
    }
    pub fn to_text(&self) -> String {
        let d = |abs: bool| if abs { "$" } else { "" };
        let col = |e: &End| format!("{}{}", d(e.abs_col), col_name(e.col));
        let row = |e: &End| format!("{}{}", d(e.abs_row), e.row + 1);
        let body = match self.kind {
            RefKind::Cell => format!("{}{}", col(&self.a), row(&self.a)),
            RefKind::Range => {
                format!("{}{}:{}{}", col(&self.a), row(&self.a), col(&self.b), row(&self.b))
            }
            RefKind::Cols => format!("{}:{}", col(&self.a), col(&self.b)),
            RefKind::Rows => format!("{}:{}", row(&self.a), row(&self.b)),
        };
        match &self.sheet {
            Some(s) => format!("{}!{}", quote_sheet(s), body),
            None => body,
        }
    }
}

pub fn quote_sheet(name: &str) -> String {
    let mut chars = name.chars();
    let plain = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && parse_cell(name).is_none()
        && parse_col(name).is_none()
        && !name.eq_ignore_ascii_case("true")
        && !name.eq_ignore_ascii_case("false");
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(String),
    Bool(bool),
    Err(ErrorKind),
    Ref(RefTok),
    Func(String),
    Name(String),
    Op(Op),
    Percent,
    LParen,
    RParen,
    Comma,
    Semi,
    LBrace,
    RBrace,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub start: usize,
    pub end: usize,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\')
}

/// Reads one end of a reference: "$A$1" (cell), "$A" (column) or "$1" (row).
fn parse_end(s: &str) -> Option<(RefKind, End)> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut first_abs = false;
    if b.first() == Some(&b'$') {
        first_abs = true;
        i = 1;
    }
    let col_start = i;
    while i < b.len() && b[i].is_ascii_alphabetic() {
        i += 1;
    }
    let col_text = &s[col_start..i];
    if col_text.is_empty() {
        let row = parse_row(&s[i..])?;
        return Some((RefKind::Rows, End { row, col: 0, abs_row: first_abs, abs_col: false }));
    }
    let col = parse_col(col_text)?;
    if i == b.len() {
        return Some((RefKind::Cols, End { row: 0, col, abs_row: false, abs_col: first_abs }));
    }
    let mut abs_row = false;
    if b[i] == b'$' {
        abs_row = true;
        i += 1;
    }
    let row = parse_row(&s[i..])?;
    Some((RefKind::Cell, End { row, col, abs_row, abs_col: first_abs }))
}

struct Lexer<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.s[self.i..].chars().next()
    }
    fn word(&mut self) -> &'a str {
        let start = self.i;
        while let Some(c) = self.peek().filter(|c| is_word(*c)) {
            self.i += c.len_utf8();
        }
        &self.s[start..self.i]
    }

    /// Tries to read a reference at the current position; restores the position on failure.
    fn reference(&mut self, sheet: Option<String>) -> Option<RefTok> {
        let save = self.i;
        let first = self.word();
        let Some((kind, a)) = parse_end(first) else {
            self.i = save;
            return None;
        };
        let after_first = self.i;
        if self.peek() == Some(':') {
            self.i += 1;
            let second = self.word();
            // "A1:Sheet2!B1" is not a plain range.
            if self.peek() != Some('!') && self.peek() != Some('(') {
                if let Some((k2, b)) = parse_end(second).filter(|(k2, _)| *k2 == kind) {
                    let (mut a, mut b) = (a, b);
                    let kind = match k2 {
                        RefKind::Cell => RefKind::Range,
                        RefKind::Cols => {
                            a.row = 0;
                            b.row = MAX_ROWS - 1;
                            RefKind::Cols
                        }
                        _ => {
                            a.col = 0;
                            b.col = MAX_COLS - 1;
                            RefKind::Rows
                        }
                    };
                    return Some(RefTok { sheet, kind, a, b });
                }
            }
            self.i = after_first;
        }
        if kind == RefKind::Cell {
            return Some(RefTok { sheet, kind, a, b: a });
        }
        self.i = save;
        None
    }

    fn number(&mut self) -> Result<Tok, String> {
        let b = self.s.as_bytes();
        let start = self.i;
        let mut i = self.i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i < b.len() && b[i] == b'.' {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < b.len() && (b[i] | 32) == b'e' {
            let mut j = i + 1;
            if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                j += 1;
            }
            if j < b.len() && b[j].is_ascii_digit() {
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        self.i = i;
        self.s[start..i].parse().map(Tok::Num).map_err(|_| "a number is not written correctly".into())
    }

    fn next(&mut self) -> Result<Option<Tok>, String> {
        let Some(c) = self.peek() else { return Ok(None) };
        let rest = &self.s[self.i..];
        for (text, tok) in [
            ("<>", Tok::Op(Op::Ne)),
            ("<=", Tok::Op(Op::Le)),
            (">=", Tok::Op(Op::Ge)),
            ("<", Tok::Op(Op::Lt)),
            (">", Tok::Op(Op::Gt)),
            ("=", Tok::Op(Op::Eq)),
            ("+", Tok::Op(Op::Add)),
            ("-", Tok::Op(Op::Sub)),
            ("*", Tok::Op(Op::Mul)),
            ("/", Tok::Op(Op::Div)),
            ("^", Tok::Op(Op::Pow)),
            ("&", Tok::Op(Op::Concat)),
            ("%", Tok::Percent),
            ("(", Tok::LParen),
            (")", Tok::RParen),
            (",", Tok::Comma),
            (";", Tok::Semi),
            ("{", Tok::LBrace),
            ("}", Tok::RBrace),
        ] {
            if rest.starts_with(text) {
                self.i += text.len();
                return Ok(Some(tok));
            }
        }
        match c {
            '"' => {
                self.i += 1;
                self.quoted('"').map(|s| Some(Tok::Str(s))).ok_or("a text value is missing its closing quote".into())
            }
            '\'' => {
                self.i += 1;
                let name = self.quoted('\'').ok_or("a sheet name is missing its closing quote")?;
                if self.peek() != Some('!') {
                    return Err("a quoted sheet name must be followed by !".into());
                }
                self.i += 1;
                self.sheet_ref(name).map(Some)
            }
            '#' => {
                for e in ErrorKind::ALL {
                    let t = e.as_str();
                    if rest.get(..t.len()).is_some_and(|r| r.eq_ignore_ascii_case(t)) {
                        self.i += t.len();
                        return Ok(Some(Tok::Err(e)));
                    }
                }
                Err("the # symbol isn't supported here".into())
            }
            c if c.is_ascii_digit() || c == '.' => {
                if let Some(r) = self.reference(None) {
                    return Ok(Some(Tok::Ref(r)));
                }
                self.number().map(Some)
            }
            c if is_word(c) => {
                let save = self.i;
                let word = self.word().to_string();
                match self.peek() {
                    Some('!') => {
                        self.i += 1;
                        return self.sheet_ref(word).map(Some);
                    }
                    Some('(') => return Ok(Some(Tok::Func(word.to_uppercase()))),
                    _ => {}
                }
                self.i = save;
                if let Some(r) = self.reference(None) {
                    return Ok(Some(Tok::Ref(r)));
                }
                self.i = save + word.len();
                Ok(Some(match word.to_ascii_uppercase().as_str() {
                    "TRUE" => Tok::Bool(true),
                    "FALSE" => Tok::Bool(false),
                    _ => Tok::Name(word),
                }))
            }
            '[' => Err("links to other workbooks and table references aren't supported".into()),
            c => Err(format!("the character {c} isn't expected here")),
        }
    }

    fn sheet_ref(&mut self, sheet: String) -> Result<Tok, String> {
        if sheet.contains('[') {
            return Err("links to other workbooks aren't supported".into());
        }
        if self.s[self.i..].starts_with("#REF!") {
            self.i += 5;
            return Ok(Tok::Err(ErrorKind::Ref));
        }
        self.reference(Some(sheet)).map(Tok::Ref).ok_or("the reference after ! isn't valid".into())
    }

    fn quoted(&mut self, q: char) -> Option<String> {
        let mut out = String::new();
        loop {
            let c = self.peek()?;
            self.i += c.len_utf8();
            if c == q {
                if self.peek() == Some(q) {
                    self.i += 1;
                    out.push(q);
                    continue;
                }
                return Some(out);
            }
            out.push(c);
        }
    }
}

pub fn lex(s: &str) -> Result<Vec<Token>, String> {
    let mut lx = Lexer { s, i: 0 };
    let mut out = Vec::new();
    loop {
        while let Some(c) = lx.peek().filter(|c| c.is_whitespace()) {
            lx.i += c.len_utf8();
        }
        let start = lx.i;
        match lx.next()? {
            Some(tok) => out.push(Token { tok, start, end: lx.i }),
            None => return Ok(out),
        }
    }
}

pub enum Rewrite {
    Keep,
    Replace(RefTok),
    RefError,
}

/// Rewrites the references in a formula, leaving all other text untouched.
/// Returns None when nothing changed (or the formula can't be tokenized).
pub fn rewrite_refs(text: &str, mut f: impl FnMut(&RefTok) -> Rewrite) -> Option<String> {
    let tokens = lex(text).ok()?;
    let mut out = String::with_capacity(text.len() + 8);
    let mut last = 0;
    let mut changed = false;
    for t in &tokens {
        let Tok::Ref(r) = &t.tok else { continue };
        let new = match f(r) {
            Rewrite::Keep => continue,
            Rewrite::Replace(n) => n.to_text(),
            Rewrite::RefError => "#REF!".to_string(),
        };
        out.push_str(&text[last..t.start]);
        out.push_str(&new);
        last = t.end;
        changed = true;
    }
    out.push_str(&text[last..]);
    changed.then_some(out)
}

/// Moves relative references, as when a formula is copied `dr` rows and `dc` columns away.
pub fn shift_relative(text: &str, dr: i64, dc: i64) -> String {
    rewrite_refs(text, |r| {
        let mut n = r.clone();
        let mut ok = true;
        for e in [&mut n.a, &mut n.b] {
            if !e.abs_row && r.kind != RefKind::Cols {
                let v = e.row as i64 + dr;
                ok &= (0..MAX_ROWS as i64).contains(&v);
                e.row = v.max(0) as u32;
            }
            if !e.abs_col && r.kind != RefKind::Rows {
                let v = e.col as i64 + dc;
                ok &= (0..MAX_COLS as i64).contains(&v);
                e.col = v.max(0) as u32;
            }
        }
        if ok {
            Rewrite::Replace(n)
        } else {
            Rewrite::RefError
        }
    })
    .unwrap_or_else(|| text.to_string())
}

/// Upper-cases function names and references, and turns ; separators into commas.
pub fn normalize(text: &str) -> String {
    let Ok(tokens) = lex(text) else { return text.to_string() };
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut braces = 0;
    for t in &tokens {
        let new = match &t.tok {
            Tok::Ref(r) => r.to_text(),
            Tok::Func(name) => name.clone(),
            Tok::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Tok::Semi if braces == 0 => ",".into(),
            Tok::LBrace => {
                braces += 1;
                continue;
            }
            Tok::RBrace => {
                braces -= 1;
                continue;
            }
            _ => continue,
        };
        out.push_str(&text[last..t.start]);
        out.push_str(&new);
        last = t.end;
    }
    out.push_str(&text[last..]);
    out
}
