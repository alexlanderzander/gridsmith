mod common;
use common::*;

#[track_caller]
fn check(t: &mut T, cases: &[(&str, &str)]) {
    for (f, want) in cases {
        assert_eq!(&t.eval(f), want, "{f}");
    }
}

#[test]
fn operators_follow_excel() {
    check(
        &mut T::new(),
        &[
            ("=1+2*3", "7"),
            ("=(1+2)*3", "9"),
            ("=-2^2", "4"),
            ("=0-2^2", "-4"),
            ("=2^3^2", "64"),
            ("=2^-1", "0.5"),
            ("=50%", "0.5"),
            ("=10%*200", "20"),
            ("=1&2", "12"),
            ("=1+1&\"x\"", "2x"),
            ("=\"a\"=\"A\"", "TRUE"),
            ("=1=\"1\"", "FALSE"),
            ("=\"5\"+1", "6"),
            ("=TRUE+1", "2"),
            ("=0.1+0.2=0.3", "TRUE"),
            ("=0.5-0.4-0.1", "0"),
            ("=1/0", "#DIV/0!"),
            ("=\"a\"+1", "#VALUE!"),
            ("=\"say \"\"hi\"\"\"", "say \"hi\""),
            ("=--5", "5"),
            ("=0^0", "#NUM!"),
            ("=nothere", "#NAME?"),
            ("=NOPE(1)", "#NAME?"),
        ],
    );
}

#[test]
fn math_and_statistics() {
    let mut t = T::with(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("A4", "4"), ("A5", "text"), ("A7", "TRUE")]);
    check(
        &mut t,
        &[
            ("=SUM(A1:A7)", "10"),
            ("=SUM(A:A)", "10"),
            ("=SUM(1:4)", "10"),
            ("=SUM(A1:A2,A4,10)", "17"),
            ("=SUM(\"3\",TRUE)", "4"),
            ("=AVERAGE(A1:A7)", "2.5"),
            ("=AVERAGE(B1:B5)", "#DIV/0!"),
            ("=COUNT(A1:A7)", "4"),
            ("=COUNTA(A1:A7)", "6"),
            ("=COUNTBLANK(A1:A7)", "1"),
            ("=MIN(A1:A7)", "1"),
            ("=MAX(A1:A7)", "4"),
            ("=MEDIAN(A1:A4)", "2.5"),
            ("=STDEV(A1:A4)", "1.290994449"),
            ("=VAR.P(A1:A4)", "1.25"),
            ("=LARGE(A1:A4,2)", "3"),
            ("=SMALL(A1:A4,5)", "#NUM!"),
            ("=RANK(3,A1:A4)", "2"),
            ("=QUARTILE(A1:A4,1)", "1.75"),
            ("=ROUND(2.5,0)", "3"),
            ("=ROUND(-2.5,0)", "-3"),
            ("=ROUND(2.675,2)", "2.68"),
            ("=ROUND(1234,-2)", "1200"),
            ("=ROUNDUP(1.01,1)", "1.1"),
            ("=ROUNDUP(3,0)", "3"),
            ("=ROUNDDOWN(-1.99,1)", "-1.9"),
            ("=INT(-1.5)", "-2"),
            ("=TRUNC(-1.5)", "-1"),
            ("=MOD(-3,2)", "1"),
            ("=MOD(3,-2)", "-1"),
            ("=CEILING(0.3,0.1)", "0.3"),
            ("=FLOOR(7,3)", "6"),
            ("=SQRT(-1)", "#NUM!"),
            ("=LOG(8,2)", "3"),
            ("=SUMPRODUCT(A1:A4,A1:A4)", "30"),
            ("=SUMPRODUCT((A1:A4>2)*A1:A4)", "7"),
            ("=SUMPRODUCT(--(LEN(A1:A4)=1))", "4"),
            ("=SUM(IF(A1:A4>2,A1:A4))", "7"),
            ("=SUM({1,2;3,4})", "10"),
            ("=A1:A4", "#SPILL!"),
            ("=GCD(12,18)", "6"),
            ("=LCM(4,6)", "12"),
            ("=FACT(5)", "120"),
        ],
    );
}

#[test]
fn logic_and_errors() {
    let mut t = T::with(&[("A1", "=1/0"), ("A2", "5")]);
    check(
        &mut t,
        &[
            ("=IF(A2>3,\"big\",\"small\")", "big"),
            ("=IF(A2>9,\"big\")", "FALSE"),
            ("=IF(FALSE,A1,\"skips the error\")", "skips the error"),
            ("=IF(A2>3,,1)", "0"),
            ("=IFERROR(A1,\"oops\")", "oops"),
            ("=IFNA(A1,\"oops\")", "#DIV/0!"),
            ("=IFNA(NA(),\"none\")", "none"),
            ("=AND(TRUE,A2=5)", "TRUE"),
            ("=OR(FALSE,FALSE)", "FALSE"),
            ("=XOR(TRUE,TRUE)", "FALSE"),
            ("=NOT(FALSE)", "TRUE"),
            ("=IFS(A2<3,\"a\",A2<9,\"b\")", "b"),
            ("=SWITCH(A2,1,\"one\",5,\"five\",\"other\")", "five"),
            ("=SWITCH(A2,1,\"one\",\"other\")", "other"),
            ("=CHOOSE(2,\"x\",\"y\")", "y"),
            ("=ISERROR(A1)", "TRUE"),
            ("=ISNUMBER(A2)", "TRUE"),
            ("=ISBLANK(B9)", "TRUE"),
            ("=B9=0", "TRUE"),
            ("=B9=\"\"", "TRUE"),
            ("=B9", "0"),
            ("=SUM(A1:A2)", "#DIV/0!"),
        ],
    );
}

#[test]
fn text_functions() {
    check(
        &mut T::new(),
        &[
            ("=LEFT(\"hello\",2)", "he"),
            ("=RIGHT(\"hello\",9)", "hello"),
            ("=MID(\"hello\",2,3)", "ell"),
            ("=LEN(\"größe\")", "5"),
            ("=UPPER(\"größe\")", "GRÖSSE"),
            ("=PROPER(\"john o'neil\")", "John O'Neil"),
            ("=TRIM(\"  a   b \")", "a b"),
            ("=FIND(\"l\",\"hello\")", "3"),
            ("=FIND(\"L\",\"hello\")", "#VALUE!"),
            ("=SEARCH(\"L\",\"hello\",4)", "4"),
            ("=SEARCH(\"l?o\",\"hello\")", "3"),
            ("=SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)", "a-b+c"),
            ("=REPLACE(\"abcdef\",2,3,\"X\")", "aXef"),
            ("=TEXTJOIN(\", \",TRUE,\"a\",\"\",\"b\")", "a, b"),
            ("=CONCAT(\"a\",1,TRUE)", "a1TRUE"),
            ("=REPT(\"ab\",3)", "ababab"),
            ("=REPT(\"ab\",1000000)", "#VALUE!"),
            ("=TEXT(1234.5,\"#,##0.00\")", "1,234.50"),
            ("=TEXT(DATE(2024,12,24),\"dddd\")", "Tuesday"),
            ("=VALUE(\"$1,000\")", "1000"),
            ("=EXACT(\"a\",\"A\")", "FALSE"),
            ("=CHAR(65)&CODE(\"A\")", "A65"),
        ],
    );
}

#[test]
fn dates() {
    check(
        &mut T::new(),
        &[
            ("=DATE(2024,2,29)", "2024-02-29"),
            ("=DATE(2024,13,1)", "2025-01-01"),
            ("=YEAR(\"2024-05-06\")", "2024"),
            ("=EDATE(DATE(2024,1,31),1)", "2024-02-29"),
            ("=EOMONTH(DATE(2023,2,1),0)", "2023-02-28"),
            ("=DATE(2024,3,1)-DATE(2024,2,1)", "29"),
            ("=DATEDIF(DATE(2000,5,20),DATE(2024,5,19),\"Y\")", "23"),
            ("=WEEKDAY(DATE(2024,1,1))", "2"),
            ("=WEEKDAY(DATE(2024,1,1),2)", "1"),
            ("=ISOWEEKNUM(DATE(2021,1,3))", "53"),
            ("=WEEKNUM(DATE(2024,1,7))", "2"),
            ("=NETWORKDAYS(DATE(2024,1,1),DATE(2024,1,31))", "23"),
            ("=WORKDAY(DATE(2024,1,5),1)", "2024-01-08"),
            ("=HOUR(TIME(13,45,10))", "13"),
            ("=MINUTE(TIME(13,45,10))", "45"),
            ("=DAY(-1)", "#NUM!"),
        ],
    );
    let mut t = T::new();
    assert_ne!(t.eval("=TODAY()"), "0");
}

#[test]
fn lookups() {
    let mut t = T::with(&[
        ("A1", "apple"), ("B1", "10"), ("C1", "red"),
        ("A2", "banana"), ("B2", "20"), ("C2", "yellow"),
        ("A3", "cherry"), ("B3", "30"), ("C3", "dark red"),
        ("E1", "0"), ("F1", "low"), ("E2", "50"), ("F2", "mid"), ("E3", "80"), ("F3", "high"),
    ]);
    check(
        &mut t,
        &[
            ("=VLOOKUP(\"Banana\",A1:C3,3,FALSE)", "yellow"),
            ("=VLOOKUP(\"b*\",A1:C3,2,FALSE)", "20"),
            ("=VLOOKUP(\"zzz\",A1:C3,2,FALSE)", "#N/A"),
            ("=VLOOKUP(\"apple\",A1:C3,4,FALSE)", "#REF!"),
            ("=VLOOKUP(79,E1:F3,2)", "mid"),
            ("=VLOOKUP(-1,E1:F3,2,TRUE)", "#N/A"),
            ("=VLOOKUP(\"cherry\",A:C,2,0)", "30"),
            ("=HLOOKUP(\"apple\",A1:C3,2,FALSE)", "banana"),
            ("=MATCH(\"cherry\",A1:A3,0)", "3"),
            ("=MATCH(60,E1:E3)", "2"),
            ("=INDEX(B1:B3,2)", "20"),
            ("=INDEX(A1:C3,3,3)", "dark red"),
            ("=INDEX(A1:C1,2)", "10"),
            ("=INDEX(A1:C3,9,1)", "#REF!"),
            ("=SUM(INDEX(A1:C3,0,2))", "60"),
            ("=INDEX(C1:C3,MATCH(\"banana\",A1:A3,0))", "yellow"),
            ("=XLOOKUP(\"cherry\",A1:A3,B1:B3)", "30"),
            ("=XLOOKUP(\"zzz\",A1:A3,B1:B3,\"none\")", "none"),
            ("=XLOOKUP(60,E1:E3,F1:F3,,-1)", "mid"),
            ("=XLOOKUP(60,E1:E3,F1:F3,,1)", "high"),
            ("=LOOKUP(85,E1:E3,F1:F3)", "high"),
            ("=ROW(C3)&COLUMN(C3)", "33"),
            ("=ROWS(A1:C3)*COLUMNS(A1:C3)", "9"),
        ],
    );
}

#[test]
fn conditional_totals() {
    let mut t = T::with(&[
        ("A1", "north"), ("B1", "10"), ("C1", "2024-01-05"),
        ("A2", "south"), ("B2", "20"), ("C2", "2024-02-05"),
        ("A3", "North"), ("B3", "30"), ("C3", "2024-03-05"),
        ("A4", ""), ("B4", "40"),
    ]);
    check(
        &mut t,
        &[
            ("=SUMIF(A1:A4,\"north\",B1:B4)", "40"),
            ("=SUMIF(B1:B4,\">15\")", "90"),
            ("=SUMIF(A:A,\"n*\",B:B)", "40"),
            ("=SUMIF(A:A,\"<>north\",B:B)", "60"),
            ("=COUNTIF(A1:A4,\"\")", "1"),
            ("=COUNTIF(B1:B4,20)", "1"),
            ("=COUNTIF(B1:B4,\"<=\"&B2)", "2"),
            ("=SUMIFS(B1:B4,A1:A4,\"north\",B1:B4,\">10\")", "30"),
            ("=SUMIFS(B:B,C:C,\">=2024-02-01\")", "50"),
            ("=COUNTIFS(A1:A4,\"north\",C1:C4,\"<\"&DATE(2024,2,1))", "1"),
            ("=AVERAGEIF(A1:A4,\"north\",B1:B4)", "20"),
            ("=AVERAGEIFS(B1:B4,A1:A4,\"west\")", "#DIV/0!"),
            ("=MAXIFS(B1:B4,A1:A4,\"north\")", "30"),
            ("=SUMIFS(B1:B4,A1:A3,\"north\")", "#VALUE!"),
        ],
    );
}

#[test]
fn money() {
    check(
        &mut T::new(),
        &[
            ("=PMT(5%/12,360,200000)", "-1,073.64"),
            ("=FV(6%/12,10,-200,-500,1)", "2,581.40"),
            ("=PV(8%/12,240,500)", "-59,777.15"),
            ("=NPV(10%,-10000,3000,4200,6800)", "1,188.44"),
            ("=IRR({-70000,12000,15000,18000,21000,26000})", "8.66%"),
            ("=ROUND(NPER(1%,-100,-1000,10000,1),4)", "59.6739"),
        ],
    );
}

#[test]
fn subtotals_are_not_double_counted() {
    let mut t = T::with(&[("A1", "1"), ("A2", "2"), ("A3", "=SUBTOTAL(9,A1:A2)"), ("A4", "5")]);
    check(&mut t, &[("=SUBTOTAL(9,A1:A4)", "8"), ("=SUBTOTAL(103,A1:A4)", "3")]);
}

#[test]
fn bad_formulas_are_refused_with_a_reason() {
    let mut t = T::with(&[("A1", "7")]);
    for f in ["=1+", "=*2", "=SUM(1 2)", "=\"abc", "=A1 B1", "=)", "=[Book2]Sheet1!A1", "=(1,2)"] {
        let e = t.try_set(1, "A1", f).unwrap_err();
        assert!(e.starts_with("There's a problem with this formula"), "{f}: {e}");
        assert_eq!(t.get("A1"), "7");
    }
    // Missing brackets at the end are added, as in Excel; names and references are tidied.
    t.set("B1", "=sum(a1,round(2.4;0)");
    assert_eq!((t.input("B1"), t.get("B1")), ("=SUM(A1,ROUND(2.4,0))".into(), "9".into()));
}

#[test]
fn hostile_formulas_do_not_crash() {
    let mut t = T::new();
    let deep = format!("={}1{}", "(".repeat(4000), ")".repeat(4000));
    assert!(t.try_set(1, "A1", &deep).is_err());
    assert!(t.try_set(1, "A1", &format!("={}1", "-".repeat(8000))).is_err());
    assert!(t.try_set(1, "A1", &format!("=1{}", "+1".repeat(4000))).is_err());
    t.set("A1", &format!("=1{}", "+1".repeat(200)));
    assert_eq!(t.get("A1"), "201");
    let pieces = ["A1", "1", "\"", "(", ")", ",", "SUM(", "+", "-", "^", "%", ":", "$", "!", "'", "#REF!", "{", "}", ";", "é", "&", " ", "IF("];
    let mut x = 12345u64;
    for _ in 0..20000 {
        let mut f = String::from("=");
        for _ in 0..8 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            f.push_str(pieces[(x >> 33) as usize % pieces.len()]);
        }
        let _ = t.try_set(1, "B2", &f);
    }
}
