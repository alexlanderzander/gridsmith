use gridsmith_engine::*;
use gridsmith_store::*;
use std::path::PathBuf;

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("gridsmith-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn edit(b: &mut Book, s: &mut Store, cells: &[(u32, u32, &str)]) {
    let op = Op::SetCells { sheet: 1, cells: cells.iter().map(|(r, c, t)| (*r, *c, t.to_string())).collect() };
    let before = b.apply(&op).unwrap();
    s.save(&before, b, "Edited", Some(&op)).unwrap();
}

fn shown(b: &Book) -> Vec<String> {
    let all = Range::new(0, 0, 999, 99);
    b.state.sheets.iter().flat_map(|s| b.view(s.id, all).into_iter().map(|v| format!("{} {:?} {:?}", s.name, v, b.styles.get(v.s)))).collect()
}

#[test]
fn edits_survive_reopening() {
    let t = Tmp::new("reopen");
    let p = t.file("a.gridsmith");
    let mut b = Book::new();
    let mut s = Store::create(&p, &b, "Ana", "Created").unwrap();
    edit(&mut b, &mut s, &[(0, 0, "1.1"), (0, 1, "=A1*2"), (1, 0, "'007"), (2, 0, "TRUE"), (3, 0, "#N/A"), (4, 0, "50%")]);
    edit(&mut b, &mut s, &[(2, 0, "")]);
    for op in [
        Op::AddSheet { name: Some("Two".into()), index: Some(0) },
        Op::Merge { sheet: 1, range: Range::new(5, 5, 6, 6) },
        Op::InsertRows { sheet: 1, at: 0, count: 1 },
        Op::SetColWidth { sheet: 1, from: 2, to: 2, width: 99.0 },
    ] {
        let before = b.apply(&op).unwrap();
        s.save(&before, &b, "x", Some(&op)).unwrap();
    }
    let before = b.undo().unwrap();
    s.save(&before, &b, "Undo", None).unwrap();
    drop(s);
    let (s, c) = Store::open(&p, "Ana", 0).unwrap();
    assert_eq!(shown(&b), shown(&c));
    assert_eq!(c.state.sheets[0].name, "Two");
    assert_eq!(c.state.sheets[1].merges, b.state.sheets[1].merges);
    assert_eq!(s.changes(None, 100).unwrap().len(), 8);
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), if s.path().with_extension("gridsmith-journal").exists() { 2 } else { 1 });
}

#[test]
fn change_log_shows_before_and_after_and_cannot_be_edited() {
    let t = Tmp::new("log");
    let p = t.file("a.gridsmith");
    let mut b = Book::new();
    let mut s = Store::create(&p, &b, "Ana", "Created").unwrap();
    edit(&mut b, &mut s, &[(0, 0, "5"), (0, 1, "=A1")]);
    edit(&mut b, &mut s, &[(0, 0, "6")]);
    let log = s.changes(None, 10).unwrap();
    assert_eq!((log[0].author.as_str(), log[0].cells), ("Ana", 1), "only real edits count, not recalculated cells");
    let d = s.change_cells(log[0].id).unwrap();
    assert_eq!(d, [CellChange { sheet: "Sheet1".into(), cell: "A1".into(), before: "5".into(), after: "6".into() }]);
    drop(s);
    let db = rusqlite::Connection::open(&p).unwrap();
    assert!(db.execute("DELETE FROM changes", []).is_err());
    assert!(db.execute("UPDATE changes SET author = 'x'", []).is_err());
}

#[test]
fn versions_can_be_restored_and_undone() {
    let t = Tmp::new("versions");
    let mut b = Book::new();
    let mut s = Store::create(&t.file("a.gridsmith"), &b, "Ana", "Created").unwrap();
    edit(&mut b, &mut s, &[(0, 0, "first"), (0, 1, "10%")]);
    s.add_version(&b, "Draft").unwrap();
    let old = shown(&b);
    edit(&mut b, &mut s, &[(0, 0, "second"), (5, 5, "=B1")]);
    let new = shown(&b);
    let id = s.versions().unwrap()[0].id;
    let mut styles = std::mem::take(&mut b.styles);
    let state = s.version(id, &mut styles).unwrap();
    b.styles = styles;
    let before = b.replace(state);
    s.save(&before, &b, "Restored", None).unwrap();
    assert_eq!(shown(&b), old);
    let before = b.undo().unwrap();
    s.save(&before, &b, "Undo", None).unwrap();
    assert_eq!(shown(&b), new);
    assert!(s.version(999, &mut Styles::default()).is_err());
}

#[test]
fn save_as_moves_to_the_new_file() {
    let t = Tmp::new("saveas");
    let (p, q) = (t.file("a.gridsmith"), t.file("ünï 'b'.gridsmith"));
    let mut b = Book::new();
    let mut s = Store::create(&p, &b, "Ana", "Created").unwrap();
    edit(&mut b, &mut s, &[(0, 0, "both")]);
    std::fs::write(&q, "an older file to replace").unwrap();
    s.save_as(&q).unwrap();
    edit(&mut b, &mut s, &[(0, 0, "only new")]);
    drop(s);
    assert_eq!(Store::open(&p, "x", 0).unwrap().1.text(1, 0, 0), "both");
    assert_eq!(Store::open(&q, "x", 0).unwrap().1.text(1, 0, 0), "only new");
}

#[test]
fn other_files_are_refused() {
    let t = Tmp::new("refuse");
    let p = t.file("a.gridsmith");
    std::fs::write(&p, "hello, this is not a database at all").unwrap();
    assert!(Store::open(&p, "x", 0).is_err());
    std::fs::remove_file(&p).unwrap();
    assert!(Store::open(&p, "x", 0).is_err());
    assert!(!p.exists(), "opening must not create a file");
    rusqlite::Connection::open(&p).unwrap().execute_batch("CREATE TABLE t(x)").unwrap();
    assert!(Store::open(&p, "x", 0).err().unwrap().contains("isn't a Gridsmith"));
}

#[test]
fn one_file_cannot_be_open_twice() {
    let t = Tmp::new("twice");
    let p = t.file("a.gridsmith");
    let mut b = Book::new();
    let mut s = Store::create(&p, &b, "Ana", "Created").unwrap();
    edit(&mut b, &mut s, &[(0, 0, "x")]);
    assert!(Store::open(&p, "Bo", 0).err().unwrap().contains("another window"));
}

#[test]
fn kept_excel_results_are_saved() {
    let t = Tmp::new("kept");
    let p = t.file("a.gridsmith");
    let mut state = Book::new().state;
    let sh = std::sync::Arc::make_mut(&mut state.sheets[0]);
    sh.set(0, 0, Cell::imported("OFFSET(B1,0,0)", Value::text("from Excel"), 0));
    let b = Book::load(state, Styles::default(), 0);
    drop(Store::create(&p, &b, "Ana", "Imported").unwrap());
    assert_eq!(Store::open(&p, "x", 0).unwrap().1.text(1, 0, 0), "from Excel");
}

#[test]
fn closing_leaves_only_the_workbook() {
    let dir = std::env::temp_dir().join(format!("gridsmith-tidy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.gridsmith"), dir.join("b.gridsmith"));
    let mut book = Book::new();
    let mut s = Store::create(&a, &book, "me", "new").unwrap();
    let before = book.apply(&Op::SetCells { sheet: 1, cells: vec![(0, 0, "1".into())] }).unwrap();
    s.save(&before, &book, "edit", None).unwrap();
    s.save_as(&b).unwrap();
    drop(s);
    let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["a.gridsmith", "b.gridsmith"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
