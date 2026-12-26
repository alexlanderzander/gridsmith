//! Reads .xlsx and .xlsm files.
//!
//! Safety rules: nothing from the file is executed, fetched or written to disk. Only known
//! parts are read, with limits on their size. Anything skipped is listed in the report.

use crate::styles::{read_styles, read_theme};
use crate::xml::*;
use gridsmith_engine::addr::*;
use gridsmith_engine::book::Name;
use gridsmith_engine::lexer::shift_relative;
use gridsmith_engine::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::sync::Arc;

const MAX_FILE: usize = 200 << 20;
const MAX_PART: u64 = 512 << 20;
const MAX_TOTAL: u64 = 1 << 30;
const MAX_CELLS: usize = 5_000_000;
/// How many individual cells the report names per category.
const MAX_LISTED: usize = 200;

#[derive(Serialize, Debug, Clone)]
pub struct CellNote {
    pub sheet: String,
    pub cell: String,
    pub note: String,
}

/// What happened during an import, for showing to the user.
#[derive(Serialize, Debug, Default, Clone)]
pub struct Report {
    pub sheets: usize,
    pub cells: usize,
    pub formulas: usize,
    /// Things in the file that were left out.
    pub dropped: Vec<String>,
    /// Formulas that can't be calculated here and show Excel's last result.
    pub kept: Vec<CellNote>,
    pub kept_total: usize,
    /// Formulas whose result differs from the one saved by Excel.
    pub different: Vec<CellNote>,
    pub different_total: usize,
}

struct Package<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    names: HashMap<String, usize>,
    left: u64,
}

impl Package<'_> {
    /// Reads a part as text. Missing parts are None.
    fn part(&mut self, path: &str) -> Result<Option<String>, String> {
        let Some(&i) = self.names.get(&path.to_lowercase()) else { return Ok(None) };
        let limit = MAX_PART.min(self.left);
        let f = self.zip.by_index(i).map_err(|_| "This file is damaged and can't be opened.")?;
        // The size in the header can lie, so count what actually comes out.
        let mut buf = Vec::new();
        f.take(limit + 1).read_to_end(&mut buf).map_err(|_| "This file is damaged and can't be opened.")?;
        if buf.len() as u64 > limit {
            return Err("This file expands to an unusually large size, so it wasn't opened.".into());
        }
        self.left -= buf.len() as u64;
        String::from_utf8(buf).map(Some).map_err(|_| "This file uses a text encoding that isn't supported.".into())
    }

    /// Relationships of a part: id → (type, path inside the package). External targets are ignored.
    fn rels(&mut self, path: &str) -> Result<HashMap<String, (String, String)>, String> {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        let rels = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let mut out = HashMap::new();
        let Some(xml) = self.part(&rels)? else { return Ok(out) };
        let mut x = Xml::new(&xml);
        loop {
            match x.next()? {
                Ev::Open { tag, .. } if name(&tag) == "Relationship" => {
                    if attr(&tag, "TargetMode").as_deref() == Some("External") {
                        continue;
                    }
                    let (Some(id), Some(kind), Some(target)) =
                        (attr(&tag, "Id"), attr(&tag, "Type"), attr(&tag, "Target"))
                    else {
                        continue;
                    };
                    let kind = kind.rsplit('/').next().unwrap_or("").to_string();
                    out.insert(id, (kind, resolve(dir, &target)));
                }
                Ev::End => return Ok(out),
                _ => {}
            }
        }
    }
}

fn resolve(dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in target.split('/') {
        match p {
            ".." => drop(parts.pop()),
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

struct SheetInfo {
    name: String,
    path: String,
    hidden: bool,
}

pub fn import(bytes: &[u8], utc_offset: i32) -> Result<(Book, Report), String> {
    if bytes.len() > MAX_FILE {
        return Err("This file is larger than 200 MB, which is more than this version can open.".into());
    }
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err("This is either a password-protected workbook or an old .xls file. Open it in Excel, \
                    save it as .xlsx without a password, and try again."
            .into());
    }
    let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "This doesn't look like an Excel file.")?;
    if zip.len() > 20_000 {
        return Err("This file has an unusually large number of parts, so it wasn't opened.".into());
    }
    let mut names = HashMap::new();
    for i in 0..zip.len() {
        if let Some(Ok(n)) = zip.name_for_index(i) {
            names.entry(n.trim_start_matches('/').to_lowercase()).or_insert(i);
        }
    }
    let mut pkg = Package { zip, names, left: MAX_TOTAL };
    let mut report = Report::default();

    let main = pkg.rels("")?.into_values().find(|(k, _)| k == "officeDocument").map(|r| r.1);
    let main = main.unwrap_or("xl/workbook.xml".into());
    if main.to_lowercase().ends_with(".bin") {
        return Err("This is a binary workbook (.xlsb). Save it as .xlsx in Excel and try again.".into());
    }
    let xml = pkg.part(&main)?.ok_or("This doesn't look like an Excel workbook.")?;
    let rels = pkg.rels(&main)?;
    let (infos, defined, date1904) = read_workbook(&xml, &rels)?;
    if infos.is_empty() {
        return Err("This workbook has no worksheets that can be opened.".into());
    }
    let by_kind = |k: &str| rels.values().find(|(kind, _)| kind == k).map(|r| r.1.clone());

    let mut styles = Styles::default();
    let theme = match by_kind("theme") {
        Some(p) => read_theme(&pkg.part(&p)?.unwrap_or_default())?,
        None => read_theme("")?,
    };
    let style_map = match by_kind("styles") {
        Some(p) => read_styles(&pkg.part(&p)?.unwrap_or_default(), &theme, &mut styles)?,
        None => Vec::new(),
    };
    let strings = match by_kind("sharedStrings") {
        Some(p) => read_strings(&pkg.part(&p)?.unwrap_or_default())?,
        None => Vec::new(),
    };

    let mut found = Features::default();
    let mut sheets = Vec::new();
    let mut total = 0;
    for (i, info) in infos.iter().enumerate() {
        let xml = pkg.part(&info.path)?.ok_or("A worksheet is missing from this file.")?;
        let mut sheet = Sheet::new(i as u32 + 1, info.name.clone());
        let mut rd = SheetReader {
            styles: &styles,
            style_map: &style_map,
            strings: &strings,
            date1904,
            found: &mut found,
            total: &mut total,
        };
        rd.read(&xml, &mut sheet)?;
        for (kind, _) in pkg.rels(&info.path)?.into_values() {
            found.relation(&kind);
        }
        if info.hidden {
            found.add("Hidden sheets are shown");
        }
        sheets.push(Arc::new(sheet));
    }
    for n in pkg.names.keys() {
        found.part(n);
    }
    if date1904 {
        found.add("The workbook uses the 1904 date system. Dates were converted, but check formulas that calculate with fixed dates");
    }

    let mut names = BTreeMap::new();
    for (name, text) in defined {
        names.entry(name.to_uppercase()).or_insert_with(|| Name::new(name, clean_formula(&text)));
    }
    let state = State { sheets, names: Arc::new(names) };
    let before = state.clone();
    let book = Book::load(state, styles, utc_offset);
    compare(&before, &book, &mut report);
    report.sheets = infos.len();
    report.cells = total;
    report.dropped = found.0.into_iter().collect();
    Ok((book, report))
}

type Defined = Vec<(String, String)>;

fn read_workbook(xml: &str, rels: &HashMap<String, (String, String)>) -> Result<(Vec<SheetInfo>, Defined, bool), String> {
    let (mut sheets, mut names, mut date1904) = (Vec::<SheetInfo>::new(), Vec::new(), false);
    let mut current: Option<(String, String)> = None;
    let mut x = Xml::new(xml);
    loop {
        match x.next()? {
            Ev::Open { tag, empty } => match name(&tag).as_str() {
                "workbookPr" => date1904 = flag(&tag, "date1904", false),
                "sheet" => {
                    // r:id shares its local name with nothing else here.
                    let target = attr(&tag, "id").and_then(|id| rels.get(&id));
                    // Chart sheets and macro sheets have other types and are skipped.
                    if let Some((_, path)) = target.filter(|(k, _)| k == "worksheet") {
                        let raw = attr(&tag, "name").unwrap_or_default();
                        let taken = |n: &str| sheets.iter().any(|s| s.name.to_lowercase() == n.to_lowercase());
                        let mut name = raw.clone();
                        let mut k = 2;
                        while name.trim().is_empty() || taken(&name) {
                            name = format!("Sheet {k}");
                            k += 1;
                        }
                        let hidden = attr(&tag, "state").is_some_and(|s| s != "visible");
                        sheets.push(SheetInfo { name, path: path.clone(), hidden });
                    }
                }
                "definedName" if !empty => {
                    let n = attr(&tag, "name").unwrap_or_default();
                    // Built-in names hold print areas and filters.
                    current = (!n.starts_with("_xlnm") && !n.is_empty()).then(|| (n, String::new()));
                }
                _ => {}
            },
            Ev::Text(t) => {
                if let Some((_, text)) = &mut current {
                    text.push_str(&t);
                }
            }
            Ev::Close(n) if n == "definedName" => names.extend(current.take()),
            Ev::End => return Ok((sheets, names, date1904)),
            _ => {}
        }
    }
}

fn read_strings(xml: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let (mut cur, mut in_text, mut phonetic) = (String::new(), false, false);
    let mut x = Xml::new(xml);
    loop {
        match x.next()? {
            Ev::Open { tag, empty } => match name(&tag).as_str() {
                "si" => {
                    cur.clear();
                    if empty {
                        out.push(String::new());
                    }
                }
                "t" => in_text = !empty && !phonetic,
                "rPh" => phonetic = !empty,
                _ => {}
            },
            Ev::Text(t) if in_text => cur.push_str(&t),
            Ev::Close(n) => match n.as_str() {
                "si" => out.push(unescape(&cur)),
                "t" => in_text = false,
                "rPh" => phonetic = false,
                _ => {}
            },
            Ev::End => return Ok(out),
            _ => {}
        }
    }
}

/// Excel marks newer functions with prefixes that people never see.
fn clean_formula(f: &str) -> String {
    let f = f.trim().trim_start_matches('=');
    if f.contains("_xl") {
        f.replace("_xlfn.", "").replace("_xlws.", "").replace("_xlpm.", "")
    } else {
        f.to_string()
    }
}

#[derive(Default)]
struct Features(std::collections::BTreeSet<String>);

impl Features {
    fn add(&mut self, s: &str) {
        self.0.insert(s.to_string());
    }
    fn relation(&mut self, kind: &str) {
        self.add(match kind {
            "comments" | "threadedComment" => "Comments and notes",
            "pivotTable" => "Pivot tables (their current values are kept as plain cells)",
            "table" => "Table features such as banding and structured names (the data is kept)",
            "oleObject" | "package" | "control" => "Embedded objects and controls",
            _ => return,
        });
    }
    fn part(&mut self, path: &str) {
        let p = path.trim_start_matches("xl/");
        self.add(if p.ends_with("vbaproject.bin") || p.starts_with("macrosheets/") {
            "Macros (removed; they never run)"
        } else if p.starts_with("externallinks/") {
            "Links to other workbooks (their last values are kept)"
        } else if p.starts_with("charts/") || p.starts_with("chartsheets/") {
            "Charts"
        } else if p.starts_with("media/") {
            "Pictures"
        } else if p.starts_with("connections") || p.starts_with("querytables/") {
            "Data connections (removed; they never run)"
        } else if p.starts_with("slicers/") {
            "Slicers"
        } else {
            return;
        });
    }
    fn element(&mut self, n: &str) {
        self.add(match n {
            "conditionalFormatting" => "Conditional formatting",
            "dataValidation" => "Data validation rules and dropdown lists",
            "sheetProtection" => "Sheet protection",
            "autoFilter" => "Filters",
            "hyperlink" => "Clickable links (the text is kept)",
            _ => return,
        });
    }
}

struct SheetReader<'a> {
    styles: &'a Styles,
    style_map: &'a [u32],
    strings: &'a [String],
    date1904: bool,
    found: &'a mut Features,
    total: &'a mut usize,
}

#[derive(Default)]
struct RawCell {
    row: u32,
    col: u32,
    style: u32,
    kind: String,
    value: Option<String>,
    inline: String,
    formula: Option<String>,
    shared: Option<u32>,
    /// The formula fills more cells than its own.
    spills: bool,
    data_table: bool,
}

impl SheetReader<'_> {
    fn style(&self, i: Option<usize>) -> u32 {
        i.and_then(|i| self.style_map.get(i)).copied().unwrap_or(0)
    }

    fn read(&mut self, xml: &str, sheet: &mut Sheet) -> Result<(), String> {
        let mut x = Xml::new(xml);
        let mut cells = Vec::new();
        let mut shared: HashMap<u32, (u32, u32, String)> = HashMap::new();
        let (mut next_row, mut row, mut next_col) = (0u32, 0u32, 0u32);
        let mut cur: Option<RawCell> = None;
        let mut target = "";
        loop {
            match x.next()? {
                Ev::Open { tag, empty } => match name(&tag).as_str() {
                    "row" => {
                        row = attr(&tag, "r").and_then(|r| parse_row(&r)).unwrap_or(next_row);
                        if row >= MAX_ROWS {
                            return Err("A worksheet in this file has too many rows.".into());
                        }
                        (next_row, next_col) = (row + 1, 0);
                        if flag(&tag, "hidden", false) {
                            sheet.row_heights.insert(row, 0.0);
                        } else if let Some(h) = attr_num::<f64>(&tag, "ht").filter(|h| h.is_finite()) {
                            let px = (h * 4.0 / 3.0).round().clamp(0.0, 546.0);
                            if px != 20.0 {
                                sheet.row_heights.insert(row, px);
                            }
                        }
                        if flag(&tag, "customFormat", false) {
                            let s = self.style(attr_num(&tag, "s"));
                            if s != 0 {
                                sheet.row_styles.insert(row, s);
                            }
                        }
                    }
                    "c" => {
                        let (r, c) = attr(&tag, "r").and_then(|a| parse_cell(&a)).unwrap_or((row, next_col));
                        if c >= MAX_COLS {
                            return Err("A worksheet in this file has too many columns.".into());
                        }
                        next_col = c + 1;
                        let cell = RawCell {
                            row: r,
                            col: c,
                            style: self.style(attr_num(&tag, "s")),
                            kind: attr(&tag, "t").unwrap_or_default(),
                            ..Default::default()
                        };
                        if empty {
                            self.finish(cell, &mut cells, &mut shared)?;
                        } else {
                            cur = Some(cell);
                        }
                    }
                    "v" if !empty => target = "v",
                    "t" if !empty => target = "t",
                    "f" => {
                        if let Some(c) = &mut cur {
                            match attr(&tag, "t").as_deref() {
                                Some("shared") => c.shared = attr_num(&tag, "si"),
                                Some("array") => {
                                    let area = attr(&tag, "ref").and_then(|r| parse_range(&r));
                                    c.spills = area.is_some_and(|r| !r.is_cell());
                                }
                                Some("dataTable") => c.data_table = true,
                                _ => {}
                            }
                            if !c.data_table {
                                c.formula = Some(String::new());
                            }
                        }
                        if !empty {
                            target = "f";
                        }
                    }
                    "col" => {
                        let (Some(a), Some(b)) = (attr_num::<u32>(&tag, "min"), attr_num::<u32>(&tag, "max")) else {
                            continue;
                        };
                        let width = if flag(&tag, "hidden", false) {
                            Some(0.0)
                        } else {
                            attr_num::<f64>(&tag, "width").filter(|w| w.is_finite()).map(|w| (w * 7.0).round().clamp(0.0, 1800.0))
                        };
                        let style = self.style(attr_num(&tag, "style"));
                        for c in a.max(1) - 1..b.min(MAX_COLS) {
                            if let Some(w) = width {
                                sheet.col_widths.insert(c, w);
                            }
                            if style != 0 {
                                sheet.col_styles.insert(c, style);
                            }
                        }
                    }
                    "mergeCell" => {
                        let r = attr(&tag, "ref").and_then(|r| parse_range(&r));
                        // Overlapping merges are invalid; the first one wins.
                        if let Some(r) = r.filter(|r| !r.is_cell() && sheet.merges.len() < 50_000) {
                            if !sheet.merges.iter().any(|m| m.intersects(&r)) {
                                sheet.merges.push(r);
                            }
                        }
                    }
                    "pane" => {
                        if attr(&tag, "state").is_some_and(|s| s.starts_with("frozen")) {
                            let n = |k| attr_num::<f64>(&tag, k).unwrap_or(0.0).clamp(0.0, 1000.0) as u32;
                            sheet.freeze_rows = n("ySplit");
                            sheet.freeze_cols = n("xSplit").min(200);
                        }
                    }
                    other => self.found.element(other),
                },
                Ev::Text(t) => {
                    if let Some(c) = &mut cur {
                        match target {
                            "v" => c.value.get_or_insert_with(String::new).push_str(&t),
                            "t" => c.inline.push_str(&t),
                            "f" => c.formula.get_or_insert_with(String::new).push_str(&t),
                            _ => {}
                        }
                    }
                }
                Ev::Close(n) => match n.as_str() {
                    "c" => {
                        if let Some(c) = cur.take() {
                            self.finish(c, &mut cells, &mut shared)?;
                        }
                    }
                    "v" | "t" | "f" => target = "",
                    _ => {}
                },
                Ev::End => break,
            }
        }
        sheet.rebuild(cells);
        Ok(())
    }

    fn finish(
        &mut self,
        c: RawCell,
        cells: &mut Vec<(u32, u32, Cell)>,
        shared: &mut HashMap<u32, (u32, u32, String)>,
    ) -> Result<(), String> {
        let text = c.value.as_deref().unwrap_or("");
        let mut value = match c.kind.as_str() {
            "s" => text.trim().parse::<usize>().ok().and_then(|i| self.strings.get(i)).map_or(Value::Empty, |s| Value::text(s.clone())),
            "str" => Value::Text(unescape(text)),
            "inlineStr" => Value::Text(unescape(&c.inline)),
            "b" => Value::Bool(text.trim() == "1"),
            "e" => Value::Error(ErrorKind::parse(text.trim()).unwrap_or(ErrorKind::Value)),
            "d" => input::parse_numeric(text).map_or(Value::text(text), |n| Value::Number(n.0)),
            _ => text.trim().parse::<f64>().map_or(Value::Empty, Value::num),
        };
        if let (true, Value::Number(n)) = (self.date1904, &value) {
            if format::is_date_format(&self.styles.get(c.style).num_fmt) {
                value = Value::Number(n + 1462.0);
            }
        }
        let formula = match (c.formula, c.shared) {
            (Some(f), Some(id)) if !f.trim().is_empty() => {
                let f = clean_formula(&f);
                shared.insert(id, (c.row, c.col, f.clone()));
                Some(f)
            }
            // Later cells of a shared formula only name the group they belong to.
            (_, Some(id)) => shared
                .get(&id)
                .map(|(r, col, f)| shift_relative(f, c.row as i64 - *r as i64, c.col as i64 - *col as i64)),
            (Some(f), None) if !f.trim().is_empty() => Some(clean_formula(&f)),
            _ => None,
        };
        // Constant errors can only be saved as a formula such as =#N/A.
        let formula = formula.filter(|f| ErrorKind::parse(f).is_none());
        let cell = match formula {
            Some(f) => {
                let mut cell = Cell::imported(f, value, c.style);
                // Results spread over several cells were saved as values; keep them all in step.
                cell.kept |= c.spills;
                cell
            }
            None => Cell::constant(value, c.style),
        };
        if cell.content != Content::Empty {
            *self.total += 1;
            if *self.total > MAX_CELLS {
                return Err("This workbook has more than 5 million filled cells, which is more than this version can open.".into());
            }
        }
        if cell.content != Content::Empty || cell.style != 0 {
            cells.push((c.row, c.col, cell));
        }
        Ok(())
    }
}

/// Checks our results against the ones Excel saved in the file.
fn compare(before: &State, book: &Book, report: &mut Report) {
    for (old, new) in before.sheets.iter().zip(&book.state.sheets) {
        for (r, c, was) in old.iter() {
            let Content::Formula(f) = &was.content else { continue };
            report.formulas += 1;
            let note = |note: String| CellNote { sheet: old.name.clone(), cell: cell_name(r, c), note };
            if was.kept {
                report.kept_total += 1;
                if report.kept.len() < MAX_LISTED {
                    let why = match (&f.expr, &f.unsupported) {
                        _ if ["LAMBDA(", "LET("].iter().any(|n| f.text.contains(n)) => "LAMBDA and LET aren't supported yet".into(),
                        // Excel accepted this formula, so talk about what is missing here rather than a typing mistake.
                        (Err(e), _) if e.contains("support") => format!("{}{}", e[..1].to_uppercase(), &e[1..]),
                        (Err(_), _) => "This kind of formula isn't supported yet".into(),
                        (_, Some(n)) => format!("{n} isn't supported yet"),
                        _ => "Its result covers several cells".into(),
                    };
                    report.kept.push(note(why));
                }
                continue;
            }
            // Some programs don't save results at all; then there is nothing to compare.
            if was.value == Value::Empty || is_volatile(f) {
                continue;
            }
            let now = new.value(r, c).cloned().unwrap_or_default();
            if !close(&was.value, &now) {
                report.different_total += 1;
                if report.different.len() < MAX_LISTED {
                    let show = |v: &Value| v.as_text().unwrap_or_else(|e| e.as_str().into());
                    report.different.push(note(format!("Excel: {}, here: {}", show(&was.value), show(&now))));
                }
            }
        }
    }
}

fn is_volatile(f: &Formula) -> bool {
    let mut v = false;
    if let Ok(e) = &f.expr {
        e.walk(&mut |e| {
            if let parser::Expr::Call(n, _) = e {
                v |= eval::is_volatile(n);
            }
        });
    }
    v
}

fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x - y).abs() <= x.abs().max(y.abs()) * 1e-9 + 1e-12,
        _ => a == b,
    }
}
