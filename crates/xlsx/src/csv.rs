//! Comma-separated text, for exchanging plain data.

use gridsmith_engine::*;

/// Reads CSV, TSV or semicolon-separated text. Every value is treated as if typed,
/// except that formulas stay text: a data file shouldn't be able to run calculations.
pub fn read(text: &str) -> Vec<(u32, u32, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or("");
    // Where decimals use a comma, files separate values with semicolons instead.
    let usual = separator();
    let sep = [',', ';', '\t'].into_iter().max_by_key(|s| (first.matches(*s).count(), *s == usual)).unwrap();
    let sep = if usual == ';' && sep == ',' && first.contains(';') { ';' } else { sep };
    let (mut out, mut field, mut quoted, mut was_quoted) = (Vec::new(), String::new(), false, false);
    let (mut r, mut c) = (0, 0);
    let mut chars = text.chars().peekable();
    let mut push = |r: u32, c: u32, field: &mut String, was_quoted: &mut bool| {
        let v = std::mem::take(field);
        if !v.is_empty() {
            out.push((r, c, if v.starts_with(['=', '\'']) { format!("'{v}") } else if sep == ',' { v } else { region::to_neutral(&v) }));
        }
        *was_quoted = false;
    };
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() && !was_quoted => (quoted, was_quoted) = (true, true),
            _ if quoted => field.push(ch),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                push(r, c, &mut field, &mut was_quoted);
                (r, c) = (r + 1, 0);
            }
            _ if ch == sep => {
                push(r, c, &mut field, &mut was_quoted);
                c += 1;
            }
            _ => field.push(ch),
        }
    }
    push(r, c, &mut field, &mut was_quoted);
    out
}

fn separator() -> char {
    if region::get().decimal == ',' { ';' } else { ',' }
}

/// Writes one sheet as it is displayed, the way Excel does in the same region.
pub fn write(book: &Book, sheet: u32) -> String {
    let Some(s) = book.state.sheet(sheet) else { return String::new() };
    let (rows, cols) = s.used();
    let sep = separator();
    let mut grid = std::collections::BTreeMap::new();
    if rows > 0 {
        for v in book.view(sheet, Range::new(0, 0, rows - 1, cols - 1)) {
            grid.insert((v.r, v.c), v.t);
        }
    }
    // The mark at the start tells Excel the text is UTF-8.
    let mut out = String::from("\u{feff}");
    for r in 0..rows {
        for c in 0..cols {
            if c > 0 {
                out.push(sep);
            }
            if let Some(t) = grid.get(&(r, c)) {
                if t.contains([sep, '"', '\n', '\r']) {
                    out.push_str(&format!("\"{}\"", t.replace('"', "\"\"")));
                } else {
                    out.push_str(t);
                }
            }
        }
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_parsing() {
        let got = read("\u{feff}a,\"b, \"\"c\"\"\",\r\n1,=2+2,\"x\ny\"\r\n");
        let want = [(0, 0, "a"), (0, 1, "b, \"c\""), (1, 0, "1"), (1, 1, "'=2+2"), (1, 2, "x\ny")];
        assert_eq!(got, want.map(|(r, c, s)| (r, c, s.to_string())));
        assert_eq!(read("a;b\n1,5;2").len(), 4);
    }
}
