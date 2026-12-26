import { describe, expect, test } from "bun:test";
import { Axis } from "./axis";
import { fromTsv, toTsv } from "./clip";
import { changeDecimals } from "./numfmt";
import { canPointAt, cycleAbsolute, enclosingCall, findRefs, MAX_COLS, MAX_ROWS, parseRange, quoteSheet, rangeName } from "./refs";

test("axis positions with custom and hidden sizes", () => {
  const a = new Axis(1000, 20, { 2: 50, 5: 0, 6: 0 });
  expect([a.pos(0), a.pos(2), a.pos(3), a.pos(7)]).toEqual([0, 40, 90, 130]);
  expect([a.at(0), a.at(39), a.at(40), a.at(89), a.at(90)]).toEqual([0, 1, 2, 2, 3]);
  expect(a.at(130)).toBe(7); // skips the hidden rows
  expect([a.visible(5, 1), a.visible(6, -1)]).toEqual([7, 4]);
  for (let i = 0; i < 1000; i++) if (a.size(i)) expect(a.at(a.pos(i))).toBe(i);
});

test("ranges", () => {
  expect(parseRange("$B$3:a1")).toEqual({ r0: 0, c0: 0, r1: 2, c1: 1 });
  expect(parseRange("B:C")).toEqual({ r0: 0, c0: 1, r1: MAX_ROWS - 1, c1: 2 });
  expect(parseRange("2:3")).toEqual({ r0: 1, c0: 0, r1: 2, c1: MAX_COLS - 1 });
  for (const bad of ["", "A", "7", "A0", "XFE1", "A1:B", "A1:B2:C3", "hello"]) expect(parseRange(bad)).toBeNull();
  for (const s of ["A1", "A1:C4", "B:D", "4:9"]) expect(rangeName(parseRange(s)!)).toBe(s);
  expect([quoteSheet("Data"), quoteSheet("It's"), quoteSheet("A1"), quoteSheet("Q")]).toEqual(["Data", "'It''s'", "'A1'", "'Q'"]);
});

describe("formula editing", () => {
  const names = (f: string) => findRefs(f).map((t) => f.slice(t.start, t.end));
  test("finds references", () => {
    expect(names('=SUM(A1:B2,"C3",Sheet2!$D$4)+LOG10(E5)')).toEqual(["A1:B2", "Sheet2!$D$4", "E5"]);
    expect(names("='My ''x'' data'!A:A*2+X1Y")).toEqual(["'My ''x'' data'!A:A"]);
    expect(findRefs("='My ''x'' data'!A1")[0].sheet).toBe("My 'x' data");
    expect(names("A1")).toEqual([]);
  });
  test("knows when clicking inserts a reference", () => {
    expect(canPointAt("=", 1)).toBe(true);
    expect(canPointAt("=SUM(", 5)).toBe(true);
    expect(canPointAt("=A1", 3)).toBe(false);
    expect(canPointAt('="a,', 4)).toBe(false);
    expect(canPointAt("=1+B2", 3)).toBe(false);
    expect(canPointAt("hello(", 6)).toBe(false);
  });
  test("F4 cycles through absolute styles", () => {
    let t = "=A1+1";
    const seen = [];
    for (let i = 0; i < 4; i++) seen.push((t = cycleAbsolute(t, 2)!.text));
    expect(seen).toEqual(["=$A$1+1", "=A$1+1", "=$A1+1", "=A1+1"]);
    expect(cycleAbsolute("=SUM(A1:B2)", 7)!.text).toBe("=SUM($A$1:$B$2)");
    expect(cycleAbsolute("=1+2", 2)).toBeNull();
  });
  test("argument position", () => {
    expect(enclosingCall('=IF(SUM(1,2),"a,b(",', 20)).toEqual({ name: "IF", arg: 2 });
    expect(enclosingCall("=(1+2", 5)).toBeNull();
  });
});

test("decimals", () => {
  expect(changeDecimals("General", 1, "3.5")).toBe("0.00");
  expect(changeDecimals("0", 1, "")).toBe("0.0");
  expect(changeDecimals("#,##0.00", -1, "")).toBe("#,##0.0");
  expect(changeDecimals("0.0%", -1, "")).toBe("0%");
  expect(changeDecimals("$#,##0;($#,##0)", 1, "")).toBe("$#,##0.0;($#,##0.0)");
});

test("clipboard text", () => {
  const rows = [["a", 'say "hi"'], ["line\nbreak", ""], ["", "x"]];
  expect(fromTsv(toTsv(rows))).toEqual(rows);
  expect(fromTsv("1\t2\r\n3\t4\r\n")).toEqual([["1", "2"], ["3", "4"]]);
  expect(fromTsv('"unclosed\tb')).toEqual([['"unclosed', "b"]]);
  expect(fromTsv('5" pipe\tb')).toEqual([['5" pipe', "b"]]);
});
