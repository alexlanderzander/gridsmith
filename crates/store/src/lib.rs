//! Saves workbooks as SQLite files.
//!
//! Every edit is written straight away in one transaction, together with a change log entry,
//! so a crash or power cut can't lose work or leave a half-written file. Versions are complete
//! snapshots that can be brought back at any time.

use gridsmith_engine::book::{diff, CellDiff, Name};
use gridsmith_engine::*;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Marks a SQLite file as one of ours ("GRSM").
const APP_ID: i32 = 0x4752_534D;
const FORMAT: i32 = 1;
/// Cell-by-cell details kept per change; larger edits record the total only.
const MAX_DETAILS: usize = 500;

type Res<T> = Result<T, String>;

fn sql(e: rusqlite::Error) -> String {
    use rusqlite::ErrorCode::*;
    match e.sqlite_error_code() {
        Some(DiskFull) => "The disk is full, so the change couldn't be saved.".into(),
        Some(ReadOnly | PermissionDenied | CannotOpen) => "This file can't be written. Check that it isn't read-only.".into(),
        Some(DatabaseBusy | DatabaseLocked) => "This workbook is open in another window.".into(),
        Some(DatabaseCorrupt | NotADatabase) => "This file is damaged or isn't a Gridsmith workbook.".into(),
        _ => format!("The workbook file couldn't be accessed: {e}"),
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct SheetMeta {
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

impl SheetMeta {
    fn of(s: &Sheet) -> Self {
        SheetMeta {
            id: s.id,
            name: s.name.clone(),
            col_widths: s.col_widths.clone(),
            row_heights: s.row_heights.clone(),
            col_styles: s.col_styles.clone(),
            row_styles: s.row_styles.clone(),
            merges: s.merges.clone(),
            freeze_rows: s.freeze_rows,
            freeze_cols: s.freeze_cols,
        }
    }
    fn sheet(self) -> Sheet {
        let mut s = Sheet::new(self.id, self.name);
        s.col_widths = self.col_widths;
        s.row_heights = self.row_heights;
        s.col_styles = self.col_styles;
        s.row_styles = self.row_styles;
        s.merges = self.merges.into_iter().filter(Range::in_bounds).collect();
        s.freeze_rows = self.freeze_rows.min(1000);
        s.freeze_cols = self.freeze_cols.min(200);
        s
    }
}

/// (kind, text, style, result kept from Excel)
type Record = (u8, String, u32, Option<Value>);

fn record(c: &Cell) -> Record {
    let (kind, text) = match &c.content {
        Content::Empty => (0, String::new()),
        Content::Value(Value::Number(n)) => (1, n.to_string()),
        Content::Value(Value::Text(s)) => (2, s.clone()),
        Content::Value(Value::Bool(b)) => (3, b.to_string()),
        Content::Value(Value::Error(e)) => (4, e.as_str().into()),
        Content::Value(Value::Empty) => (0, String::new()),
        Content::Formula(f) => (5, f.text.clone()),
    };
    (kind, text, c.style, c.kept.then(|| c.value.clone()))
}

fn cell((kind, text, style, kept): Record) -> Cell {
    match kind {
        1 => Cell::constant(text.parse().map_or(Value::Error(ErrorKind::Num), Value::num), style),
        2 => Cell::constant(Value::Text(text), style),
        3 => Cell::constant(Value::Bool(text == "true"), style),
        4 => Cell::constant(Value::Error(ErrorKind::parse(&text).unwrap_or(ErrorKind::Value)), style),
        5 => {
            let mut c = Cell::formula(text, style);
            if let Some(v) = kept {
                (c.value, c.kept) = (v, true);
            }
            c
        }
        _ => Cell { style, ..Default::default() },
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    sheets: Vec<(SheetMeta, Vec<(u32, u32, Record)>)>,
    names: Vec<(String, String)>,
    styles: Vec<Style>,
}

fn names_of(state: &State) -> Vec<(String, String)> {
    state.names.values().map(|n| (n.name.clone(), n.text.clone())).collect()
}

fn names_from(list: Vec<(String, String)>) -> Arc<BTreeMap<String, Name>> {
    Arc::new(list.into_iter().map(|(n, t)| (n.to_uppercase(), Name::new(n, t))).collect())
}

fn styles_from(list: Vec<Style>) -> (Styles, Vec<u32>) {
    let mut s = Styles::default();
    let map = list.into_iter().map(|x| s.add(x)).collect();
    (s, map)
}

impl Snapshot {
    fn pack(state: &State, styles: &Styles) -> Res<Vec<u8>> {
        let s = Snapshot {
            sheets: state
                .sheets
                .iter()
                .map(|s| (SheetMeta::of(s), s.iter().map(|(r, c, x)| (r, c, record(x))).collect()))
                .collect(),
            names: names_of(state),
            styles: styles.all().to_vec(),
        };
        let json = serde_json::to_vec(&s).map_err(|e| e.to_string())?;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&json).and_then(|_| z.finish()).map_err(|e| e.to_string())
    }

    /// Unpacks into a workbook state that uses style numbers from `styles`, adding any that are missing.
    fn unpack(bytes: &[u8], styles: &mut Styles) -> Res<State> {
        let bad = |_| "This version is damaged and can't be read.".to_string();
        let mut json = Vec::new();
        flate2::read::ZlibDecoder::new(bytes).take(2 << 30).read_to_end(&mut json).map_err(|e| bad(e.to_string()))?;
        let s: Snapshot = serde_json::from_slice(&json).map_err(|e| bad(e.to_string()))?;
        let map: Vec<u32> = s.styles.into_iter().map(|x| styles.add(x)).collect();
        let st = |i: u32| map.get(i as usize).copied().unwrap_or(0);
        let sheets = s.sheets.into_iter().map(|(mut meta, cells)| {
            meta.col_styles.values_mut().chain(meta.row_styles.values_mut()).for_each(|v| *v = st(*v));
            let mut sheet = meta.sheet();
            sheet.rebuild(
                cells
                    .into_iter()
                    .filter(|(r, c, _)| Range::cell(*r, *c).in_bounds())
                    .map(|(r, c, rec)| (r, c, cell((rec.0, rec.1, st(rec.2), rec.3))))
                    .collect(),
            );
            Arc::new(sheet)
        });
        Ok(State { sheets: sheets.collect(), names: names_from(s.names) })
    }
}

#[derive(Serialize, Debug)]
pub struct Change {
    pub id: i64,
    /// Milliseconds since 1970
    pub time: i64,
    pub author: String,
    pub summary: String,
    pub cells: i64,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct CellChange {
    pub sheet: String,
    pub cell: String,
    pub before: String,
    pub after: String,
}

#[derive(Serialize, Debug)]
pub struct Version {
    pub id: i64,
    pub time: i64,
    pub author: String,
    pub label: String,
}

pub struct Store {
    db: Connection,
    path: PathBuf,
    author: String,
    /// Styles already written; the table only ever grows.
    styles_saved: usize,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

const SCHEMA: &str = "
CREATE TABLE sheets (pos INTEGER PRIMARY KEY, meta TEXT NOT NULL);
CREATE TABLE cells (
  sheet INTEGER NOT NULL, row INTEGER NOT NULL, col INTEGER NOT NULL,
  kind INTEGER NOT NULL, content TEXT NOT NULL, style INTEGER NOT NULL, kept TEXT,
  PRIMARY KEY (sheet, row, col)
) WITHOUT ROWID;
CREATE TABLE styles (id INTEGER PRIMARY KEY, style TEXT NOT NULL);
CREATE TABLE names (name TEXT PRIMARY KEY, content TEXT NOT NULL);
CREATE TABLE versions (id INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL, author TEXT NOT NULL, label TEXT NOT NULL, data BLOB NOT NULL);
CREATE TABLE changes (id INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL, author TEXT NOT NULL, summary TEXT NOT NULL, op TEXT, cells INTEGER NOT NULL);
CREATE TABLE change_cells (change INTEGER NOT NULL REFERENCES changes(id), sheet TEXT NOT NULL, cell TEXT NOT NULL, before TEXT NOT NULL, after TEXT NOT NULL);
CREATE INDEX change_cells_by_change ON change_cells(change);
CREATE TRIGGER changes_no_update BEFORE UPDATE ON changes BEGIN SELECT RAISE(ABORT, 'the change log is append-only'); END;
CREATE TRIGGER changes_no_delete BEFORE DELETE ON changes BEGIN SELECT RAISE(ABORT, 'the change log is append-only'); END;
CREATE TRIGGER change_cells_no_update BEFORE UPDATE ON change_cells BEGIN SELECT RAISE(ABORT, 'the change log is append-only'); END;
CREATE TRIGGER change_cells_no_delete BEFORE DELETE ON change_cells BEGIN SELECT RAISE(ABORT, 'the change log is append-only'); END;
";

/// SQLite's safety file, which exists beside a workbook while it is open.
fn journal(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push("-journal");
    p.into()
}

/// Deletes a workbook that isn't open, along with its safety file.
pub fn delete(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)?;
    let _ = std::fs::remove_file(journal(path));
    Ok(())
}

/// Leaves nothing but the workbook itself behind.
fn tidy(db: &Connection) {
    let _ = db.pragma_update(None, "journal_mode", "DELETE");
}

impl Drop for Store {
    fn drop(&mut self) {
        tidy(&self.db);
    }
}

impl Store {
    fn configure(db: &Connection) -> rusqlite::Result<()> {
        // Workbook files may come from other people: don't let their schema run anything unusual.
        db.pragma_update(None, "trusted_schema", false)?;
        db.pragma_update(None, "cell_size_check", true)?;
        db.pragma_update(None, "mmap_size", 0)?;
        // One window per file.
        db.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        db.pragma_update(None, "journal_mode", "TRUNCATE")?;
        db.pragma_update(None, "synchronous", "FULL")?;
        db.busy_timeout(std::time::Duration::from_millis(500))
    }

    /// Creates a new file holding the given workbook.
    pub fn create(path: &Path, book: &Book, author: &str, summary: &str) -> Res<Self> {
        if path.exists() {
            return Err("A file with that name already exists.".into());
        }
        let db = Connection::open(path).map_err(sql)?;
        Self::configure(&db).map_err(sql)?;
        let mut s = Store { db, path: path.into(), author: author.into(), styles_saved: 0 };
        s.fill(book, summary).map_err(sql)?;
        Ok(s)
    }

    fn fill(&mut self, book: &Book, summary: &str) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        tx.pragma_update(None, "application_id", APP_ID)?;
        tx.pragma_update(None, "user_version", FORMAT)?;
        tx.execute_batch(SCHEMA)?;
        write_changes(&tx, &State::default(), &book.state, &diff(&State::default(), &book.state))?;
        write_styles(&tx, &book.styles, 0)?;
        tx.execute(
            "INSERT INTO changes (time, author, summary, op, cells) VALUES (?1, ?2, ?3, NULL, 0)",
            params![now(), self.author, summary],
        )?;
        tx.commit()?;
        self.styles_saved = book.styles.all().len();
        Ok(())
    }

    /// Opens an existing workbook file.
    pub fn open(path: &Path, author: &str, utc_offset: i32) -> Res<(Self, Book)> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(path, flags).map_err(sql)?;
        let pragma = |p: &str| db.pragma_query_value(None, p, |r| r.get::<_, i32>(0)).map_err(sql);
        if pragma("application_id")? != APP_ID {
            return Err("This isn't a Gridsmith workbook.".into());
        }
        if pragma("user_version")? > FORMAT {
            return Err("This workbook was made by a newer version of Gridsmith. Update the app to open it.".into());
        }
        Self::configure(&db).map_err(sql)?;
        let check: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(sql)?;
        if check != "ok" {
            return Err("This workbook file is damaged and can't be opened safely.".into());
        }
        let (state, styles) = read(&db).map_err(sql)?;
        if state.sheets.is_empty() {
            return Err("This workbook has no sheets.".into());
        }
        let styles_saved = db.query_row("SELECT COUNT(*) FROM styles", [], |r| r.get::<_, i64>(0)).map_err(sql)? as usize;
        let book = Book::load(state, styles, utc_offset);
        Ok((Store { db, path: path.into(), author: author.into(), styles_saved }, book))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Saves what changed between `before` and the workbook's current state, and logs it.
    pub fn save(&mut self, before: &State, book: &Book, summary: &str, op: Option<&Op>) -> Res<()> {
        let changes = diff(before, &book.state);
        let op = op.and_then(|o| serde_json::to_string(o).ok()).filter(|s| s.len() <= 64 << 10);
        self.write(before, book, &changes, summary, op).map_err(sql)
    }

    fn write(
        &mut self,
        before: &State,
        book: &Book,
        changes: &[CellDiff],
        summary: &str,
        op: Option<String>,
    ) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        write_changes(&tx, before, &book.state, changes)?;
        write_styles(&tx, &book.styles, self.styles_saved)?;
        tx.execute(
            "INSERT INTO changes (time, author, summary, op, cells) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![now(), self.author, summary, op, changes.len() as i64],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut q = tx.prepare_cached("INSERT INTO change_cells VALUES (?1, ?2, ?3, ?4, ?5)")?;
            let show = |c: &Option<Cell>| -> String {
                let s = c.as_ref().map_or(String::new(), |c| c.input(&book.styles));
                s.chars().take(500).collect()
            };
            let edits = changes.iter().filter(|d| {
                d.before.as_ref().map(|c| &c.content) != d.after.as_ref().map(|c| &c.content)
            });
            for d in edits.take(MAX_DETAILS) {
                let sheet = book.state.sheet(d.sheet).or(before.sheet(d.sheet)).map_or("", |s| s.name.as_str());
                let (x, y) = (show(&d.before), show(&d.after));
                if x != y {
                    q.execute(params![id, sheet, addr::cell_name(d.row, d.col), x, y])?;
                }
            }
        }
        tx.commit()?;
        self.styles_saved = book.styles.all().len();
        Ok(())
    }

    /// Writes a complete copy, including history, to another file and continues there.
    pub fn save_as(&mut self, to: &Path) -> Res<()> {
        if same_file(to, &self.path) {
            return Ok(());
        }
        // Finish the copy next to its destination first, so a failure can't destroy an existing file.
        let tmp = to.with_extension(format!("tmp{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let copied = self.db.execute("VACUUM INTO ?1", [tmp.to_string_lossy()]).map_err(sql);
        let moved = copied.and_then(|_| {
            // A safety file left by a crash belongs to the file being replaced, not to this one.
            let _ = std::fs::remove_file(journal(to));
            std::fs::rename(&tmp, to).map_err(|e| format!("The file couldn't be saved there: {e}"))
        });
        if let Err(e) = moved {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        let db = Connection::open(to).map_err(sql)?;
        Self::configure(&db).map_err(sql)?;
        tidy(&self.db);
        self.db = db;
        self.path = to.into();
        Ok(())
    }

    // --- history ---

    pub fn changes(&self, before: Option<i64>, limit: u32) -> Res<Vec<Change>> {
        let mut q = self
            .db
            .prepare_cached("SELECT id, time, author, summary, cells FROM changes WHERE id < ?1 ORDER BY id DESC LIMIT ?2")
            .map_err(sql)?;
        let rows = q.query_map(params![before.unwrap_or(i64::MAX), limit], |r| {
            Ok(Change { id: r.get(0)?, time: r.get(1)?, author: r.get(2)?, summary: r.get(3)?, cells: r.get(4)? })
        });
        rows.and_then(|r| r.collect()).map_err(sql)
    }

    pub fn change_cells(&self, change: i64) -> Res<Vec<CellChange>> {
        let mut q = self
            .db
            .prepare_cached("SELECT sheet, cell, before, after FROM change_cells WHERE change = ?1")
            .map_err(sql)?;
        let rows = q.query_map([change], |r| {
            Ok(CellChange { sheet: r.get(0)?, cell: r.get(1)?, before: r.get(2)?, after: r.get(3)? })
        });
        rows.and_then(|r| r.collect()).map_err(sql)
    }

    /// Saves a version, unless nothing changed since the last one with the same label rule.
    pub fn add_version(&mut self, book: &Book, label: &str) -> Res<()> {
        let data = Snapshot::pack(&book.state, &book.styles)?;
        self.db
            .execute(
                "INSERT INTO versions (time, author, label, data) VALUES (?1, ?2, ?3, ?4)",
                params![now(), self.author, label, data],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// True if anything was edited after the newest version.
    pub fn changed_since_version(&self) -> Res<bool> {
        let last: Option<i64> = self.db.query_row("SELECT MAX(time) FROM versions", [], |r| r.get(0)).map_err(sql)?;
        let edited: Option<i64> = self.db.query_row("SELECT MAX(time) FROM changes", [], |r| r.get(0)).map_err(sql)?;
        Ok(last.is_none() || edited > last)
    }

    pub fn versions(&self) -> Res<Vec<Version>> {
        let mut q = self
            .db
            .prepare_cached("SELECT id, time, author, label FROM versions ORDER BY id DESC LIMIT 500")
            .map_err(sql)?;
        let rows = q.query_map([], |r| Ok(Version { id: r.get(0)?, time: r.get(1)?, author: r.get(2)?, label: r.get(3)? }));
        rows.and_then(|r| r.collect()).map_err(sql)
    }

    /// Reads a version's contents, ready to replace the current workbook state.
    pub fn version(&self, id: i64, styles: &mut Styles) -> Res<State> {
        let data: Option<Vec<u8>> =
            self.db.query_row("SELECT data FROM versions WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(sql)?;
        Snapshot::unpack(&data.ok_or("That version no longer exists.")?, styles)
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn write_changes(db: &Connection, before: &State, after: &State, changes: &[CellDiff]) -> rusqlite::Result<()> {
    {
        let mut put = db.prepare_cached("INSERT OR REPLACE INTO cells VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
        let mut del = db.prepare_cached("DELETE FROM cells WHERE sheet = ?1 AND row = ?2 AND col = ?3")?;
        for d in changes {
            match &d.after {
                Some(c) => {
                    let (kind, text, style, kept) = record(c);
                    let kept = kept.map(|v| serde_json::to_string(&v).unwrap_or_default());
                    put.execute(params![d.sheet, d.row, d.col, kind, text, style, kept])?
                }
                None => del.execute(params![d.sheet, d.row, d.col])?,
            };
        }
    }
    let metas = |s: &State| s.sheets.iter().map(|s| SheetMeta::of(s)).collect::<Vec<_>>();
    let new = metas(after);
    if metas(before) != new {
        db.execute("DELETE FROM sheets", [])?;
        for (i, m) in new.iter().enumerate() {
            let json = serde_json::to_string(m).unwrap_or_default();
            db.execute("INSERT INTO sheets VALUES (?1, ?2)", params![i as i64, json])?;
        }
    }
    if names_of(before) != names_of(after) {
        db.execute("DELETE FROM names", [])?;
        for (n, t) in names_of(after) {
            db.execute("INSERT INTO names VALUES (?1, ?2)", params![n, t])?;
        }
    }
    Ok(())
}

fn write_styles(db: &Connection, styles: &Styles, from: usize) -> rusqlite::Result<()> {
    for (i, s) in styles.all().iter().enumerate().skip(from) {
        let json = serde_json::to_string(s).unwrap_or_default();
        db.execute("INSERT OR REPLACE INTO styles VALUES (?1, ?2)", params![i as i64, json])?;
    }
    Ok(())
}

fn read(db: &Connection) -> rusqlite::Result<(State, Styles)> {
    let mut list = Vec::new();
    let mut q = db.prepare("SELECT style FROM styles ORDER BY id")?;
    for s in q.query_map([], |r| r.get::<_, String>(0))? {
        list.push(serde_json::from_str(&s?).unwrap_or_default());
    }
    let (styles, map) = styles_from(list);
    let st = |i: u32| map.get(i as usize).copied().unwrap_or(0);
    let mut sheets = Vec::new();
    let mut q = db.prepare("SELECT meta FROM sheets ORDER BY pos")?;
    for m in q.query_map([], |r| r.get::<_, String>(0))? {
        let Ok(mut meta) = serde_json::from_str::<SheetMeta>(&m?) else { continue };
        meta.col_styles.values_mut().chain(meta.row_styles.values_mut()).for_each(|v| *v = st(*v));
        let mut sheet = meta.sheet();
        let mut q = db.prepare_cached("SELECT row, col, kind, content, style, kept FROM cells WHERE sheet = ?1")?;
        let mut cells = Vec::new();
        let rows = q.query_map([sheet.id], |r| {
            let kept: Option<String> = r.get(5)?;
            let rec = (r.get(2)?, r.get(3)?, st(r.get(4)?), kept.and_then(|k| serde_json::from_str(&k).ok()));
            Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?, cell(rec)))
        })?;
        for row in rows {
            let row = row?;
            if Range::cell(row.0, row.1).in_bounds() {
                cells.push(row);
            }
        }
        sheet.rebuild(cells);
        sheets.push(Arc::new(sheet));
    }
    let mut names = Vec::new();
    let mut q = db.prepare("SELECT name, content FROM names")?;
    for n in q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        names.push(n?);
    }
    Ok((State { sheets, names: names_from(names) }, styles))
}
