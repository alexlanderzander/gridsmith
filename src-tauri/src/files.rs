//! Drafts, the recent list, and careful file writing.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

const MAX_RECENT: usize = 20;

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| format!("The app's data folder isn't available: {e}"))
}

fn drafts_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(data_dir(app)?.join("drafts"))
}

pub fn author() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or("Someone".into())
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

pub fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

pub fn with_extension(p: PathBuf, ext: &str) -> PathBuf {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        return p;
    }
    let mut s = p.into_os_string();
    s.push(".");
    s.push(ext);
    s.into()
}

/// Writes to a temporary file first, so a failure never leaves a half-written file behind.
pub fn write_safely(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let done = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path));
    done.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        match e.raw_os_error() {
            Some(5 | 32) => "That file can't be replaced. It may be open in another program.".into(),
            Some(112) => "The disk is full.".into(),
            _ => format!("The file couldn't be saved: {e}"),
        }
    })
}

// --- drafts: workbooks that haven't been saved anywhere yet ---

fn stamp() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// Draft files are named "<time>-<workbook name>.gridsmith".
pub fn new_draft(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let dir = drafts_dir(app)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("The drafts folder can't be created: {e}"))?;
    let safe: String = name.chars().filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c)).take(80).collect();
    Ok(dir.join(format!("{}-{}.gridsmith", stamp(), safe)))
}

pub fn is_draft(app: &AppHandle, p: &Path) -> bool {
    drafts_dir(app).is_ok_and(|d| p.parent().is_some_and(|q| same(q, &d)))
}

pub fn draft_name(p: &Path) -> String {
    let stem = p.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
    stem.split_once('-').map_or(stem.clone(), |(_, n)| n.to_string())
}

fn drafts(app: &AppHandle) -> Vec<PathBuf> {
    let Ok(entries) = drafts_dir(app).and_then(|d| std::fs::read_dir(d).map_err(|e| e.to_string())) else {
        return Vec::new();
    };
    entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "gridsmith")).collect()
}

pub fn next_name(app: &AppHandle) -> String {
    let taken: Vec<String> = drafts(app).iter().map(|p| draft_name(p)).collect();
    (1..).map(|n| format!("Book{n}")).find(|n| !taken.contains(n)).unwrap()
}

pub fn discard_draft(app: &AppHandle, id: &str) -> Result<(), String> {
    let path = drafts(app).into_iter().find(|p| file_name(p) == id).ok_or("That workbook no longer exists.")?;
    gridsmith_store::delete(&path).map_err(|_| "That workbook is open in another window.".into())
}

// --- recent files ---

#[derive(Serialize, Deserialize, Default)]
struct List(Vec<PathBuf>);

#[derive(Serialize)]
pub struct Recent {
    id: String,
    name: String,
    folder: String,
    draft: bool,
    /// Last change, in milliseconds since 1970
    time: u64,
}

fn list(app: &AppHandle) -> List {
    let read = data_dir(app).ok().and_then(|d| std::fs::read(d.join("recent.json")).ok());
    read.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn store(app: &AppHandle, l: &List) {
    if let (Ok(d), Ok(b)) = (data_dir(app), serde_json::to_vec(l)) {
        let _ = std::fs::create_dir_all(&d).and_then(|_| std::fs::write(d.join("recent.json"), b));
    }
}

pub fn remember(app: &AppHandle, path: &Path) {
    if is_draft(app, path) {
        return;
    }
    let mut l = list(app);
    l.0.retain(|p| p != path);
    l.0.insert(0, path.into());
    l.0.truncate(MAX_RECENT);
    store(app, &l);
}

pub fn forget(app: &AppHandle, path: &Path) {
    let mut l = list(app);
    l.0.retain(|p| p != path);
    store(app, &l);
}

fn modified(p: &Path) -> u64 {
    let t = std::fs::metadata(p).and_then(|m| m.modified()).ok();
    t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)
}

pub fn recent(app: &AppHandle, current: Option<&Path>) -> Vec<Recent> {
    let mut found: Vec<Recent> = drafts(app)
        .into_iter()
        .filter(|p| current.is_none_or(|c| !same(c, p)))
        .map(|p| Recent { id: file_name(&p), name: draft_name(&p), folder: String::new(), draft: true, time: modified(&p) })
        .collect();
    found.sort_by_key(|r| std::cmp::Reverse(r.time));
    let saved = list(app).0.into_iter().filter(|p| p.exists()).map(|p| Recent {
        id: p.to_string_lossy().into_owned(),
        name: file_name(&p),
        folder: p.parent().map_or(String::new(), |d| d.to_string_lossy().into_owned()),
        draft: false,
        time: modified(&p),
    });
    found.extend(saved);
    found
}

/// Looks an entry up; anything that isn't in the list is refused.
pub fn recent_path(app: &AppHandle, id: &str) -> Option<PathBuf> {
    let draft = drafts(app).into_iter().find(|p| file_name(p) == id);
    draft.or_else(|| list(app).0.into_iter().find(|p| p.to_string_lossy() == id))
}
