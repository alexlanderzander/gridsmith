//! Turns formula text into an expression tree, using Excel's operator precedence.

use crate::lexer::*;
use crate::value::{ErrorKind, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Lit(Value),
    Array(usize, usize, Vec<Value>),
    Ref(RefTok),
    Name(String),
    Neg(Box<Expr>),
    Pos(Box<Expr>),
    Percent(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    /// An argument left blank, as in IF(A1,,2).
    Missing,
}

/// Bounds recursion so a hostile formula cannot overflow the stack.
const MAX_DEPTH: usize = 300;

struct Parser {
    toks: Vec<Tok>,
    i: usize,
    depth: usize,
}

pub fn parse(text: &str) -> Result<Expr, String> {
    if text.len() > 8192 {
        return Err("the formula is longer than 8,192 characters".into());
    }
    let toks = lex(text)?.into_iter().map(|t| t.tok).collect();
    let mut p = Parser { toks, i: 0, depth: 0 };
    let e = p.expr(0)?;
    match p.toks.get(p.i) {
        None => Ok(e),
        Some(Tok::RParen) => Err("there is a closing bracket without an opening one".into()),
        Some(_) => Err("something is missing between two parts of the formula".into()),
    }
}

fn precedence(op: Op) -> u8 {
    match op {
        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => 1,
        Op::Concat => 2,
        Op::Add | Op::Sub => 3,
        Op::Mul | Op::Div => 4,
        Op::Pow => 5,
    }
}

impl Parser {
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the formula is nested too deeply".into());
        }
        Ok(())
    }

    fn expr(&mut self, min: u8) -> Result<Expr, String> {
        let base = self.depth;
        self.enter()?;
        let mut left = self.unary()?;
        while let Some(Tok::Op(op)) = self.toks.get(self.i).cloned() {
            let p = precedence(op);
            if p <= min {
                break;
            }
            self.i += 1;
            // Each operator deepens the left side of the tree, so it counts too.
            self.enter()?;
            let right = self.expr(p)?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        self.depth = base;
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        // Unlike most languages, Excel applies the minus sign before ^, so -2^2 is 4.
        let sign = match self.toks.get(self.i) {
            Some(Tok::Op(Op::Sub)) => Expr::Neg as fn(Box<Expr>) -> Expr,
            Some(Tok::Op(Op::Add)) => Expr::Pos as fn(Box<Expr>) -> Expr,
            _ => return self.postfix(),
        };
        self.i += 1;
        self.enter()?;
        let inner = self.unary()?;
        self.depth -= 1;
        Ok(sign(Box::new(inner)))
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        let mut count = 0;
        while self.toks.get(self.i) == Some(&Tok::Percent) {
            count += 1;
            if count > 20 {
                return Err("there are too many % signs".into());
            }
            self.i += 1;
            e = Expr::Percent(Box::new(e));
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let tok = self.toks.get(self.i).cloned().ok_or("the formula is incomplete")?;
        self.i += 1;
        Ok(match tok {
            Tok::Num(n) => Expr::Lit(Value::num(n)),
            Tok::Str(s) => Expr::Lit(Value::Text(s)),
            Tok::Bool(b) => Expr::Lit(Value::Bool(b)),
            Tok::Err(e) => Expr::Lit(Value::Error(e)),
            Tok::Ref(r) => Expr::Ref(r),
            Tok::Name(n) => Expr::Name(n.to_uppercase()),
            Tok::LParen => {
                let e = self.expr(0)?;
                self.close()?;
                e
            }
            Tok::LBrace => self.array()?,
            Tok::Func(name) => {
                self.i += 1; // the lexer only yields Func when ( follows
                Expr::Call(name, self.args()?)
            }
            Tok::RParen => return Err("a value is missing before a closing bracket".into()),
            _ => return Err("a value is missing next to an operator or separator".into()),
        })
    }

    fn close(&mut self) -> Result<(), String> {
        if self.toks.get(self.i) == Some(&Tok::RParen) {
            self.i += 1;
            return Ok(());
        }
        Err(if self.i >= self.toks.len() { MISSING_PAREN } else { "a closing bracket is missing" }.into())
    }

    fn args(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        if self.toks.get(self.i) == Some(&Tok::RParen) {
            self.i += 1;
            return Ok(args);
        }
        loop {
            match self.toks.get(self.i) {
                Some(Tok::Comma | Tok::Semi | Tok::RParen) => args.push(Expr::Missing),
                _ => args.push(self.expr(0)?),
            }
            match self.toks.get(self.i) {
                Some(Tok::Comma | Tok::Semi) => self.i += 1,
                _ => {
                    self.close()?;
                    return Ok(args);
                }
            }
        }
    }

    fn array(&mut self) -> Result<Expr, String> {
        let (mut data, mut rows, mut cols, mut width) = (Vec::new(), 1, 0, 0);
        loop {
            let neg = self.toks.get(self.i) == Some(&Tok::Op(Op::Sub));
            if neg {
                self.i += 1;
            }
            data.push(match self.toks.get(self.i).cloned() {
                Some(Tok::Num(n)) => Value::num(if neg { -n } else { n }),
                Some(Tok::Str(s)) if !neg => Value::Text(s),
                Some(Tok::Bool(b)) if !neg => Value::Bool(b),
                Some(Tok::Err(e)) if !neg => Value::Error(e),
                _ => return Err("a list in { } can only contain fixed values".into()),
            });
            width += 1;
            self.i += 2;
            let sep = self.toks.get(self.i - 1).cloned();
            if sep != Some(Tok::Comma) {
                if cols != 0 && cols != width {
                    return Err("the rows of a list in { } must be the same length".into());
                }
                cols = width;
                width = 0;
            }
            match sep {
                Some(Tok::Comma) => {}
                Some(Tok::Semi) => rows += 1,
                Some(Tok::RBrace) => return Ok(Expr::Array(rows, cols, data)),
                _ => return Err("a list is missing its closing }".into()),
            }
        }
    }
}

pub const MISSING_PAREN: &str = "a closing bracket is missing at the end";

/// Parses text a person typed, adding missing closing brackets at the end like Excel does.
pub fn parse_typed(text: &str) -> Result<(String, Expr), String> {
    let mut text = text.trim_end().to_string();
    for _ in 0..64 {
        match parse(&text) {
            Ok(e) => return Ok((normalize(&text), e)),
            Err(m) if m == MISSING_PAREN => text.push(')'),
            Err(m) => return Err(m),
        }
    }
    Err(MISSING_PAREN.into())
}

impl Expr {
    /// Calls `f` for this node and everything below it.
    pub fn walk(&self, f: &mut impl FnMut(&Expr)) {
        f(self);
        match self {
            Expr::Neg(e) | Expr::Pos(e) | Expr::Percent(e) => e.walk(f),
            Expr::Bin(_, a, b) => {
                a.walk(f);
                b.walk(f);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.walk(f)),
            _ => {}
        }
    }
    pub fn error(e: ErrorKind) -> Expr {
        Expr::Lit(Value::Error(e))
    }
}
