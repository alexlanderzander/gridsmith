//! The open workbook together with the file it is saved in.

use crate::files;
use gridsmith_engine::{addr, Book, Op, Range, State, Style, Styles};
use gridsmith_store::Store;
use gridsmith_xlsx::Report;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

type Res<T> = Result<T, String>;

pub struct Doc {
    pub book: Book,
    pub store: Store,
    pub name: String,
    pub draft: bool,
    pub report: Option<Report>,
    /// The Excel or CSV file this was copied from. It is never written to.
    source: Option<PathBuf>,
    edited: bool,
}

#[derive(Serialize)]
pub struct SheetInfo {
    id: u32,
    name: String,
    col_widths: BTreeMap<u32, f64>,
    row_heights: BTreeMap<u32, f64>,
    col_styles: BTreeMap<u32, u32>,
    row_styles: BTreeMap<u32, u32>,
    merges: Vec<Range>,
    freeze_rows: u32,
    freeze_cols: u32,
}

/// What the interface needs to know after a change.
#[derive(Serialize)]
pub struct Update {
    /// Present only if sheet names, sizes, merges and so on changed.
    sheets: Option<Vec<SheetInfo>>,
    /// Styles added since the count the interface already had.
    styles: Vec<Style>,
    /// (sheet id, rows, columns) in use
    used: Vec<(u32, u32, u32)>,
    can_undo: bool,
    can_redo: bool,
}

fn infos(st: &State) -> Vec<SheetInfo> {
    st.sheets
        .iter()
        .map(|s| SheetInfo {
            id: s.id,
            name: s.name.clone(),
            col_widths: s.col_widths.clone(),
            row_heights: s.row_heights.clone(),
            col_styles: s.col_styles.clone(),
            row_styles: s.row_styles.clone(),
            merges: s.merges.clone(),
            freeze_rows: s.freeze_rows,
            freeze_cols: s.freeze_cols,
        })
        .collect()
}

fn layout_changed(a: &State, b: &State) -> bool {
    a.sheets.len() != b.sheets.len()
        || a.sheets.iter().zip(&b.sheets).any(|(a, b)| {
            !std::sync::Arc::ptr_eq(a, b)
                && ((a.id, &a.name, a.freeze_rows, a.freeze_cols) != (b.id, &b.name, b.freeze_rows, b.freeze_cols)
                    || a.merges != b.merges
                    || a.col_widths != b.col_widths
                    || a.row_heights != b.row_heights
                    || a.col_styles != b.col_styles
                    || a.row_styles != b.row_styles)
        })
}

impl Doc {
    pub fn blank(app: &AppHandle, offset: i32) -> Res<Doc> {
        let mut book = Book::new();
        book.utc_offset = offset;
        Self::draft(app, book, files::next_name(app), "Created the workbook", None, None)
    }

    fn draft(app: &AppHandle, book: Book, name: String, summary: &str, report: Option<Report>, source: Option<PathBuf>) -> Res<Doc> {
        let path = files::new_draft(app, &name)?;
        let store = Store::create(&path, &book, &files::author(), summary)?;
        // A copy nobody edits is thrown away on closing; the original file is still there.
        Ok(Doc { book, store, name, draft: true, report, source, edited: false })
    }

    pub fn open(app: &AppHandle, path: &Path, offset: i32) -> Res<Doc> {
        let ext = path.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
        let stem = path.file_stem().map_or("Workbook".into(), |s| s.to_string_lossy().into_owned());
        let file = files::file_name(path);
        match ext.as_str() {
            "gridsmith" => {
                let (store, book) = Store::open(path, &files::author(), offset)?;
                let draft = files::is_draft(app, path);
                let name = if draft { files::draft_name(path) } else { stem };
                Ok(Doc { book, store, name, draft, report: None, source: None, edited: draft })
            }
            "xlsx" | "xlsm" | "xltx" | "xltm" => {
                let bytes = read(path)?;
                let (book, report) = gridsmith_xlsx::import(&bytes, offset)?;
                Self::draft(app, book, stem, &format!("Copied from {file}"), Some(report), Some(path.into()))
            }
            "csv" | "tsv" | "txt" => {
                let bytes = read(path)?;
                let text = match String::from_utf8(bytes) {
                    Ok(t) => t,
                    // Older programs save text files as Latin-1, where bytes match Unicode directly.
                    Err(e) => e.into_bytes().into_iter().map(char::from).collect(),
                };
                let mut book = Book::new();
                book.utc_offset = offset;
                let cells = gridsmith_xlsx::csv::read(&text);
                if cells.iter().any(|(r, c, _)| *r >= addr::MAX_ROWS || *c >= addr::MAX_COLS) {
                    return Err("This file has more rows or columns than a sheet can hold.".into());
                }
                book.apply(&Op::SetCells { sheet: 1, cells })?;
                fit_columns(&mut book)?;
                book.forget_history();
                Self::draft(app, book, stem, &format!("Copied from {file}"), None, Some(path.into()))
            }
            "xls" => Err("Old .xls files can't be opened. Save it as .xlsx in Excel and try again.".into()),
            "xlsb" => Err("Binary .xlsb files can't be opened. Save it as .xlsx in Excel and try again.".into()),
            _ => Err("This type of file can't be opened.".into()),
        }
    }

    pub fn source_name(&self) -> Option<String> {
        self.source.as_deref().map(files::file_name)
    }

    /// Where save dialogs should start.
    pub fn folder(&self) -> Option<PathBuf> {
        let p = if self.draft { self.source.as_deref()? } else { self.store.path() };
        p.parent().map(Path::to_path_buf)
    }

    /// Lets go of the file, removing drafts nobody typed anything into.
    pub fn close(self) {
        let path = self.store.path().to_path_buf();
        let unused = self.draft && !self.edited;
        drop(self);
        if unused {
            let _ = gridsmith_store::delete(&path);
        }
    }

    fn update(&self, before: &State, styles: usize) -> Update {
        Update {
            sheets: layout_changed(before, &self.book.state).then(|| infos(&self.book.state)),
            styles: self.book.styles.all().iter().skip(styles).cloned().collect(),
            used: self.book.state.sheets.iter().map(|s| (s.id, s.used().0, s.used().1)).collect(),
            can_undo: self.book.can_undo(),
            can_redo: self.book.can_redo(),
        }
    }

    pub fn full(&self) -> Update {
        self.update(&State::default(), 0)
    }

    pub fn apply(&mut self, op: &Op, styles: usize) -> Res<Update> {
        let before = self.book.apply(op)?;
        let summary = describe(op, &before, &self.book);
        if let Err(e) = self.store.save(&before, &self.book, &summary, Some(op)) {
            // Never show an edit that isn't safely on disk.
            self.book.take_back();
            return Err(e);
        }
        self.edited = true;
        Ok(self.update(&before, styles))
    }

    pub fn step(&mut self, forward: bool, styles: usize) -> Res<Option<Update>> {
        let before = if forward { self.book.redo() } else { self.book.undo() };
        let Some(before) = before else { return Ok(None) };
        let saved = self.store.save(&before, &self.book, if forward { "Redo" } else { "Undo" }, None);
        if let Err(e) = saved {
            if forward {
                self.book.undo();
            } else {
                self.book.redo();
            }
            return Err(e);
        }
        Ok(Some(self.update(&before, styles)))
    }

    pub fn checkpoint(&mut self, label: &str) -> Res<()> {
        if self.store.changed_since_version()? {
            self.store.add_version(&self.book, label)?;
        }
        Ok(())
    }

    pub fn restore(&mut self, id: i64) -> Res<Update> {
        self.checkpoint("Before restoring an older version")?;
        let mut styles: Styles = std::mem::take(&mut self.book.styles);
        let state = self.store.version(id, &mut styles);
        self.book.styles = styles;
        let before = self.book.replace(state?);
        if let Err(e) = self.store.save(&before, &self.book, "Restored an older version", None) {
            self.book.take_back();
            return Err(e);
        }
        self.edited = true;
        Ok(self.full())
    }

    pub fn save_as(&mut self, path: &Path) -> Res<()> {
        self.not_source(path)?;
        let old = self.store.path().to_path_buf();
        self.store.save_as(path)?;
        if self.draft && old != self.store.path() {
            let _ = gridsmith_store::delete(&old);
        }
        self.name = path.file_stem().map_or("Workbook".into(), |s| s.to_string_lossy().into_owned());
        self.draft = false;
        Ok(())
    }

    /// The original may hold things we couldn't carry over, so it is never replaced.
    fn not_source(&self, path: &Path) -> Res<()> {
        if self.source.as_deref().is_some_and(|s| files::same(s, path)) {
            return Err("That's the original file this copy was made from. Choose another name so the original stays intact.".into());
        }
        Ok(())
    }

    pub fn export(&self, path: &Path, ext: &str, sheet: u32) -> Res<Vec<String>> {
        self.not_source(path)?;
        let (bytes, replaced) = if ext == "csv" {
            (gridsmith_xlsx::csv::write(&self.book, sheet).into_bytes(), Vec::new())
        } else {
            gridsmith_xlsx::export(&self.book)?
        };
        files::write_safely(path, &bytes)?;
        Ok(replaced)
    }
}

/// Widens columns whose dates or numbers would otherwise show as ###, judging by the first rows.
fn fit_columns(book: &mut Book) -> Res<()> {
    let cols = book.state.sheets[0].used().1;
    let mut longest = BTreeMap::new();
    for v in book.view(1, Range::new(0, 0, 999, cols.max(1) - 1)) {
        let formatted = book.styles.get(v.s).num_fmt != "General";
        if v.k == "n" && formatted {
            let n = longest.entry(v.c).or_insert(0);
            *n = v.t.chars().count().max(*n);
        }
    }
    for (c, n) in longest {
        let width = (n * 8 + 8) as f64;
        if width > 64.0 {
            book.apply(&Op::SetColWidth { sheet: 1, from: c, to: c, width })?;
        }
    }
    Ok(())
}

fn read(path: &Path) -> Res<Vec<u8>> {
    let size = std::fs::metadata(path).map_err(|_| "This file can't be read.")?.len();
    if size > 200 << 20 {
        return Err("This file is larger than 200 MB, which is more than this version can open.".into());
    }
    std::fs::read(path).map_err(|e| match e.raw_os_error() {
        Some(32) => "This file is in use by another program. Close it there and try again.".into(),
        _ => "This file can't be read.".into(),
    })
}

/// One line for the change log.
fn describe(op: &Op, before: &State, book: &Book) -> String {
    let name = |id: u32| book.state.sheet(id).or(before.sheet(id)).map_or("a sheet".to_string(), |s| s.name.clone());
    let at = |id: u32, r: &Range| {
        let area = if r.rows() == addr::MAX_ROWS {
            format!("{}:{}", addr::col_name(r.c0), addr::col_name(r.c1))
        } else if r.cols() == addr::MAX_COLS {
            format!("{}:{}", r.r0 + 1, r.r1 + 1)
        } else {
            r.a1()
        };
        format!("{}!{area}", name(id))
    };
    let many = |n: u32, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match op {
        Op::SetCells { sheet, cells } => match cells.as_slice() {
            [(r, c, t)] if t.is_empty() => format!("Cleared {}", at(*sheet, &Range::cell(*r, *c))),
            [(r, c, _)] => format!("Edited {}", at(*sheet, &Range::cell(*r, *c))),
            _ => format!("Edited {} on {}", many(cells.len() as u32, "cell"), name(*sheet)),
        },
        Op::Clear { sheet, range, .. } => format!("Cleared {}", at(*sheet, range)),
        Op::SetStyle { sheet, range, .. } | Op::SetBorders { sheet, range, .. } => format!("Formatted {}", at(*sheet, range)),
        Op::InsertRows { sheet, count, .. } => format!("Inserted {} on {}", many(*count, "row"), name(*sheet)),
        Op::DeleteRows { sheet, count, .. } => format!("Deleted {} on {}", many(*count, "row"), name(*sheet)),
        Op::InsertCols { sheet, count, .. } => format!("Inserted {} on {}", many(*count, "column"), name(*sheet)),
        Op::DeleteCols { sheet, count, .. } => format!("Deleted {} on {}", many(*count, "column"), name(*sheet)),
        Op::Paste { from_sheet, from, sheet, to, cut, .. } => format!(
            "{} {} to {}",
            if *cut { "Moved" } else { "Copied" },
            at(*from_sheet, from),
            at(*sheet, &Range::cell(to.r0, to.c0))
        ),
        Op::Fill { sheet, to, .. } => format!("Filled {}", at(*sheet, to)),
        Op::Sort { sheet, range, .. } => format!("Sorted {}", at(*sheet, range)),
        Op::Merge { sheet, range } => format!("Merged {}", at(*sheet, range)),
        Op::Unmerge { sheet, range } => format!("Unmerged {}", at(*sheet, range)),
        Op::SetColWidth { sheet, .. } => format!("Changed column widths on {}", name(*sheet)),
        Op::SetRowHeight { sheet, .. } => format!("Changed row heights on {}", name(*sheet)),
        Op::Freeze { sheet, rows: 0, cols: 0 } => format!("Unfroze panes on {}", name(*sheet)),
        Op::Freeze { sheet, .. } => format!("Froze panes on {}", name(*sheet)),
        Op::AddSheet { .. } => "Added a sheet".into(),
        Op::DuplicateSheet { sheet } => format!("Duplicated {}", name(*sheet)),
        Op::RenameSheet { sheet, name: new } => {
            format!("Renamed {} to {new}", before.sheet(*sheet).map_or("a sheet", |s| &s.name))
        }
        Op::DeleteSheet { sheet } => format!("Deleted {}", name(*sheet)),
        Op::MoveSheet { sheet, .. } => format!("Moved {}", name(*sheet)),
        Op::Batch { ops } => match ops.as_slice() {
            [] => "No change".into(),
            [one] => describe(one, before, book),
            [first, rest @ ..] => {
                let same = rest.iter().all(|o| std::mem::discriminant(o) == std::mem::discriminant(first));
                let first = describe(first, before, book);
                if same { format!("{first} and {} more", rest.len()) } else { first }
            }
        },
    }
}
