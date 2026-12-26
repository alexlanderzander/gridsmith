//! The desktop app: connects the interface to the engine and to files.
//!
//! The interface never handles file paths itself. It can ask for a dialog, or refer to an
//! entry in the recent list, and everything else happens here.

mod doc;
mod files;

use doc::{Doc, Update};
use gridsmith_engine::{region, Op, Range, Region};
use gridsmith_store::{CellChange, Change, Version};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub struct App {
    doc: Mutex<Option<Doc>>,
    /// Minutes the user's clock is ahead of UTC.
    offset: Mutex<i32>,
    region: Mutex<Region>,
    /// A file passed on the command line, opened once the interface is ready.
    startup: Mutex<Option<PathBuf>>,
}

type Res<T> = Result<T, String>;

impl App {
    fn with<T>(&self, f: impl FnOnce(&mut Doc) -> Res<T>) -> Res<T> {
        region::set(*self.region.lock().unwrap_or_else(|e| e.into_inner()));
        let mut d = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        f(d.as_mut().ok_or("No workbook is open.")?)
    }
    /// Also makes this thread follow the person's regional settings.
    fn offset(&self) -> i32 {
        region::set(*self.region.lock().unwrap_or_else(|e| e.into_inner()));
        *self.offset.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn replace(&self, app: &AppHandle, doc: Doc) -> Res<Opened> {
        let opened = Opened {
            name: doc.name.clone(),
            draft: doc.draft,
            report: doc.report.clone(),
            source: doc.source_name(),
            update: doc.full(),
        };
        let old = self.doc.lock().unwrap_or_else(|e| e.into_inner()).replace(doc);
        if let Some(old) = old {
            old.close();
        }
        set_title(app, &opened.name);
        Ok(opened)
    }
}

/// Where new workbooks are offered to be saved.
fn documents(app: &AppHandle) -> Option<PathBuf> {
    app.path().document_dir().ok()
}

fn set_title(app: &AppHandle, name: &str) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(&format!("{name} - Gridsmith"));
    }
}

#[derive(Serialize)]
struct Opened {
    name: String,
    /// Not yet saved to a place the person chose.
    draft: bool,
    report: Option<gridsmith_xlsx::Report>,
    /// Name of the Excel or CSV file this copy was made from.
    source: Option<String>,
    update: Update,
}

#[derive(Serialize)]
struct Start {
    opened: Opened,
    functions: Vec<&'static str>,
    /// Why the requested file couldn't be opened, if so.
    problem: Option<String>,
}

#[tauri::command]
async fn start(app: AppHandle, state: State<'_, App>, offset: i32, decimal: char, group: char, day_first: bool) -> Res<Start> {
    *state.region.lock().unwrap_or_else(|e| e.into_inner()) = Region { decimal, group, day_first };
    *state.offset.lock().unwrap_or_else(|e| e.into_inner()) = offset.clamp(-1440, 1440);
    let offset = state.offset();
    let path = state.startup.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut problem = None;
    // After a reload of the interface, carry on with the workbook that's already open.
    let open = state.with(|d| {
        Ok(Opened { name: d.name.clone(), draft: d.draft, report: None, source: d.source_name(), update: d.full() })
    });
    let opened = match (path, open) {
        (Some(p), _) => match Doc::open(&app, &p, offset) {
            Ok(d) => state.replace(&app, d)?,
            Err(e) => {
                problem = Some(e);
                state.replace(&app, Doc::blank(&app, offset)?)?
            }
        },
        (None, Ok(o)) => o,
        _ => state.replace(&app, Doc::blank(&app, offset)?)?,
    };
    Ok(Start { opened, functions: gridsmith_engine::eval::function_names(), problem })
}

#[tauri::command]
async fn new_workbook(app: AppHandle, state: State<'_, App>) -> Res<Opened> {
    state.replace(&app, Doc::blank(&app, state.offset())?)
}

/// Shows the open dialog. None means it was cancelled.
#[tauri::command]
async fn open_dialog(app: AppHandle, window: WebviewWindow, state: State<'_, App>) -> Res<Option<Opened>> {
    let picked = app
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Open")
        .add_filter("All spreadsheets", &["gridsmith", "xlsx", "xlsm", "csv", "tsv", "txt"])
        .add_filter("Gridsmith workbook", &["gridsmith"])
        .add_filter("Excel workbook", &["xlsx", "xlsm"])
        .add_filter("Text (CSV)", &["csv", "tsv", "txt"])
        .blocking_pick_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    open_path(&app, &state, path).map(Some)
}

fn open_path(app: &AppHandle, state: &App, path: PathBuf) -> Res<Opened> {
    // The file is locked while open, so opening it again just shows it.
    let same = state.with(|d| Ok(files::same(d.store.path(), &path))).unwrap_or(false);
    if same {
        return state.with(|d| {
            Ok(Opened { name: d.name.clone(), draft: d.draft, report: None, source: d.source_name(), update: d.full() })
        });
    }
    let doc = Doc::open(app, &path, state.offset())?;
    files::remember(app, &path);
    state.replace(app, doc)
}

#[tauri::command]
async fn recent(app: AppHandle, state: State<'_, App>) -> Res<Vec<files::Recent>> {
    let current = state.with(|d| Ok(d.store.path().to_path_buf())).ok();
    Ok(files::recent(&app, current.as_deref()))
}

#[tauri::command]
async fn open_recent(app: AppHandle, state: State<'_, App>, id: String) -> Res<Opened> {
    let path = files::recent_path(&app, &id).ok_or("That file is no longer in the list.")?;
    if !path.exists() {
        files::forget(&app, &path);
        return Err("That file has been moved or deleted.".into());
    }
    open_path(&app, &state, path)
}

/// Permanently removes an unsaved workbook from the list.
#[tauri::command]
async fn discard_draft(app: AppHandle, id: String) -> Res<()> {
    files::discard_draft(&app, &id)
}

#[derive(Serialize)]
struct Saved {
    name: String,
}

/// Saves a version, or asks where to save if this is still a draft (or `ask` is set).
#[tauri::command]
async fn save(app: AppHandle, window: WebviewWindow, state: State<'_, App>, ask: bool) -> Res<Option<Saved>> {
    let (draft, name, folder) = state.with(|d| Ok((d.draft, d.name.clone(), d.folder().or_else(|| documents(&app)))))?;
    if draft || ask {
        let mut dialog = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Save As")
            .add_filter("Gridsmith workbook", &["gridsmith"])
            .set_file_name(format!("{name}.gridsmith"));
        if let Some(f) = folder {
            dialog = dialog.set_directory(f);
        }
        let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
        let path = files::with_extension(path, "gridsmith");
        state.with(|d| d.save_as(&path))?;
        files::remember(&app, &path);
    }
    let name = state.with(|d| {
        d.checkpoint("Saved")?;
        Ok(d.name.clone())
    })?;
    set_title(&app, &name);
    Ok(Some(Saved { name }))
}

#[derive(Serialize)]
struct Exported {
    name: String,
    /// Cells whose formula was replaced by its value for safety.
    replaced: Vec<String>,
}

#[tauri::command]
async fn export(app: AppHandle, window: WebviewWindow, state: State<'_, App>, kind: String, sheet: u32) -> Res<Option<Exported>> {
    let (label, ext) = match kind.as_str() {
        "xlsx" => ("Excel workbook", "xlsx"),
        "csv" => ("Text (CSV)", "csv"),
        _ => return Err("Unknown file type.".into()),
    };
    let (name, folder) = state.with(|d| Ok((d.name.clone(), d.folder().or_else(|| documents(&app)))))?;
    let mut dialog =
        app.dialog().file().set_parent(&window).set_title("Export").add_filter(label, &[ext]).set_file_name(format!("{name}.{ext}"));
    if let Some(f) = folder {
        dialog = dialog.set_directory(f);
    }
    let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let path = files::with_extension(path, ext);
    let replaced = state.with(|d| d.export(&path, ext, sheet))?;
    Ok(Some(Exported { name: files::file_name(&path), replaced }))
}

// --- editing ---

#[tauri::command]
async fn apply(state: State<'_, App>, op: Op, styles: usize, join: bool) -> Res<Update> {
    state.with(|d| {
        let u = d.apply(&d.book.neutral_op(op), styles)?;
        if join {
            d.book.join_last();
        }
        Ok(u)
    })
}

/// Replaces text in one cell or the whole sheet; returns how many cells changed.
#[tauri::command]
async fn replace(
    state: State<'_, App>,
    sheet: u32,
    query: String,
    text: String,
    only: Option<(u32, u32)>,
    styles: usize,
) -> Res<(usize, Option<Update>)> {
    state.with(|d| {
        let cells = d.book.replacements(sheet, &query, &text, only);
        let n = cells.len();
        if n == 0 {
            return Ok((0, None));
        }
        d.apply(&d.book.neutral_op(Op::SetCells { sheet, cells }), styles).map(|u| (n, Some(u)))
    })
}

#[tauri::command]
async fn undo(state: State<'_, App>, styles: usize) -> Res<Option<Update>> {
    state.with(|d| d.step(false, styles))
}

#[tauri::command]
async fn redo(state: State<'_, App>, styles: usize) -> Res<Option<Update>> {
    state.with(|d| d.step(true, styles))
}

#[tauri::command]
async fn recalculate(state: State<'_, App>) -> Res<()> {
    state.with(|d| {
        d.book.refresh();
        Ok(())
    })
}

// --- reading ---

#[tauri::command]
async fn view(state: State<'_, App>, sheet: u32, ranges: Vec<Range>) -> Res<Vec<gridsmith_engine::book::CellView>> {
    state.with(|d| Ok(ranges.iter().take(8).flat_map(|r| d.book.view(sheet, *r)).collect()))
}

#[tauri::command]
async fn input(state: State<'_, App>, sheet: u32, row: u32, col: u32) -> Res<String> {
    state.with(|d| Ok(d.book.local_input(sheet, row, col)))
}

#[tauri::command]
async fn stats(state: State<'_, App>, sheet: u32, ranges: Vec<Range>) -> Res<gridsmith_engine::book::Stats> {
    state.with(|d| Ok(d.book.stats(sheet, &ranges)))
}

#[tauri::command]
async fn edge(state: State<'_, App>, sheet: u32, row: u32, col: u32, dr: i32, dc: i32) -> Res<(u32, u32)> {
    state.with(|d| Ok(d.book.edge(sheet, row, col, dr, dc)))
}

#[tauri::command]
async fn find(state: State<'_, App>, sheet: u32, query: String) -> Res<Vec<(u32, u32)>> {
    state.with(|d| Ok(d.book.find(sheet, &query, 10_000)))
}

/// The filled area around a cell, as selected by Ctrl+A.
#[tauri::command]
async fn region(state: State<'_, App>, sheet: u32, row: u32, col: u32) -> Res<Range> {
    state.with(|d| Ok(d.book.region(sheet, row, col)))
}

// --- history ---

#[tauri::command]
async fn changes(state: State<'_, App>, before: Option<i64>) -> Res<Vec<Change>> {
    state.with(|d| d.store.changes(before, 100))
}

#[tauri::command]
async fn change_cells(state: State<'_, App>, id: i64) -> Res<Vec<CellChange>> {
    state.with(|d| {
        let mut cells = d.store.change_cells(id)?;
        for c in &mut cells {
            c.before = region::to_local(&c.before);
            c.after = region::to_local(&c.after);
        }
        Ok(cells)
    })
}

#[tauri::command]
async fn versions(state: State<'_, App>) -> Res<Vec<Version>> {
    state.with(|d| d.store.versions())
}

#[tauri::command]
async fn add_version(state: State<'_, App>, label: String) -> Res<()> {
    let label: String = label.trim().chars().take(100).collect();
    state.with(|d| d.store.add_version(&d.book, if label.is_empty() { "Saved" } else { &label }))
}

#[tauri::command]
async fn restore_version(state: State<'_, App>, id: i64) -> Res<Update> {
    state.with(|d| d.restore(id))
}

pub fn run() {
    let startup = std::env::args_os().nth(1).map(PathBuf::from).filter(|p| p.is_file());
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App { startup: Mutex::new(startup), ..Default::default() })
        .invoke_handler(tauri::generate_handler![
            start, new_workbook, open_dialog, recent, open_recent, discard_draft, save, export, apply, replace, undo, redo,
            recalculate, view, input, stats, edge, find, region, changes, change_cells, versions, add_version,
            restore_version
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let doc = window.state::<App>().doc.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(d) = doc {
                    d.close();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("Gridsmith couldn't start");
}
