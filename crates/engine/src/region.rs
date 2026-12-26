//! Regional number and date habits, as set in Windows.
//!
//! Workbooks always store one neutral form: `1.5`, `=SUM(A1,2)`. What people type and see is
//! translated here, so a file means the same thing on every computer.

use crate::input::{parse_input, parse_numeric, Typed};
use crate::value::{number_to_text, Value};
use std::cell::Cell as Slot;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub decimal: char,
    /// Separates thousands
    pub group: char,
    /// 3/4/2024 means 3 April rather than March 4.
    pub day_first: bool,
}

impl Default for Region {
    fn default() -> Self {
        Region { decimal: '.', group: ',', day_first: false }
    }
}

thread_local! {
    static CURRENT: Slot<Region> = const { Slot::new(Region { decimal: '.', group: ',', day_first: false }) };
}

/// Applies to everything done on this thread from now on.
pub fn set(r: Region) {
    let valid = r.decimal != r.group && matches!(r.decimal, '.' | ',');
    CURRENT.with(|c| c.set(if valid { r } else { Region { day_first: r.day_first, ..Default::default() } }));
}

pub fn get() -> Region {
    CURRENT.with(|c| c.get())
}

/// With a decimal comma, formulas separate arguments with semicolons.
fn comma() -> bool {
    get().decimal == ','
}

/// Rewrites a neutral number such as `1,234.5` with regional separators.
pub fn number(s: &str) -> String {
    let r = get();
    if r.decimal == '.' && r.group == ',' {
        return s.to_string();
    }
    s.chars().map(|c| if c == '.' { r.decimal } else if c == ',' { r.group } else { c }).collect()
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{202f}')
}

/// The reverse of [`number`]. None if the text uses the wrong separators for this region.
fn neutral_number(s: &str) -> Option<String> {
    let r = get();
    let mut out = String::with_capacity(s.len());
    let c: Vec<char> = s.trim().chars().collect();
    for (i, &ch) in c.iter().enumerate() {
        let between = i > 0 && c[i - 1].is_ascii_digit() && c.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        out.push(match ch {
            _ if ch == r.decimal => '.',
            _ if ch == r.group || (is_space(r.group) && is_space(ch) && between) => ',',
            '\'' if r.group == '’' && between => ',',
            '.' | ',' => return None,
            _ => ch,
        });
    }
    Some(out)
}

fn is_amount(s: &str) -> bool {
    // Dates and times look the same everywhere apart from the order handled below.
    !s.contains([':', '/']) && parse_numeric(s).is_some_and(|(_, f)| !f.is_some_and(crate::format::is_date_format))
}

/// `3/4/2024` in a region that puts the day first.
fn day_first_date(s: &str) -> Option<String> {
    let (date, rest) = s.trim().split_once(' ').unwrap_or((s.trim(), ""));
    let p: Vec<&str> = date.split('/').collect();
    let [d, m, y] = p[..] else { return None };
    if d.len() > 2 {
        return None;
    }
    let name = crate::date::MONTHS.get(m.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(format!("{d}/{}/{y}{}{rest}", &name[..3], if rest.is_empty() { "" } else { " " }))
}

/// Turns what someone typed into the neutral form that is stored.
pub fn to_neutral(s: &str) -> String {
    if get() == Region::default() || s.starts_with('\'') {
        return s.to_string();
    }
    if s.starts_with('=') {
        return if comma() { formula(s, true) } else { s.to_string() };
    }
    if let Some(n) = neutral_number(s).filter(|n| is_amount(n)) {
        return n;
    }
    if get().day_first && s.contains('/') {
        // 3/25/2024 can't be day first, so it stays text rather than being guessed at.
        let found = day_first_date(s).filter(|d| parse_numeric(d).is_some());
        return found.unwrap_or_else(|| if parse_numeric(s).is_some() && !iso(s) { format!("'{s}") } else { s.to_string() });
    }
    // A number only by another region's rules is text here.
    if is_amount(s) { format!("'{s}") } else { s.to_string() }
}

fn iso(s: &str) -> bool {
    s.trim().split('/').next().is_some_and(|y| y.len() == 4)
}

/// Turns stored contents into what the formula bar shows.
pub fn to_local(s: &str) -> String {
    if get() == Region::default() {
        return s.to_string();
    }
    if s.starts_with('=') {
        return if comma() { formula(s, false) } else { s.to_string() };
    }
    if s.starts_with('\'') {
        // The mark may not be needed here: 1.5 is plain text where decimals use a comma.
        let text = &s[1..];
        let same = parse_input(&to_neutral(text)).0 == Typed::Value(Value::text(text));
        return if same && !text.starts_with(['\'', '=']) { text.into() } else { s.into() };
    }
    if is_amount(s) {
        return number(s);
    }
    // Text that would be read as a number here needs the mark.
    if parse_numeric(s).is_none() && parse_input(&to_neutral(s)).0 != parse_input(s).0 {
        return format!("'{s}");
    }
    s.to_string()
}

/// A number inside text, read by regional rules first and neutral ones otherwise.
pub fn parse(s: &str) -> Option<f64> {
    if get() == Region::default() {
        return parse_numeric(s).map(|x| x.0);
    }
    parse_numeric(&to_neutral(s)).or_else(|| parse_numeric(s)).map(|x| x.0)
}

/// Text for a number that becomes part of other text.
pub fn number_text(n: f64) -> String {
    number(&number_to_text(n))
}

/// Format codes in TEXT() are written with regional separators, such as "#.##0,00".
pub fn neutral_format(f: &str) -> String {
    if !comma() {
        return f.to_string();
    }
    let ph = |c: Option<char>| matches!(c, Some('0' | '#' | '?'));
    let c: Vec<char> = f.chars().collect();
    let sep = |ch: char| (1..c.len()).rev().find(|i| c[*i] == ch && ph(Some(c[*i - 1])) && ph(c.get(i + 1).copied()));
    let local = match (sep(','), sep('.')) {
        (Some(a), Some(b)) => a > b,
        // ",00" is decimals, ",##0" is thousands
        (Some(a), None) => c[a + 1..].iter().take(3).collect::<String>() != "##0",
        (None, Some(b)) => c[b + 1..].iter().take(3).collect::<String>() == "##0",
        _ => false,
    };
    if !local {
        return f.to_string();
    }
    let mut quoted = false;
    f.chars()
        .map(|ch| {
            quoted ^= ch == '"';
            match ch {
                ',' if !quoted => '.',
                '.' if !quoted => ',',
                _ => ch,
            }
        })
        .collect()
}

/// Swaps separators in a formula, leaving texts, sheet names and references alone.
/// With a decimal comma: `;` between arguments, and `.` between the columns of `{…}` lists.
fn formula(s: &str, neutral: bool) -> String {
    let c: Vec<char> = s.chars().collect();
    let point = if neutral { ',' } else { '.' };
    let word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '$' | '\\');
    let digit = |i: usize| c.get(i).is_some_and(|x| x.is_ascii_digit());
    // Whether a value, rather than an operator, belongs at this place.
    let starts_number = |i: usize| c[..i].iter().rev().find(|x| **x != ' ').is_some_and(|x| "=(;+-*/^&<>".contains(*x) || (!neutral && *x == ','));
    let (mut out, mut i, mut braces) = (String::with_capacity(s.len()), 0, 0);
    while i < c.len() {
        let ch = c[i];
        if ch == '"' || ch == '\'' {
            // Doubled quotes inside simply start another quoted stretch.
            let end = (i + 1..c.len()).find(|j| c[*j] == ch).unwrap_or(c.len() - 1);
            out.extend(&c[i..=end]);
            i = end + 1;
        } else if ch.is_ascii_digit() || (ch == point && digit(i + 1) && braces == 0 && starts_number(i)) {
            let start = i;
            if !ch.is_ascii_digit() {
                out.push('0'); // ,5 on its own would look like a separator
            }
            while digit(i) {
                i += 1;
            }
            let whole = i;
            let row = (start > 0 && c[start - 1] == ':') || c.get(whole) == Some(&':');
            let mut text: String = c[start..whole].iter().collect();
            if !row && c.get(i) == Some(&point) && digit(i + 1) && !(braces > 0 && !neutral && point == ',') {
                text.push(if neutral { '.' } else { ',' });
                i += 1;
                while digit(i) {
                    text.push(c[i]);
                    i += 1;
                }
            }
            out.push_str(&text);
            // The rest of something like 1E5; list columns in braces are handled below.
            while i < c.len() && word(c[i]) && !(braces > 0 && neutral && c[i] == '.') {
                out.push(c[i]);
                i += 1;
            }
        } else if word(ch) && !(braces > 0 && neutral && matches!(ch, '.' | '\\')) {
            while i < c.len() && word(c[i]) {
                out.push(c[i]);
                i += 1;
            }
        } else {
            braces += (ch == '{') as i32 - (ch == '}') as i32;
            out.push(match (ch, neutral, braces > 0) {
                (';', true, false) => ',',
                ('.' | '\\', true, true) => ',',
                (',', false, false) => ';',
                (',', false, true) => '.',
                _ => ch,
            });
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DE: Region = Region { decimal: ',', group: '.', day_first: true };

    #[test]
    fn typing_with_a_decimal_comma() {
        set(DE);
        for (typed, stored) in [
            ("1,5", "1.5"),
            ("1.234,50", "1,234.50"),
            ("1.234", "1,234"),
            ("-3,2 €", "-3.2 €"),
            ("12,5%", "12.5%"),
            ("1.5", "'1.5"),
            ("14.03.2024", "14.03.2024"),
            ("14/3/2024", "14/Mar/2024"),
            ("3/25/2024", "'3/25/2024"),
            ("2024-03-14", "2024-03-14"),
            ("12:30", "12:30"),
            ("hello, world", "hello, world"),
            ("=SUM(A1;1,5)", "=SUM(A1,1.5)"),
            ("=IF(A1>1,5;\"a;1,5\";'x;1,5'!B2)", "=IF(A1>1.5,\"a;1,5\",'x;1,5'!B2)"),
            ("=ROUND(A1,2)", "=ROUND(A1,2)"),
            ("=SUM(1:1;$2:$3)*1,5E3", "=SUM(1:1,$2:$3)*1.5E3"),
            ("={1,5.2;3.4}", "={1.5,2;3,4}"),
            ("=CEILING.MATH(2,5)", "=CEILING.MATH(2.5)"),
        ] {
            assert_eq!(to_neutral(typed), stored, "{typed}");
        }
        for stored in ["=SUM(A1,1.5)", "={1.5,2;3,4}", "=IF(A1=\"x,1.5\",LOG10(2.25),Sheet1!B$2)", "=A1:B2,C3", "1.5", "'1.5", "'1,5", "plain", "12.5%"] {
            assert_eq!(to_neutral(&to_local(stored)), stored, "{stored}");
        }
        assert_eq!(to_local("=.5*SUM(A1,.25)"), "=0,5*SUM(A1;0,25)");
        assert_eq!(to_neutral("=,5*IF(A1,,5)"), "=0.5*IF(A1,,5)");
        assert_eq!(to_local("1.5"), "1,5");
        assert_eq!(to_local("'1.5"), "1.5");
        // Text that a German keyboard would turn into a number keeps its mark.
        assert_eq!(to_local("1,5"), "'1,5");
        assert_eq!(parse("1,5"), Some(1.5));
        assert_eq!(neutral_format("#.##0,00"), "#,##0.00");
        assert_eq!(neutral_format("0.00"), "0.00");
        assert_eq!(neutral_format("0,0"), "0.0");
        assert_eq!(neutral_format("#.##0"), "#,##0");
    }

    #[test]
    fn other_regions() {
        assert_eq!(to_neutral("1.5"), "1.5");
        set(Region { decimal: ',', group: '\u{202f}', day_first: true });
        assert_eq!(to_neutral("1 234,5"), "1,234.5");
        assert_eq!(number("1,234.5"), "1\u{202f}234,5");
        assert_eq!(to_neutral("12 apples"), "12 apples");
        set(Region { day_first: true, ..Default::default() });
        assert_eq!(to_neutral("14/3/2024"), "14/Mar/2024");
        assert_eq!(to_neutral("1,234.5"), "1,234.5");
        assert_eq!(to_neutral("=SUM(1,2)"), "=SUM(1,2)");
    }
}
