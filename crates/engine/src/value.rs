use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorKind {
    Null,
    Div0,
    Value,
    Ref,
    Name,
    Num,
    Na,
    Spill,
    Circ,
}

impl ErrorKind {
    pub const ALL: [ErrorKind; 9] = [
        ErrorKind::Null,
        ErrorKind::Div0,
        ErrorKind::Value,
        ErrorKind::Ref,
        ErrorKind::Name,
        ErrorKind::Num,
        ErrorKind::Na,
        ErrorKind::Spill,
        ErrorKind::Circ,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Null => "#NULL!",
            ErrorKind::Div0 => "#DIV/0!",
            ErrorKind::Value => "#VALUE!",
            ErrorKind::Ref => "#REF!",
            ErrorKind::Name => "#NAME?",
            ErrorKind::Num => "#NUM!",
            ErrorKind::Na => "#N/A",
            ErrorKind::Spill => "#SPILL!",
            ErrorKind::Circ => "#CIRC!",
        }
    }
    pub fn parse(s: &str) -> Option<ErrorKind> {
        Self::ALL.into_iter().find(|e| e.as_str().eq_ignore_ascii_case(s))
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum Value {
    #[default]
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(ErrorKind),
}

impl Value {
    /// Numbers that cannot be shown or stored become #NUM!.
    pub fn num(n: f64) -> Value {
        if n.is_finite() {
            Value::Number(if n == 0.0 { 0.0 } else { n })
        } else {
            Value::Error(ErrorKind::Num)
        }
    }
    pub fn text(s: impl Into<String>) -> Value {
        Value::Text(s.into())
    }
    pub fn as_num(&self) -> Result<f64, ErrorKind> {
        match self {
            Value::Empty => Ok(0.0),
            Value::Number(n) => Ok(*n),
            Value::Bool(b) => Ok(*b as u8 as f64),
            Value::Text(s) => crate::input::parse_numeric(s).map(|(n, _)| n).ok_or(ErrorKind::Value),
            Value::Error(e) => Err(*e),
        }
    }
    pub fn as_bool(&self) -> Result<bool, ErrorKind> {
        match self {
            Value::Empty => Ok(false),
            Value::Number(n) => Ok(*n != 0.0),
            Value::Bool(b) => Ok(*b),
            Value::Text(s) if s.eq_ignore_ascii_case("true") => Ok(true),
            Value::Text(s) if s.eq_ignore_ascii_case("false") => Ok(false),
            Value::Text(_) => Err(ErrorKind::Value),
            Value::Error(e) => Err(*e),
        }
    }
    pub fn as_text(&self) -> Result<String, ErrorKind> {
        match self {
            Value::Empty => Ok(String::new()),
            Value::Number(n) => Ok(number_to_text(*n)),
            Value::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.into()),
            Value::Text(s) => Ok(s.clone()),
            Value::Error(e) => Err(*e),
        }
    }
    pub fn is_error(&self) -> bool {
        matches!(self, Value::Error(_))
    }

    /// Excel ordering: numbers < text < booleans, text ignoring case.
    pub fn compare(&self, other: &Value) -> Ordering {
        fn rank(v: &Value) -> u8 {
            match v {
                Value::Empty => 0,
                Value::Number(_) => 1,
                Value::Text(_) => 2,
                Value::Bool(_) => 3,
                Value::Error(_) => 4,
            }
        }
        match (self, other) {
            (Value::Number(a), Value::Number(b)) => cmp_num(*a, *b),
            (Value::Text(a), Value::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            // An empty cell takes the type of whatever it is compared with.
            (Value::Empty, Value::Number(b)) => cmp_num(0.0, *b),
            (Value::Number(a), Value::Empty) => cmp_num(*a, 0.0),
            (Value::Empty, Value::Text(b)) => "".cmp(b.as_str()),
            (Value::Text(a), Value::Empty) => a.as_str().cmp(""),
            (Value::Empty, Value::Bool(b)) => false.cmp(b),
            (Value::Bool(a), Value::Empty) => a.cmp(&false),
            _ => rank(self).cmp(&rank(other)),
        }
    }
}

/// Excel compares numbers at 15 significant digits, so 0.1+0.2 = 0.3 is TRUE.
pub fn cmp_num(a: f64, b: f64) -> Ordering {
    if a == b || (a - b).abs() <= a.abs().max(b.abs()) * 5e-16 * 2.0 {
        Ordering::Equal
    } else {
        a.partial_cmp(&b).unwrap_or(Ordering::Equal)
    }
}

/// Full-precision text (15 significant digits), as shown in the formula bar.
pub fn number_to_text(n: f64) -> String {
    significant(n, 15, 1e21, 1e-9)
}

/// Formats with at most `digits` significant digits, trimming trailing zeros.
/// Uses scientific notation at or above `big`, or below `small`.
pub fn significant(n: f64, digits: usize, big: f64, small: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    let sci = format!("{:.*e}", digits - 1, n);
    let (mantissa, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if n.abs() >= big || n.abs() < small {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{}E{}{:02}", trim(mantissa), sign, exp.abs());
    }
    // Go through the rounded mantissa so digits beyond the precision are dropped.
    let rounded: f64 = sci.parse().unwrap();
    let decimals = (digits as i32 - 1 - exp).max(0) as usize;
    trim(&format!("{:.*}", decimals, rounded))
}
