//! Interprets what a person types into a cell.

use crate::date;
use crate::value::{ErrorKind, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Typed {
    Value(Value),
    Formula(String),
}

/// Returns the content plus a number format the text implies (such as a date format).
pub fn parse_input(s: &str) -> (Typed, Option<&'static str>) {
    if s.is_empty() {
        return (Typed::Value(Value::Empty), None);
    }
    if let Some(text) = s.strip_prefix('\'') {
        return (Typed::Value(Value::text(text)), None);
    }
    if let Some(f) = s.strip_prefix('=').filter(|f| !f.trim().is_empty()) {
        return (Typed::Formula(f.trim().to_string()), None);
    }
    let t = s.trim();
    if t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("false") {
        return (Typed::Value(Value::Bool(t.eq_ignore_ascii_case("true"))), None);
    }
    if let Some(e) = ErrorKind::parse(t) {
        return (Typed::Value(Value::Error(e)), None);
    }
    match parse_numeric(t) {
        Some((n, fmt)) => (Typed::Value(Value::num(n)), fmt),
        None => (Typed::Value(Value::text(s)), None),
    }
}

/// The text that would recreate a value if typed again.
pub fn value_to_input(v: &Value, num_fmt: &str) -> String {
    match v {
        Value::Empty => String::new(),
        Value::Number(n) => {
            let n = *n;
            if crate::format::is_date_format(num_fmt) && (0.0..date::MAX_SERIAL).contains(&n) {
                if let Some(s) = date_input(n) {
                    return s;
                }
            }
            if num_fmt.contains('%') {
                return format!("{}%", crate::value::number_to_text(n * 100.0));
            }
            crate::value::number_to_text(n)
        }
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Value::Error(e) => e.as_str().into(),
        Value::Text(s) => {
            // Cells formatted as Text take everything literally already.
            if num_fmt == "@" && !s.starts_with('\'') {
                return s.clone();
            }
            // Text that looks like something else needs the ' prefix to stay text.
            let ambiguous = s.starts_with('\'') || parse_input(s).0 != Typed::Value(v.clone());
            if ambiguous { format!("'{s}") } else { s.clone() }
        }
    }
}

fn date_input(n: f64) -> Option<String> {
    let secs = ((n - n.floor()) * 86400.0).round() as u32;
    // Fractions of a second can't be written this way, so show the raw number instead.
    if ((n - n.floor()) * 86400.0 - secs as f64).abs() > 0.01 || secs >= 86400 {
        return None;
    }
    let time = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    if n < 1.0 {
        return Some(time);
    }
    let (y, m, d) = date::ymd(n)?;
    date::valid(y, m, d)?;
    let day = format!("{y:04}-{m:02}-{d:02}");
    Some(if secs == 0 { day } else { format!("{day} {time}") })
}

/// Parses numbers, percentages, money, dates and times.
pub fn parse_numeric(s: &str) -> Option<(f64, Option<&'static str>)> {
    let t = s.trim();
    if t.is_empty() || t.len() > 64 {
        return None;
    }
    parse_amount(t).or_else(|| parse_date_time(t))
}

fn parse_amount(t: &str) -> Option<(f64, Option<&'static str>)> {
    let (neg, body) = if let Some(b) = t.strip_prefix('(').and_then(|b| b.strip_suffix(')')) {
        (true, b)
    } else if let Some(b) = t.strip_prefix('-') {
        (true, b.trim_start())
    } else {
        (false, t.strip_prefix('+').unwrap_or(t))
    };
    let sign = if neg { -1.0 } else { 1.0 };
    if let Some(p) = body.strip_suffix('%') {
        let (n, _) = plain(p.trim_end())?;
        let fmt = if p.contains('.') { "0.00%" } else { "0%" };
        return Some((sign * n / 100.0, Some(fmt)));
    }
    for (symbol, whole, cents) in
        [("$", "$#,##0", "$#,##0.00"), ("€", "#,##0 \"€\"", "#,##0.00 \"€\""), ("£", "£#,##0", "£#,##0.00")]
    {
        if let Some(b) = body.strip_prefix(symbol).or_else(|| body.strip_suffix(symbol)) {
            let (n, _) = plain(b.trim())?;
            return Some((sign * n, Some(if b.contains('.') { cents } else { whole })));
        }
    }
    let (n, grouped) = plain(body)?;
    let fmt = grouped.then_some(if body.contains('.') { "#,##0.00" } else { "#,##0" });
    Some((sign * n, fmt))
}

/// An unsigned number; the flag says whether it used thousands separators.
fn plain(s: &str) -> Option<(f64, bool)> {
    // Rust would also accept "inf" and "nan".
    if !s.starts_with(|c: char| c.is_ascii_digit() || c == '.') || s == "." {
        return None;
    }
    if !s.contains(',') {
        return s.parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| (n, false));
    }
    let int = s.split('.').next().unwrap();
    let mut groups = int.split(',');
    let first = groups.next().unwrap();
    let digits = |g: &str| g.bytes().all(|b| b.is_ascii_digit());
    if first.is_empty() || first.len() > 3 || !digits(first) || !groups.all(|g| g.len() == 3 && digits(g)) {
        return None;
    }
    if s[int.len()..].contains(',') {
        return None;
    }
    s.replace(',', "").parse().ok().map(|n| (n, true))
}

fn parse_date_time(t: &str) -> Option<(f64, Option<&'static str>)> {
    if let Some(time) = parse_time(t) {
        return Some(time);
    }
    if let Some((n, f)) = parse_date(t) {
        return Some((n, Some(f)));
    }
    // "2024-01-05 14:30", also with a T between the parts.
    for (i, _) in t.match_indices([' ', 'T']) {
        if let (Some((d, _)), Some((h, _))) = (parse_date(&t[..i]), parse_time(t[i + 1..].trim())) {
            return Some((d + h, Some("yyyy-mm-dd hh:mm")));
        }
    }
    None
}

fn parse_time(t: &str) -> Option<(f64, Option<&'static str>)> {
    let lower = t.to_ascii_lowercase();
    let (body, half) = match (lower.strip_suffix("am"), lower.strip_suffix("pm")) {
        (Some(b), _) => (b.trim_end(), Some(0)),
        (_, Some(b)) => (b.trim_end(), Some(12)),
        _ => (lower.as_str(), None),
    };
    let parts: Vec<&str> = body.split(':').collect();
    if !(2..=3).contains(&parts.len())
        || parts.iter().any(|p| p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let n: Vec<u32> = parts.iter().map(|p| p.parse().unwrap()).collect();
    let (mut h, m, s) = (n[0], n[1], n.get(2).copied().unwrap_or(0));
    if m > 59 || s > 59 || h > 23 {
        return None;
    }
    if let Some(add) = half {
        if !(1..=12).contains(&h) {
            return None;
        }
        h = h % 12 + add;
    }
    let fmt = match (half.is_some(), parts.len()) {
        (true, 2) => "h:mm AM/PM",
        (true, _) => "h:mm:ss AM/PM",
        (false, 2) => "hh:mm",
        _ => "hh:mm:ss",
    };
    Some(((h * 3600 + m * 60 + s) as f64 / 86400.0, Some(fmt)))
}

fn parse_date(t: &str) -> Option<(f64, &'static str)> {
    let sep = ['-', '/', '.', ' '].into_iter().find(|c| t.contains(*c))?;
    let parts: Vec<&str> = t.split(sep).filter(|p| !p.is_empty()).collect();
    if parts.len() != 3 {
        return None;
    }
    let num = |s: &str| -> Option<u32> {
        (s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
    };
    let year = |s: &str| -> Option<i64> {
        let y = num(s)? as i64;
        match s.len() {
            4 => Some(y),
            2 => Some(if y < 30 { 2000 + y } else { 1900 + y }),
            _ => None,
        }
    };
    let month = |s: &str| -> Option<u32> {
        let s = s.trim_end_matches(',');
        date::MONTHS
            .iter()
            .position(|m| m.eq_ignore_ascii_case(s) || m[..3].eq_ignore_ascii_case(s))
            .map(|i| i as u32 + 1)
    };
    if let Some(m) = month(parts[1]) {
        // 14/Mar/2024 is how day-first dates typed with slashes are stored.
        let fmt = if sep == '/' { "dd/mm/yyyy" } else { "d-mmm-yyyy" };
        return date::valid(year(parts[2])?, m, num(parts[0])?).map(|n| (n, fmt));
    }
    if let Some(m) = month(parts[0]) {
        return date::valid(year(parts[2])?, m, num(parts[1].trim_end_matches(','))?).map(|n| (n, "d-mmm-yyyy"));
    }
    match sep {
        '-' | '/' if parts[0].len() == 4 => {
            date::valid(year(parts[0])?, num(parts[1])?, num(parts[2])?).map(|n| (n, "yyyy-mm-dd"))
        }
        '/' => date::valid(year(parts[2])?, num(parts[0])?, num(parts[1])?).map(|n| (n, "m/d/yyyy")),
        // 24.12.2026 is always day first.
        '.' => date::valid(year(parts[2])?, num(parts[1])?, num(parts[0])?).map(|n| (n, "dd.mm.yyyy")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Option<(f64, Option<&'static str>)> {
        parse_numeric(s)
    }

    #[test]
    fn numbers() {
        assert_eq!(n("42"), Some((42.0, None)));
        assert_eq!(n("-1.5e3"), Some((-1500.0, None)));
        assert_eq!(n("1,234.50"), Some((1234.5, Some("#,##0.00"))));
        assert_eq!(n("1,23"), None);
        assert_eq!(n("12%"), Some((0.12, Some("0%"))));
        assert_eq!(n("$1,200"), Some((1200.0, Some("$#,##0"))));
        assert_eq!(n("(50)"), Some((-50.0, None)));
        for bad in ["inf", "nan", "abc", "1 2", "--3", "1.2.3.4", ".", "1e999"] {
            assert_eq!(n(bad), None, "{bad}");
        }
    }

    #[test]
    fn dates() {
        for s in ["2024-01-01", "1/1/2024", "01.01.2024", "1-Jan-2024", "January 1, 2024", "1 Jan 2024"] {
            assert_eq!(n(s).map(|x| x.0), Some(45292.0), "{s}");
        }
        assert_eq!(n("2023-02-29"), None);
        assert_eq!(n("2024-01-01 12:00"), Some((45292.5, Some("yyyy-mm-dd hh:mm"))));
        assert_eq!(n("6:00 PM"), Some((0.75, Some("h:mm AM/PM"))));
    }

    #[test]
    fn text_survives_a_round_trip() {
        for s in ["hello", "007x", "'quoted", "=1+1", "123", "2024-01-01", "TRUE", " 5 "] {
            let v = Value::text(s);
            assert_eq!(parse_input(&value_to_input(&v, "General")).0, Typed::Value(v), "{s}");
        }
    }
}
