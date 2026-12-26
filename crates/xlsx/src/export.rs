//! Writes .xlsx files. The result never contains macros, links or connections.

use gridsmith_engine::addr::cell_name;
use gridsmith_engine::parser::Expr;
use gridsmith_engine::lexer::RefKind;
use gridsmith_engine::*;
use rust_xlsxwriter as x;

/// Functions that reach outside the workbook. They are written as plain results instead.
const UNSAFE: &[&str] = &[
    "WEBSERVICE", "FILTERXML", "ENCODEURL", "HYPERLINK", "IMAGE", "RTD", "CALL", "REGISTER", "REGISTER.ID", "EXEC",
    "DDE", "DDEAUTO", "SQL.REQUEST", "IMPORTDATA", "IMPORTXML", "CUBEVALUE", "CUBESET", "CUBEMEMBER", "STOCKHISTORY",
    "PY", "EVALUATE", "RUN", "OPEN", "COPILOT",
];

/// Whether a formula is fine to hand to Excel. Checked on the text, since we may not be able to parse it.
fn is_safe(f: &str) -> bool {
    let mut outside = String::new();
    let mut quoted = false;
    for c in f.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted {
            outside.push(c.to_ascii_uppercase());
        }
    }
    // [ marks other workbooks, | marks DDE commands such as cmd|'/c calc'!A1.
    if outside.contains(['[', '|']) {
        return false;
    }
    let words = outside.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '_'));
    !words.into_iter().any(|w| UNSAFE.contains(&w.trim_start_matches("_XLFN.").trim_start_matches("_XLWS.")))
}

/// True if part of the formula works through a whole range at once, like SUM(IF(A1:A9>1,…)).
/// Older-style formulas would only look at one row, so these are written as array formulas.
fn needs_array(e: &Expr) -> bool {
    fn many(e: &Expr) -> bool {
        match e {
            Expr::Ref(r) => r.kind != RefKind::Cell,
            Expr::Array(..) => true,
            Expr::Neg(a) | Expr::Pos(a) | Expr::Percent(a) => many(a),
            Expr::Bin(_, a, b) => many(a) || many(b),
            Expr::Call(n, args) => (n == "IF" || eval_by_cell(n)) && args.iter().any(many),
            _ => false,
        }
    }
    fn eval_by_cell(n: &str) -> bool {
        gridsmith_engine::eval::is_cellwise(n)
    }
    let mut found = false;
    e.walk(&mut |e| {
        found |= match e {
            Expr::Neg(_) | Expr::Percent(_) | Expr::Bin(..) => many(e),
            Expr::Call(n, args) => {
                (eval_by_cell(n) && args.iter().any(many)) || (n == "IF" && args.first().is_some_and(many))
            }
            _ => false,
        }
    });
    found
}

fn color(c: &str) -> x::Color {
    x::Color::RGB(u32::from_str_radix(c.trim_start_matches('#'), 16).unwrap_or(0) & 0xFFFFFF)
}

fn format(s: &Style) -> x::Format {
    let mut f = x::Format::new().set_font_name(&s.font).set_font_size(s.size).set_num_format(&s.num_fmt);
    if s.bold {
        f = f.set_bold();
    }
    if s.italic {
        f = f.set_italic();
    }
    if s.underline {
        f = f.set_underline(x::FormatUnderline::Single);
    }
    if s.strike {
        f = f.set_font_strikethrough();
    }
    if s.wrap {
        f = f.set_text_wrap();
    }
    if let Some(c) = &s.color {
        f = f.set_font_color(color(c));
    }
    if let Some(c) = &s.fill {
        f = f.set_background_color(color(c));
    }
    match s.align.as_deref() {
        Some("left") => f = f.set_align(x::FormatAlign::Left),
        Some("center") => f = f.set_align(x::FormatAlign::Center),
        Some("right") => f = f.set_align(x::FormatAlign::Right),
        _ => {}
    }
    match s.valign.as_deref() {
        Some("top") => f = f.set_align(x::FormatAlign::Top),
        Some("middle") => f = f.set_align(x::FormatAlign::VerticalCenter),
        _ => {}
    }
    let line = |b: &Border| match b.style.as_str() {
        "medium" => x::FormatBorder::Medium,
        "thick" => x::FormatBorder::Thick,
        "double" => x::FormatBorder::Double,
        "dashed" => x::FormatBorder::Dashed,
        "dotted" => x::FormatBorder::Dotted,
        _ => x::FormatBorder::Thin,
    };
    if let Some(b) = &s.borders.top {
        f = f.set_border_top(line(b)).set_border_top_color(color(&b.color));
    }
    if let Some(b) = &s.borders.bottom {
        f = f.set_border_bottom(line(b)).set_border_bottom_color(color(&b.color));
    }
    if let Some(b) = &s.borders.left {
        f = f.set_border_left(line(b)).set_border_left_color(color(&b.color));
    }
    if let Some(b) = &s.borders.right {
        f = f.set_border_right(line(b)).set_border_right_color(color(&b.color));
    }
    f
}

/// Returns the file's bytes and a list of cells whose formula was replaced by its result for safety.
pub fn export(book: &Book) -> Result<(Vec<u8>, Vec<String>), String> {
    write(book).map_err(|e| format!("The Excel file couldn't be created: {e}"))
}

fn write(book: &Book) -> Result<(Vec<u8>, Vec<String>), x::XlsxError> {
    let mut wb = x::Workbook::new();
    let formats: Vec<x::Format> = book.styles.all().iter().map(format).collect();
    let fmt = |i: u32| formats.get(i as usize).unwrap_or(&formats[0]);
    let mut replaced = Vec::new();
    for s in &book.state.sheets {
        let ws = wb.add_worksheet();
        ws.set_name(&s.name)?;
        // Formulas that return empty text would otherwise be saved with the result 0.
        ws.set_formula_result_default("");
        for (c, st) in &s.col_styles {
            ws.set_column_format(*c as u16, fmt(*st))?;
        }
        for (c, w) in &s.col_widths {
            ws.set_column_width_pixels(*c as u16, *w as u32)?;
        }
        for (r, st) in &s.row_styles {
            ws.set_row_format(*r, fmt(*st))?;
        }
        for (r, h) in &s.row_heights {
            ws.set_row_height_pixels(*r, *h as u32)?;
        }
        if s.freeze_rows + s.freeze_cols > 0 {
            ws.set_freeze_panes(s.freeze_rows, s.freeze_cols as u16)?;
        }
        // Merging writes blanks over the area, so it has to come before the cells.
        for m in &s.merges {
            ws.merge_range(m.r0, m.c0 as u16, m.r1, m.c1 as u16, "", fmt(s.style_at(m.r0, m.c0)))?;
        }
        for (r, c, cell) in s.iter() {
            let (f, col) = (fmt(cell.style), c as u16);
            if let Content::Formula(formula) = &cell.content {
                if is_safe(&formula.text) {
                    // Files always hold neutral numbers, whatever the regional settings.
                    let result = match &cell.value {
                        Value::Number(n) => value::number_to_text(*n),
                        v => v.as_text().unwrap_or_else(|e| e.as_str().into()),
                    };
                    let out = x::Formula::new(format!("={}", formula.text)).set_result(result);
                    if formula.expr.as_ref().is_ok_and(needs_array) {
                        ws.write_dynamic_formula_with_format(r, col, out, f)?;
                    } else {
                        ws.write_formula_with_format(r, col, out, f)?;
                    }
                    continue;
                }
                replaced.push(format!("{}!{}", s.name, cell_name(r, c)));
            }
            match &cell.value {
                Value::Empty => ws.write_blank(r, col, f)?,
                Value::Number(n) => ws.write_number_with_format(r, col, *n, f)?,
                Value::Text(t) => ws.write_string_with_format(r, col, t.as_str(), f)?,
                Value::Bool(b) => ws.write_boolean_with_format(r, col, *b, f)?,
                Value::Error(e) => {
                    // Excel has no #CIRC! error.
                    let e = if *e == ErrorKind::Circ { ErrorKind::Num } else { *e };
                    let text = e.as_str();
                    ws.write_formula_with_format(r, col, x::Formula::new(format!("={text}")).set_result(text), f)?
                }
            };
        }
    }
    for n in book.state.names.values() {
        if is_safe(&n.text) {
            // A name Excel won't accept is skipped rather than failing the whole export.
            let _ = wb.define_name(n.name.as_str(), &format!("={}", n.text));
        }
    }
    Ok((wb.save_to_buffer()?, replaced))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_formulas_are_recognised() {
        for f in ["cmd|'/c calc'!A1", "[1]Sheet1!A1", "WEBSERVICE(\"http://x\")", "_xlfn.webservice(A1)", "1+HYPERLINK(A1)"] {
            assert!(!is_safe(f), "{f}");
        }
        for f in ["OFFSET(A1,1,1)", "\"a|b[c]\"&A1", "SUM(A1:A3)", "A1&\"WEBSERVICE\""] {
            assert!(is_safe(f), "{f}");
        }
    }

    #[test]
    fn array_formulas_are_recognised() {
        let n = |f: &str| needs_array(&parser::parse(f).unwrap());
        assert!(n("SUM(IF(A1:A3>1,A1:A3))"));
        assert!(n("SUM(LEN(A1:A3))"));
        assert!(!n("SUM(A1:A3)*2"));
        assert!(!n("VLOOKUP(A1,B:C,2,FALSE)&\"x\""));
    }
}
