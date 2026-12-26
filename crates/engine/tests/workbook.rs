mod common;
use common::*;
use gridsmith_engine::book::diff;
use gridsmith_engine::*;

#[test]
fn edits_flow_through_chains() {
    let mut t = T::with(&[("A1", "1"), ("A2", "=A1*2"), ("A3", "=A2*2"), ("B1", "=SUM(A1:A3)")]);
    assert_eq!(t.get("B1"), "7");
    t.set("A1", "10");
    assert_eq!((t.get("A3"), t.get("B1")), ("40".into(), "70".into()));
    t.set("A2", "0");
    assert_eq!(t.get("B1"), "10");
}

#[test]
fn circular_references_are_reported_and_recover() {
    let mut t = T::with(&[("A1", "=B1+1"), ("B1", "=A1+1"), ("C1", "=A1")]);
    assert_eq!((t.get("A1"), t.get("C1")), ("#CIRC!".into(), "#CIRC!".into()));
    t.set("B1", "5");
    assert_eq!((t.get("A1"), t.get("C1")), ("6".into(), "6".into()));
    t.set("D1", "=SUM(D:D)");
    assert_eq!(t.get("D1"), "#CIRC!");
}

#[test]
fn long_chains_do_not_overflow() {
    let mut t = T::new();
    let mut cells = vec![(0, 0, "1".to_string())];
    cells.extend((1..100_000u32).map(|r| (r, 0, format!("=A{r}+1"))));
    t.op(Op::SetCells { sheet: 1, cells });
    assert_eq!(t.get("A100000"), "100000");
    t.set("A1", "2");
    assert_eq!(t.get("A100000"), "100001");
}

#[test]
fn undo_and_redo_restore_everything() {
    let mut t = T::with(&[("A1", "1"), ("B1", "=A1+1")]);
    t.set("A1", "5");
    t.op(Op::InsertRows { sheet: 1, at: 0, count: 2 });
    assert_eq!((t.get("B3"), t.input("B3")), ("6".into(), "=A3+1".into()));
    t.0.undo().unwrap();
    assert_eq!((t.get("B1"), t.input("B1")), ("6".into(), "=A1+1".into()));
    t.0.undo().unwrap();
    assert_eq!(t.get("B1"), "2");
    // Dependencies still work after undo.
    t.0.redo().unwrap();
    assert_eq!(t.get("B1"), "6");
    t.set("A1", "7");
    assert_eq!(t.get("B1"), "8");
    assert!(t.0.redo().is_none());
}

#[test]
fn inserting_and_deleting_rows_adjusts_formulas() {
    let mut t = T::with(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("C1", "=SUM(A1:A3)"), ("C2", "=A2"), ("C3", "=$A$3")]);
    t.op(Op::InsertRows { sheet: 1, at: 1, count: 1 });
    assert_eq!(t.input("C1"), "=SUM(A1:A4)");
    assert_eq!(t.input("C4"), "=$A$4");
    t.op(Op::DeleteRows { sheet: 1, at: 2, count: 1 }); // removes the old A2
    assert_eq!((t.input("C1"), t.get("C1")), ("=SUM(A1:A3)".into(), "4".into()));
    t.set("D1", "=A3");
    t.op(Op::DeleteRows { sheet: 1, at: 2, count: 1 });
    assert_eq!((t.input("D1"), t.get("D1")), ("=#REF!".into(), "#REF!".into()));
    assert_eq!(t.input("C1"), "=SUM(A1:A2)");
}

#[test]
fn deleting_columns_updates_other_sheets() {
    let mut t = T::with(&[("B1", "5"), ("C1", "6")]);
    t.op(Op::AddSheet { name: Some("My Data".into()), index: None });
    t.set_on(2, "A1", "=Sheet1!C1+SUM(Sheet1!B:C)");
    t.op(Op::DeleteCols { sheet: 1, at: 0, count: 1 });
    assert_eq!(t.0.input(2, 0, 0), "=Sheet1!B1+SUM(Sheet1!A:B)");
    assert_eq!(t.get_on(2, "A1"), "17");
    t.set("D1", "='My Data'!A1");
    t.op(Op::RenameSheet { sheet: 2, name: "It's new".into() });
    assert_eq!((t.input("D1"), t.get("D1")), ("='It''s new'!A1".into(), "17".into()));
    t.op(Op::DeleteSheet { sheet: 2 });
    assert_eq!(t.get("D1"), "#REF!");
}

#[test]
fn copy_adjusts_and_cut_preserves() {
    let mut t = T::with(&[("A1", "1"), ("A2", "2"), ("B1", "=A1*$A$2"), ("D9", "=B1")]);
    t.op(Op::Paste { from_sheet: 1, from: rng("B1"), sheet: 1, to: rng("B2:B3"), cut: false, values_only: false });
    assert_eq!((t.input("B2"), t.input("B3")), ("=A2*$A$2".into(), "=A3*$A$2".into()));
    t.op(Op::Paste { from_sheet: 1, from: rng("B1"), sheet: 1, to: rng("C5"), cut: true, values_only: false });
    assert_eq!((t.input("C5"), t.input("D9"), t.get("B1")), ("=A1*$A$2".into(), "=C5".into(), "".into()));
    t.op(Op::Paste { from_sheet: 1, from: rng("A1:A2"), sheet: 1, to: rng("F1"), cut: true, values_only: false });
    assert_eq!((t.input("C5"), t.get("C5")), ("=F1*$F$2".into(), "2".into()));
    t.set("G2", "=A2");
    t.op(Op::Paste { from_sheet: 1, from: rng("G2"), sheet: 1, to: rng("E2"), cut: false, values_only: false });
    assert_eq!((t.input("E2"), t.get("E2")), ("=#REF!".into(), "#REF!".into()));
    t.op(Op::Paste { from_sheet: 1, from: rng("C5"), sheet: 1, to: rng("H1"), cut: false, values_only: true });
    assert_eq!(t.input("H1"), "2");
}

#[test]
fn cutting_to_another_sheet_keeps_links() {
    let mut t = T::with(&[("A1", "3"), ("A2", "=A1*2"), ("B1", "=A2"), ("B2", "=C9")]);
    t.op(Op::AddSheet { name: None, index: None });
    t.set("C9", "8");
    t.op(Op::Paste { from_sheet: 1, from: rng("A2:B2"), sheet: 2, to: rng("A1"), cut: true, values_only: false });
    assert_eq!(t.0.input(2, 0, 0), "=Sheet1!A1*2");
    assert_eq!(t.0.input(2, 0, 1), "=Sheet1!C9");
    assert_eq!((t.input("B1"), t.get("B1")), ("=Sheet2!A1".into(), "6".into()));
}

#[test]
fn fill_continues_series() {
    let mut t = T::with(&[
        ("A1", "1"), ("A2", "3"), ("B1", "2024-01-30"), ("C1", "Mon"), ("D1", "Week 09"), ("E1", "=A1*2"), ("F1", "7"),
    ]);
    t.op(Op::Fill { sheet: 1, from: rng("A1:A2"), to: rng("A1:A5") });
    assert_eq!(t.get("A5"), "9");
    t.op(Op::Fill { sheet: 1, from: rng("B1:F1"), to: rng("B1:F4") });
    assert_eq!(t.get("B4"), "2024-02-02");
    assert_eq!(t.get("C4"), "Thu");
    assert_eq!(t.get("D4"), "Week 12");
    assert_eq!((t.input("E4"), t.get("E4")), ("=A4*2".into(), "14".into()));
    assert_eq!(t.get("F4"), "7");
    t.set("H10", "10");
    t.set("H11", "20");
    t.op(Op::Fill { sheet: 1, from: rng("H10:H11"), to: rng("H8:H11") });
    assert_eq!((t.get("H9"), t.get("H8")), ("0".into(), "-10".into()));
}

#[test]
fn sorting_moves_whole_rows() {
    let mut t = T::with(&[
        ("A1", "pear"), ("B1", "3"), ("C1", "=B1*2"), ("A2", "Apple"), ("B2", "1"), ("C2", "=B2*2"), ("B3", "9"),
    ]);
    t.op(Op::Sort { sheet: 1, range: rng("A1:C3"), col: 0, ascending: true });
    assert_eq!((t.get("A1"), t.get("C1"), t.input("C1")), ("Apple".into(), "2".into(), "=B1*2".into()));
    assert_eq!((t.get("A3"), t.get("B3")), ("".into(), "9".into()));
}

#[test]
fn formatting() {
    let mut t = T::with(&[("A1", "50%"), ("A2", "$1,200.50"), ("A3", "=A2*2"), ("A4", "00123")]);
    assert_eq!((t.get("A1"), t.input("A1")), ("50%".into(), "50%".into()));
    assert_eq!((t.get("A2"), t.input("A2")), ("$1,200.50".into(), "1200.5".into()));
    assert_eq!(t.get("A3"), "$2,401.00");
    let patch = |j: &str| serde_json::from_str(j).unwrap();
    t.op(Op::SetStyle { sheet: 1, range: rng("B1:B1048576"), patch: patch(r##"{"bold":true,"num_fmt":"0.0"}"##) });
    t.set("B7", "2");
    assert_eq!(t.get("B7"), "2.0");
    t.op(Op::SetStyle { sheet: 1, range: rng("C1"), patch: patch(r##"{"num_fmt":"@"}"##) });
    t.set("C1", "00123");
    assert_eq!((t.get("C1"), t.input("C1")), ("00123".into(), "00123".into()));
    assert!(t.0.apply(&Op::SetStyle { sheet: 1, range: rng("A1"), patch: patch(r#"{"nope":1}"#) }).is_err());
    assert!(t.0.apply(&Op::SetStyle { sheet: 1, range: rng("A1"), patch: patch(r#"{"size":-4}"#) }).is_err());
}

#[test]
fn merge_keeps_only_the_first_cell() {
    let mut t = T::with(&[("A1", "x"), ("B1", "y"), ("C1", "=B1&\"!\"")]);
    t.op(Op::Merge { sheet: 1, range: rng("A1:B2") });
    assert_eq!((t.get("B1"), t.get("C1")), ("".into(), "!".into()));
    t.op(Op::InsertRows { sheet: 1, at: 1, count: 1 });
    assert_eq!(t.0.state.sheets[0].merges, vec![rng("A1:B3")]);
}

#[test]
fn unsupported_formulas_keep_excels_result_until_inputs_change() {
    let mut t = T::with(&[("A1", "1")]);
    let mut state = t.0.state.clone();
    let s = std::sync::Arc::make_mut(&mut state.sheets[0]);
    s.set(0, 1, Cell::imported("OFFSET(A1,0,0)", Value::Number(1.0), 0));
    s.set(0, 2, Cell::formula("B1+1", 0));
    t.0 = Book::load(state, Default::default(), 0);
    assert_eq!((t.get("B1"), t.get("C1")), ("1".into(), "2".into()));
    t.set("E5", "unrelated");
    assert_eq!(t.get("B1"), "1");
    t.set("A1", "2");
    assert_eq!((t.get("B1"), t.get("C1")), ("#NAME?".into(), "#NAME?".into()));
}

#[test]
fn diff_reports_only_real_changes() {
    let mut t = T::with(&[("A1", "1"), ("A2", "=A1"), ("A3", "x")]);
    let before = t.0.apply(&Op::SetCells { sheet: 1, cells: vec![(0, 0, "2".into()), (2, 0, "x".into())] }).unwrap();
    let d = diff(&before, &t.0.state);
    assert_eq!(d.len(), 1, "a recalculated formula or an identical value is not an edit");
    assert_eq!((d[0].row, d[0].col), (0, 0));
}

#[test]
fn failed_operations_change_nothing() {
    let mut t = T::with(&[("A1", "1")]);
    let bad = Op::SetCells { sheet: 1, cells: vec![(0, 0, "9".into()), (1, 0, "=1+".into())] };
    assert!(t.0.apply(&bad).is_err());
    assert_eq!(t.get("A1"), "1");
    for op in [
        Op::DeleteSheet { sheet: 1 },
        Op::RenameSheet { sheet: 1, name: "a/b".into() },
        Op::AddSheet { name: Some("SHEET1".into()), index: None },
        Op::DeleteRows { sheet: 1, at: 5, count: u32::MAX },
        Op::Paste { from_sheet: 1, from: rng("A1:B2"), sheet: 1, to: rng("XFD1"), cut: false, values_only: false },
    ] {
        assert!(t.0.apply(&op).is_err(), "{op:?}");
    }
}

/// After any mix of edits, updating incrementally must give the same results as recalculating everything.
#[test]
fn incremental_recalculation_matches_full() {
    let mut x = 99u64;
    let mut rnd = |n: u64| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) % n
    };
    let mut t = T::new();
    for step in 0..3000 {
        let (r, c) = (rnd(12) as u32, rnd(6) as u32);
        let a = |r: u64, c: u64| addr::cell_name(r as u32, c as u32);
        let cell = a(rnd(12), rnd(6));
        let text = match rnd(8) {
            0..=2 => rnd(100).to_string(),
            3 => String::new(),
            4 => format!("={cell}+1"),
            5 => format!("=SUM({}:{})", cell, a(rnd(12), rnd(6))),
            6 => format!("=IFERROR({cell}*{},-1)", a(rnd(12), rnd(6))),
            _ => format!("=COUNTIF(A1:F12,\">{}\")", rnd(50)),
        };
        match rnd(30) {
            0 => drop(t.0.apply(&Op::InsertRows { sheet: 1, at: r, count: 1 })),
            1 => drop(t.0.apply(&Op::DeleteRows { sheet: 1, at: r, count: 1 })),
            2 => drop(t.0.apply(&Op::DeleteCols { sheet: 1, at: c, count: 1 })),
            3 => drop(t.0.undo()),
            4 => drop(t.0.redo()),
            5 => {
                let to = Range::cell(rnd(12) as u32, rnd(6) as u32);
                let cut = rnd(2) == 0;
                drop(t.0.apply(&Op::Paste { from_sheet: 1, from: Range::new(r, c, r + 1, c), sheet: 1, to, cut, values_only: false }));
            }
            _ => t.op(Op::SetCells { sheet: 1, cells: vec![(r, c, text)] }),
        }
        let shown = |b: &Book| -> Vec<(u32, u32, String)> {
            b.view(1, Range::new(0, 0, 99, 99)).into_iter().map(|v| (v.r, v.c, v.t)).collect()
        };
        let fresh = Book::load(t.0.state.clone(), t.0.styles.clone(), 0);
        assert_eq!(shown(&t.0), shown(&fresh), "step {step}");
    }
}

#[test]
fn stats_and_find() {
    let t = T::with(&[("A1", "5"), ("A2", "abc"), ("B1", "=A1*3")]);
    let s = t.0.stats(1, &[rng("A1:B2")]);
    assert_eq!((s.count, s.numbers, s.sum, s.max), (3, 2, 20.0, 15.0));
    assert_eq!(t.0.find(1, "ABC", 10), vec![(1, 0)]);
    assert_eq!(t.0.find(1, "a1", 10), vec![(0, 1)]);
}

#[test]
fn ctrl_arrow_and_region() {
    let t = T::with(&[("B2", "1"), ("B3", "2"), ("B4", "3"), ("B8", "4"), ("C3", "x")]);
    let b = &t.0;
    assert_eq!(b.edge(1, 1, 1, 1, 0), (3, 1));
    assert_eq!(b.edge(1, 3, 1, 1, 0), (7, 1));
    assert_eq!(b.edge(1, 7, 1, 1, 0), (1_048_575, 1));
    assert_eq!(b.edge(1, 7, 1, -1, 0), (3, 1));
    assert_eq!(b.edge(1, 0, 0, 0, 1), (0, 16383));
    assert_eq!(b.edge(1, 0, 0, -1, 0), (0, 0));
    assert_eq!(b.region(1, 2, 1), rng("B2:C4"));
    assert_eq!(b.region(1, 20, 20), Range::cell(20, 20));
}

#[test]
fn batches_are_all_or_nothing_and_undo_together() {
    let mut t = T::with(&[("A1", "1"), ("B1", "=A1")]);
    let set = |r, v: &str| Op::SetCells { sheet: 1, cells: vec![(r, 0, v.into())] };
    assert!(t.0.apply(&Op::Batch { ops: vec![set(0, "5"), set(1, "=1+")] }).is_err());
    assert_eq!((t.get("A1"), t.get("B1")), ("1".into(), "1".into()));
    t.set("A1", "2");
    assert_eq!(t.get("B1"), "2");
    t.op(Op::Batch { ops: vec![set(0, "7"), set(1, "8")] });
    t.op(Op::SetColWidth { sheet: 1, from: 0, to: 0, width: 90.0 });
    t.0.join_last();
    t.0.undo();
    assert_eq!((t.get("A1"), t.get("A2"), t.get("B1")), ("2".into(), "".into(), "2".into()));
    assert!(t.0.state.sheets[0].col_widths.is_empty());
}

#[test]
fn replacing_text() {
    let t = T::with(&[("A1", "Foo food"), ("A2", "=SUM(B1:B2)"), ("A3", "x")]);
    assert_eq!(t.0.replacements(1, "FOO", "ba", None), vec![(0, 0, "ba bad".into())]);
    assert_eq!(t.0.replacements(1, "b1", "C1", Some((1, 0))), vec![(1, 0, "=SUM(C1:B2)".into())]);
}

#[test]
fn german_regional_settings() {
    use gridsmith_engine::{region, Region};
    region::set(Region { decimal: ',', group: '.', day_first: true });
    let mut t = T::with(&[]);
    let mut typed = |cells: &[(u32, u32, &str)]| {
        let op = Op::SetCells { sheet: 1, cells: cells.iter().map(|(r, c, s)| (*r, *c, s.to_string())).collect() };
        let op = t.0.neutral_op(op);
        t.0.apply(&op).unwrap();
    };
    typed(&[(0, 0, "1.234,5"), (0, 1, "=ROUND(A1*1,1;1)"), (0, 2, "=\"Summe: \"&A1"), (0, 3, "=TEXT(A1;\"#.##0,00\")")]);
    typed(&[(1, 0, "14/03/2024"), (1, 1, "1.5"), (1, 2, "2,5"), (1, 3, "=COUNTIF(A1:C2;\">2,4\")"), (1, 4, "=\"1,5\"+1")]);
    let shown: Vec<String> = ["A1", "B1", "C1", "D1", "A2", "B2", "C2", "D2", "E2"].iter().map(|c| t.get(c)).collect();
    assert_eq!(shown, ["1.234,50", "1.358,00", "Summe: 1234,5", "1.234,50", "14/03/2024", "1.5", "2,5", "4", "2,5"]);
    assert_eq!(t.0.local_input(1, 0, 1), "=ROUND(A1*1,1;1)");
    assert_eq!(t.0.input(1, 0, 1), "=ROUND(A1*1.1,1)");
    assert_eq!(t.0.local_input(1, 1, 1), "1.5");
}

#[test]
fn filling_names_and_numbered_text_from_several_cells() {
    let mut t = T::with(&[("A1", "Jan"), ("A2", "Feb"), ("B1", "Week 1"), ("B2", "Week 3"), ("C1", "Friday"), ("C2", "Thursday"), ("D1", "Jan"), ("D2", "x")]);
    t.op(Op::Fill { sheet: 1, from: Range::new(0, 0, 1, 3), to: Range::new(0, 0, 4, 3) });
    let col = |c: &str| (3..=5).map(|r| t.get(&format!("{c}{r}"))).collect::<Vec<_>>();
    assert_eq!(col("A"), ["Mar", "Apr", "May"]);
    assert_eq!(col("B"), ["Week 5", "Week 7", "Week 9"]);
    assert_eq!(col("C"), ["Wednesday", "Tuesday", "Monday"]);
    assert_eq!(col("D"), ["Jan", "x", "Jan"]);
}
