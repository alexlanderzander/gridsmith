//! Renders values using Excel number format codes.

use crate::date;
use crate::value::{significant, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub text: String,
    /// Colour named in the format code, such as [Red].
    pub color: Option<&'static str>,
}

fn plain(text: impl Into<String>) -> Display {
    Display { text: text.into(), color: None }
}

/// How a number without a format is shown, with regional separators.
pub fn general(n: f64) -> String {
    crate::region::number(&neutral_general(n))
}

fn neutral_general(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e11 {
        return format!("{}", if n == 0.0 { 0.0 } else { n });
    }
    // Excel shows up to 11 characters; large numbers get fewer decimals.
    if n.abs() >= 1e11 || n.abs() < 1e-9 {
        return significant(n, 6, 1e11, 1e-9);
    }
    significant(n, 10, 1e11, 1e-9)
}

pub fn display(v: &Value, fmt: &str) -> Display {
    match v {
        Value::Empty => plain(""),
        Value::Bool(b) => plain(if *b { "TRUE" } else { "FALSE" }),
        Value::Error(e) => plain(e.as_str()),
        Value::Number(n) if is_general(fmt) => plain(general(*n)),
        Value::Number(n) => number(*n, fmt),
        Value::Text(s) if is_general(fmt) || fmt == "@" => plain(s.clone()),
        Value::Text(s) => match sections(fmt).get(3).or(sections(fmt).iter().find(|s| s.contains('@'))) {
            Some(sec) => text_section(s, sec),
            None => plain(s.clone()),
        },
    }
}

fn is_general(fmt: &str) -> bool {
    fmt.is_empty() || fmt.eq_ignore_ascii_case("general")
}

/// Splits on ; outside quotes and escapes.
fn sections(fmt: &str) -> Vec<&str> {
    let (mut out, mut start, mut quoted, mut skip) = (Vec::new(), 0, false, false);
    for (i, c) in fmt.char_indices() {
        if skip {
            skip = false;
        } else if c == '"' {
            quoted = !quoted;
        } else if !quoted && c == '\\' {
            skip = true;
        } else if !quoted && c == ';' {
            out.push(&fmt[start..i]);
            start = i + 1;
        }
    }
    out.push(&fmt[start..]);
    out
}

#[derive(Debug, PartialEq)]
enum Part {
    Lit(String),
    /// Digit placeholder: 0, # or ?
    Digit(char),
    Point,
    Comma,
    Percent,
    Exp(bool),
    /// Date/time code: letter and repeat count
    Date(char, usize),
    /// [h], [m] or [s]
    Elapsed(char),
    AmPm(bool),
    /// Fractions of a second
    SubSec(usize),
    At,
    General,
}

struct Section {
    parts: Vec<Part>,
    color: Option<&'static str>,
    cond: Option<(String, f64)>,
}

fn parse_section(s: &str) -> Section {
    let c: Vec<char> = s.chars().collect();
    let (mut parts, mut color, mut cond, mut i) = (Vec::new(), None, None, 0);
    let is_date = is_date_section(s);
    let lit = |parts: &mut Vec<Part>, t: &str| {
        if let Some(Part::Lit(l)) = parts.last_mut() {
            l.push_str(t);
        } else {
            parts.push(Part::Lit(t.to_string()));
        }
    };
    while i < c.len() {
        let ch = c[i];
        match ch {
            '"' => {
                let end = (i + 1..c.len()).find(|j| c[*j] == '"').unwrap_or(c.len());
                lit(&mut parts, &c[i + 1..end].iter().collect::<String>());
                i = end;
            }
            '\\' if i + 1 < c.len() => {
                i += 1;
                lit(&mut parts, &c[i].to_string());
            }
            '_' => {
                i += 1;
                lit(&mut parts, " ");
            }
            '*' => i += 1,
            '[' => {
                let end = (i + 1..c.len()).find(|j| c[*j] == ']').unwrap_or(c.len() - 1);
                let inner: String = c[i + 1..end.max(i + 1)].iter().collect();
                i = end;
                let low = inner.to_ascii_lowercase();
                if let Some(cur) = inner.strip_prefix('$') {
                    lit(&mut parts, cur.split('-').next().unwrap_or(""));
                } else if !low.is_empty() && ["h", "m", "s"].iter().any(|x| low.chars().all(|y| x.starts_with(y))) {
                    parts.push(Part::Elapsed(low.chars().next().unwrap()));
                } else if low.starts_with(['<', '>', '=']) {
                    let split = low.find(|c: char| !"<>=".contains(c)).unwrap_or(low.len());
                    if let Ok(n) = low[split..].parse() {
                        cond = Some((low[..split].to_string(), n));
                    }
                } else {
                    color = match low.as_str() {
                        "red" => Some("#c00000"),
                        "blue" => Some("#0000ff"),
                        "green" => Some("#00a000"),
                        "yellow" => Some("#c0a000"),
                        "magenta" => Some("#c000c0"),
                        "cyan" => Some("#00a0a0"),
                        "white" => Some("#ffffff"),
                        "black" => Some("#000000"),
                        _ => color,
                    };
                }
            }
            '@' => parts.push(Part::At),
            _ if c[i..].iter().take(7).collect::<String>().eq_ignore_ascii_case("general") => {
                parts.push(Part::General);
                i += 6;
            }
            _ if is_date => {
                let rest: String = c[i..].iter().take(5).collect::<String>().to_ascii_uppercase();
                let low = ch.to_ascii_lowercase();
                if rest == "AM/PM" {
                    parts.push(Part::AmPm(true));
                    i += 4;
                } else if rest.starts_with("A/P") {
                    parts.push(Part::AmPm(false));
                    i += 2;
                } else if "ymdhs".contains(low) {
                    let n = c[i..].iter().take_while(|x| x.to_ascii_lowercase() == low).count();
                    parts.push(Part::Date(low, n));
                    i += n - 1;
                } else if ch == '.' && c.get(i + 1) == Some(&'0') {
                    let n = c[i + 1..].iter().take_while(|x| **x == '0').count();
                    parts.push(Part::SubSec(n));
                    i += n;
                } else {
                    lit(&mut parts, &ch.to_string());
                }
            }
            '0' | '#' | '?' => parts.push(Part::Digit(ch)),
            '.' => parts.push(Part::Point),
            ',' => parts.push(Part::Comma),
            '%' => parts.push(Part::Percent),
            'E' | 'e' if matches!(c.get(i + 1), Some('+' | '-')) => {
                parts.push(Part::Exp(c[i + 1] == '+'));
                i += 1;
            }
            _ => lit(&mut parts, &ch.to_string()),
        }
        i += 1;
    }
    Section { parts, color, cond }
}

fn is_date_section(s: &str) -> bool {
    let (mut quoted, mut chars) = (false, s.chars().peekable());
    let mut bracket = String::new();
    let mut in_bracket = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '\\' | '_' | '*' => {
                chars.next();
            }
            '[' => {
                in_bracket = true;
                bracket.clear();
            }
            ']' => {
                in_bracket = false;
                let b = bracket.to_ascii_lowercase();
                if !b.is_empty() && ["h", "m", "s"].iter().any(|x| b.chars().all(|y| x.starts_with(y))) {
                    return true;
                }
            }
            _ if in_bracket => bracket.push(c),
            'y' | 'm' | 'd' | 'h' | 's' | 'Y' | 'M' | 'D' | 'H' | 'S' => return true,
            // "General" contains no date letters, and E only appears in scientific formats.
            _ => {}
        }
    }
    false
}

pub fn is_date_format(fmt: &str) -> bool {
    !is_general(fmt) && is_date_section(sections(fmt)[0])
}

fn text_section(s: &str, sec: &str) -> Display {
    let sec = parse_section(sec);
    let text = sec
        .parts
        .iter()
        .map(|p| match p {
            Part::Lit(l) => l.as_str(),
            Part::At | Part::General => s,
            _ => "",
        })
        .collect::<String>();
    Display { text, color: sec.color }
}

fn number(n: f64, fmt: &str) -> Display {
    let secs: Vec<Section> = sections(fmt).into_iter().map(parse_section).collect();
    let meets = |s: &Section| match &s.cond {
        Some((op, x)) => match op.as_str() {
            "<" => n < *x,
            "<=" => n <= *x,
            ">" => n > *x,
            ">=" => n >= *x,
            "<>" => n != *x,
            _ => n == *x,
        },
        None => true,
    };
    let numeric = secs.len().min(3);
    // Which section applies, and whether that section itself conveys the sign.
    let (sec, abs) = if secs[..numeric].iter().any(|s| s.cond.is_some()) {
        match secs[..numeric].iter().position(meets) {
            Some(i) => (&secs[i], i > 0 && n < 0.0),
            None => return plain("#".repeat(8)),
        }
    } else {
        match numeric {
            1 => (&secs[0], false),
            2 if n < 0.0 => (&secs[1], true),
            3 if n < 0.0 => (&secs[1], true),
            3 if n == 0.0 => (&secs[2], false),
            _ => (&secs[0], false),
        }
    };
    let n = if abs { n.abs() } else { n };
    let has = |f: fn(&Part) -> bool| sec.parts.iter().any(f);
    let text = if has(|p| matches!(p, Part::Date(..) | Part::Elapsed(_) | Part::AmPm(_))) {
        match date_text(n, &sec.parts) {
            Some(t) => t,
            None => "#".repeat(8), // Excel also fills the cell with # for invalid dates
        }
    } else if has(|p| matches!(p, Part::Digit(_))) {
        fraction_text(n, &sec.parts).unwrap_or_else(|| number_text(n, &sec.parts))
    } else {
        let sign = if n < 0.0 { "-" } else { "" };
        let body: String = sec
            .parts
            .iter()
            .map(|p| match p {
                Part::Lit(l) => l.clone(),
                Part::General | Part::At => general(n.abs()),
                Part::Percent => "%".into(),
                _ => String::new(),
            })
            .collect();
        format!("{sign}{body}")
    };
    Display { text, color: sec.color }
}

/// Formats such as `# ?/?` (closest simple fraction) and `# ?/8` (eighths).
fn fraction_text(n: f64, parts: &[Part]) -> Option<String> {
    let slash = parts.iter().position(|p| matches!(p, Part::Lit(l) if l.starts_with('/')))?;
    let digit = |p: Option<&Part>| matches!(p, Some(Part::Digit(_)));
    if slash == 0 || !digit(parts.get(slash - 1)) {
        return None;
    }
    let Part::Lit(l) = &parts[slash] else { return None };
    let fixed: String = l[1..].chars().take_while(|c| c.is_ascii_digit()).collect();
    let after = parts[slash + 1..].iter().take_while(|p| digit(Some(p))).count();
    let top = parts[..slash].iter().rev().take_while(|p| digit(Some(p))).count();
    let has_whole = parts[..slash - top].iter().any(|p| digit(Some(p)));
    let v = n.abs();
    let whole = if has_whole { v.floor() } else { 0.0 };
    let rest = v - whole;
    let (mut a, b) = if let Some(d) = fixed.parse::<f64>().ok().filter(|d| *d > 0.0) {
        ((rest * d).round(), d)
    } else if after > 0 {
        let max = 10f64.powi(after.min(4) as i32) - 1.0;
        let mut best = (rest.round(), 1.0);
        for d in 1..=max as u32 {
            let d = d as f64;
            let a = (rest * d).round();
            if (a / d - rest).abs() + 1e-12 < (best.0 / best.1 - rest).abs() {
                best = (a, d);
            }
        }
        best
    } else {
        return None;
    };
    let mut whole = whole;
    if has_whole && a == b {
        (whole, a) = (whole + 1.0, 0.0);
    }
    let sign = if n < 0.0 && whole + a > 0.0 { "-" } else { "" };
    Some(match (has_whole, a == 0.0) {
        (true, true) => format!("{sign}{whole}"),
        (true, false) if whole > 0.0 => format!("{sign}{whole} {a}/{b}"),
        _ => format!("{sign}{a}/{b}"),
    })
}

fn number_text(n: f64, parts: &[Part]) -> String {
    let first = parts.iter().position(|p| matches!(p, Part::Digit(_))).unwrap();
    let exp_at = parts.iter().position(|p| matches!(p, Part::Exp(_)));
    let mant_end = exp_at.unwrap_or(parts.len());
    let last = parts[..mant_end].iter().rposition(|p| matches!(p, Part::Digit(_))).unwrap_or(first);
    let point = parts[..mant_end].iter().position(|p| matches!(p, Part::Point)).unwrap_or(mant_end);
    let digits = |r: &[Part]| -> Vec<char> {
        r.iter().filter_map(|p| if let Part::Digit(c) = p { Some(*c) } else { None }).collect()
    };
    let int_ph = digits(&parts[..point]);
    let dec_ph = digits(&parts[point.min(mant_end)..mant_end]);
    let last_int = parts[..point].iter().rposition(|p| matches!(p, Part::Digit(_)));
    // A comma between digits groups thousands; commas after the last digit divide by 1000.
    let grouped = last_int.is_some_and(|l| parts[first..l].contains(&Part::Comma));
    let scale = parts[last + 1..mant_end].iter().take_while(|p| **p == Part::Comma).count()
        + last_int.filter(|l| *l != last).map_or(0, |l| parts[l + 1..point].iter().take_while(|p| **p == Part::Comma).count());
    let percents = parts.iter().filter(|p| **p == Part::Percent).count() as i32;
    let mut v = n.abs() * 100f64.powi(percents) / 1000f64.powi(scale as i32);

    let mut exp_text = String::new();
    if let Some(e) = exp_at {
        let width = digits(&parts[e..]).iter().filter(|c| **c == '0').count().max(1);
        let step = int_ph.len().max(1) as i32;
        let mut exp = 0;
        if v != 0.0 {
            exp = (v.log10().floor() as i32).div_euclid(step) * step;
            let scaled = v / 10f64.powi(exp);
            // Rounding can push 9.99 up to 10.0, which needs the next exponent.
            if format!("{:.*}", dec_ph.len(), scaled).parse::<f64>().unwrap_or(0.0) >= 10f64.powi(step) {
                exp += step;
            }
            v /= 10f64.powi(exp);
        }
        let plus = matches!(parts[e], Part::Exp(true));
        let sign = if exp < 0 { "-" } else if plus { "+" } else { "" };
        exp_text = format!("E{sign}{:0width$}", exp.abs());
    }

    let fixed = round_text(v, dec_ph.len());
    let (int, dec) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let int = int.trim_start_matches('0');
    let min_int = int_ph.iter().rev().position(|c| *c == '#').unwrap_or(int_ph.len());
    let mut int_text = format!("{}{}", "0".repeat(min_int.saturating_sub(int.len())), int);
    if grouped {
        let len = int_text.len();
        let region = crate::region::get();
        int_text = int_text
            .chars()
            .enumerate()
            .flat_map(|(i, c)| ((i > 0 && (len - i) % 3 == 0).then_some(region.group)).into_iter().chain([c]))
            .collect();
    }
    let mut dec = dec.to_string();
    while dec.ends_with('0') && dec_ph.get(dec.len() - 1).is_some_and(|c| *c != '0') {
        dec.pop();
    }

    // Place digits into the pattern so literals between placeholders (as in 000-0000) stay put.
    let interleaved = parts[first..last_int.unwrap_or(first)].iter().any(|p| matches!(p, Part::Lit(_)));
    let mut out = String::new();
    let mut body_done = false;
    let mut remaining: Vec<char> = int_text.chars().collect();
    let mut left = int_ph.len();
    for (i, p) in parts.iter().enumerate() {
        match p {
            Part::Lit(l) => out.push_str(l),
            Part::Percent => out.push('%'),
            Part::Digit(ph) if interleaved && i < point => {
                left -= 1;
                let take = remaining.len().saturating_sub(left);
                let chunk: String = remaining.drain(..take).collect();
                if chunk.is_empty() && *ph == '0' {
                    out.push('0');
                }
                out.push_str(&chunk);
            }
            Part::Digit(_) | Part::Point if i < mant_end => {
                if !body_done && (i >= point || !interleaved) {
                    if !interleaved {
                        out.push_str(&int_text);
                    }
                    if point < mant_end {
                        out.push(crate::region::get().decimal);
                    }
                    out.push_str(&dec);
                    body_done = true;
                }
            }
            Part::Exp(_) => out.push_str(&exp_text),
            _ => {}
        }
    }
    let is_zero = fixed.bytes().all(|b| b == b'0' || b == b'.');
    if n < 0.0 && !is_zero {
        out.insert(0, '-');
    }
    out
}

/// Rounds half away from zero on the decimal value a person sees, so 2.675 shows as 2.68.
fn round_text(v: f64, decimals: usize) -> String {
    let r = crate::eval::round_half_up(v, decimals as i32);
    format!("{:.*}", decimals, r)
}

fn date_text(n: f64, parts: &[Part]) -> Option<String> {
    let elapsed = parts.iter().any(|p| matches!(p, Part::Elapsed(_)));
    if n < 0.0 || n >= date::MAX_SERIAL {
        return None;
    }
    let sub = parts.iter().find_map(|p| if let Part::SubSec(n) = p { Some(*n) } else { None }).unwrap_or(0);
    // Round once, in the smallest unit shown, so that 23:59:59.9 carries into the next day.
    let unit = 10f64.powi(sub.min(3) as i32);
    let total = (n * 86400.0 * unit).round();
    let secs = (total / unit).floor();
    let frac = (total - secs * unit) as u64;
    let day = (secs / 86400.0).floor();
    let sod = (secs - day * 86400.0) as u32;
    let (y, mo, d) = date::ymd(day)?;
    let (h, mi, s) = (sod / 3600, sod / 60 % 60, sod % 60);
    let ampm = parts.iter().any(|p| matches!(p, Part::AmPm(_)));
    let pad = |v: u32, n: usize| if n >= 2 { format!("{v:02}") } else { v.to_string() };
    let time_parts: Vec<Option<char>> = parts
        .iter()
        .map(|p| match p {
            Part::Date(c, _) | Part::Elapsed(c) => Some(*c),
            _ => None,
        })
        .collect();
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        match p {
            Part::Lit(l) => out.push_str(l),
            Part::Date('y', n) => out.push_str(&if *n <= 2 { format!("{:02}", y % 100) } else { y.to_string() }),
            Part::Date('m', n) => {
                // m means minutes right after an hour or right before seconds.
                let prev = time_parts[..i].iter().rev().flatten().next();
                let next = time_parts[i + 1..].iter().flatten().next();
                if *n <= 2 && (prev == Some(&'h') || next == Some(&'s')) {
                    out.push_str(&pad(mi, *n));
                } else {
                    let name = date::MONTHS[mo as usize - 1];
                    out.push_str(&match n {
                        1 | 2 => pad(mo, *n),
                        3 => name[..3].to_string(),
                        5 => name[..1].to_string(),
                        _ => name.to_string(),
                    });
                }
            }
            Part::Date('d', n) => {
                let name = date::DAYS[date::weekday(day) as usize];
                out.push_str(&match n {
                    1 | 2 => pad(d, *n),
                    3 => name[..3].to_string(),
                    _ => name.to_string(),
                });
            }
            Part::Date('h', n) => out.push_str(&pad(if ampm { (h + 11) % 12 + 1 } else { h }, *n)),
            Part::Date('s', n) => out.push_str(&pad(s, *n)),
            Part::Elapsed(c) if elapsed => {
                let v = match c {
                    'h' => secs / 3600.0,
                    'm' => secs / 60.0,
                    _ => secs,
                };
                out.push_str(&format!("{}", v.floor()));
            }
            Part::AmPm(long) => out.push_str(match (h >= 12, long) {
                (true, true) => "PM",
                (false, true) => "AM",
                (true, false) => "P",
                (false, false) => "A",
            }),
            Part::SubSec(n) => out.push_str(&format!("{}{:0w$}", crate::region::get().decimal, frac, w = (*n).min(3))),
            _ => {}
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: f64, fmt: &str) -> String {
        display(&Value::Number(n), fmt).text
    }

    #[test]
    fn general_numbers() {
        assert_eq!(f(0.1 + 0.2, "General"), "0.3");
        assert_eq!(f(1234567.0, "General"), "1234567");
        assert_eq!(f(1.0 / 3.0, "General"), "0.3333333333");
        assert_eq!(f(123456789012.0, "General"), "1.23457E+11");
        assert_eq!(f(-0.5, "General"), "-0.5");
    }

    #[test]
    fn number_formats() {
        assert_eq!(f(1234.5, "#,##0.00"), "1,234.50");
        assert_eq!(f(-1234.5, "#,##0"), "-1,235");
        assert_eq!(f(0.0, "0.00"), "0.00");
        assert_eq!(f(0.5, "#.##"), ".5");
        assert_eq!(f(0.256, "0.0%"), "25.6%");
        assert_eq!(f(-5.0, "0.00;(0.00)"), "(5.00)");
        assert_eq!(f(0.0, "0;-0;\"-\""), "-");
        assert_eq!(f(1234.5, "$#,##0.00"), "$1,234.50");
        assert_eq!(f(1234.5, "#,##0.00 [$€-407]"), "1,234.50 €");
        assert_eq!(f(12345.0, "0.00E+00"), "1.23E+04");
        assert_eq!(f(1500000.0, "0.0,,\"M\""), "1.5M");
        assert_eq!(f(5551234.0, "000-0000"), "555-1234");
        assert_eq!(f(7.0, "000"), "007");
        assert_eq!(f(2.675, "0.00"), "2.68");
        assert_eq!(f(-0.001, "0.00"), "0.00");
        assert_eq!(display(&Value::Number(-1.0), "0;[Red]-0").color, Some("#c00000"));
    }

    #[test]
    fn date_formats() {
        assert_eq!(f(45292.0, "yyyy-mm-dd"), "2024-01-01");
        let fractions = [(1.5, "# ?/?", "1 1/2"), (0.3333, "# ?/?", "1/3"), (-2.99, "# ?/?", "-3"), (0.52, "# ??/??", "13/25"), (1.3, "# ?/8", "1 2/8"), (2.5, "?/?", "5/2"), (4.0, "# ?/?", "4")];
        for (n, code, want) in fractions {
            assert_eq!(f(n, code), want, "{n} {code}");
        }
        assert_eq!(f(45292.5, "d mmm yyyy h:mm AM/PM"), "1 Jan 2024 12:00 PM");
        assert_eq!(f(45292.0, "dddd, mmmm d"), "Monday, January 1");
        assert_eq!(f(0.5, "hh:mm:ss"), "12:00:00");
        assert_eq!(f(1.5, "[h]:mm"), "36:00");
        assert_eq!(f(-1.0, "yyyy-mm-dd"), "########");
        assert!(is_date_format("m/d/yy"));
        assert!(!is_date_format("#,##0.00 \"days\""));
        assert!(!is_date_format("[Red]0.00"));
    }

    #[test]
    fn hostile_formats_do_not_panic() {
        for fmt in ["[", "[]", "\\", "\"", "_", "*", ";;;", "0.0.0", "E+", "0E+", ",,,", ".", "%", "[$", "[h", "#,", "@;@"] {
            for n in [0.0, -1.5, 1e300, 45292.7] {
                f(n, fmt);
            }
            display(&Value::text("x"), fmt);
        }
    }
}
