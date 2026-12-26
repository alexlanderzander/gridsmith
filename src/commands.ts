/** Everything the ribbon, menus and keyboard shortcuts can do to the workbook. */

import { invoke } from "@tauri-apps/api/core";
import { type Op, type Style, book } from "./book";
import { fromTsv, toHtml, toTsv } from "./clip";
import type { Editor } from "./editor";
import type { Grid } from "./grid";
import { changeDecimals } from "./numfmt";
import { MAX_COLS, MAX_ROWS, type Range, cellRange, contains, fullCols, fullRows, isCell, parseRange, range, rangeName } from "./refs";
import { ask, problem, toast } from "./ui";

export class Commands {
  /** What was last copied here, so formulas and formats survive a paste. */
  private clip: { sheet: number; range: Range; cut: boolean; text: string } | null = null;
  painting: Style | null = null;

  constructor(
    readonly grid: Grid,
    readonly editor: Editor,
  ) {}

  /** Finishes any typing first; false if what was typed isn't valid. */
  private ready = () => this.editor.commit();

  async run(op: Op, join = false): Promise<boolean> {
    if (!(await this.ready())) return false;
    try {
      await book.apply(op, join);
      return true;
    } catch (e) {
      await problem(e);
      return false;
    }
  }
  private batch(ops: Op[], join = false) {
    return ops.length === 1 ? this.run(ops[0], join) : ops.length ? this.run({ op: "batch", ops }, join) : Promise.resolve(false);
  }
  private get sheet() {
    return book.active;
  }

  async step(kind: "undo" | "redo") {
    if (this.editor.editing) return this.editor.cancel();
    this.grid.ants = null;
    await book.step(kind).catch(problem);
  }

  // --- formatting ---

  async style(patch: Partial<Style>) {
    const ops = this.grid.ranges.map((g) => ({ op: "set_style", sheet: this.sheet, range: g, patch }));
    if ((await this.batch(ops)) && ("size" in patch || "wrap" in patch || "font" in patch)) await this.growRows();
  }

  toggle(key: "bold" | "italic" | "underline" | "strike" | "wrap") {
    return this.style({ [key]: !this.grid.styleAt(...this.grid.active)[key] });
  }

  border(kind: string, style = "thin", color = "#000000") {
    const ops = this.grid.ranges.map((g) => ({ op: "set_borders", sheet: this.sheet, range: g, kind, border: { style, color } }));
    return this.batch(ops);
  }

  fontSize(by: 1 | -1) {
    const sizes = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];
    const now = this.grid.styleAt(...this.grid.active).size;
    const next = by > 0 ? sizes.find((s) => s > now) : sizes.findLast((s) => s < now);
    return next ? this.style({ size: next }) : Promise.resolve();
  }

  decimals(by: 1 | -1) {
    const [r, c] = this.grid.active;
    return this.style({ num_fmt: changeDecimals(this.grid.styleAt(r, c).num_fmt, by, this.grid.cell(r, c)?.t ?? "") });
  }

  paint() {
    this.painting = this.painting ? null : this.grid.styleAt(...this.grid.active);
    if (this.painting) toast("Select the cells to copy this formatting to");
  }

  async toggleMerge() {
    const g = this.grid.current;
    if (book.sheet.merges.some((m) => contains(g, m.r0, m.c0))) return this.run({ op: "unmerge", sheet: this.sheet, range: g });
    const filled = (await this.view(g)).filter((c) => c.t && !(c.r === g.r0 && c.c === g.c0));
    const ops: Op[] = [
      { op: "merge", sheet: this.sheet, range: g },
      { op: "set_style", sheet: this.sheet, range: cellRange(g.r0, g.c0), patch: { align: "center" } },
    ];
    if ((await this.batch(ops)) && filled.length) toast("Only the top-left value was kept. Press Ctrl+Z to undo.");
    this.grid.selectRange(g, false);
    return true;
  }

  private view(g: Range) {
    const [rows, cols] = book.sheet.used;
    if (g.r0 >= rows || g.c0 >= cols) return Promise.resolve([]);
    return book.view(this.sheet, [{ ...g, r1: Math.min(g.r1, rows - 1), c1: Math.min(g.c1, cols - 1) }]);
  }

  /** Makes rows tall enough for bigger or wrapped text, as part of the same undo step. */
  private async growRows() {
    const s = book.sheet;
    const g = this.grid.current;
    if (fullCols(g) || g.r1 - g.r0 > 2000) return;
    const need = new Map<number, number>();
    for (const c of await this.view({ ...g, c0: 0, c1: MAX_COLS - 1 })) {
      if (book.mergeAt(s, c.r, c.c)) continue;
      need.set(c.r, Math.max(need.get(c.r) ?? 20, this.grid.textHeight(c, s.cols.size(c.c))));
    }
    const ops = [...need].filter(([r, size]) => s.rows.size(r) && size !== s.rows.size(r) && (size > s.rows.size(r) || s.row_heights[r]));
    await this.batch(ops.map(([r, height]) => ({ op: "set_row_height", sheet: this.sheet, from: r, to: r, height })), true);
  }

  async autofit(kind: "row" | "col", from: number, to: number) {
    const s = book.sheet;
    const g = kind === "col" ? range(0, from, MAX_ROWS - 1, to) : range(from, 0, to, MAX_COLS - 1);
    const need = new Map<number, number>();
    for (const c of await this.view(g)) {
      if (!c.t || book.mergeAt(s, c.r, c.c)) continue;
      const [i, size] = kind === "col" ? [c.c, Math.min(600, this.grid.textWidth(c))] : [c.r, this.grid.textHeight(c, s.cols.size(c.c))];
      need.set(i, Math.max(need.get(i) ?? 0, size));
    }
    const ops: Op[] = [];
    for (const [i, size] of need) {
      if (kind === "col") ops.push({ op: "set_col_width", sheet: this.sheet, from: i, to: i, width: Math.max(16, size) });
      else ops.push({ op: "set_row_height", sheet: this.sheet, from: i, to: i, height: Math.max(20, size) });
    }
    await this.batch(ops);
  }

  resize(kind: "row" | "col", from: number, to: number, size: number) {
    return kind === "col"
      ? this.run({ op: "set_col_width", sheet: this.sheet, from, to, width: size })
      : this.run({ op: "set_row_height", sheet: this.sheet, from, to, height: size });
  }

  /** Shows hidden rows or columns in the selection, including those right at its edges. */
  async show(kind: "row" | "col") {
    const g = this.grid.current;
    const s = book.sheet;
    const axis = kind === "col" ? s.cols : s.rows;
    const [from, to] = kind === "col" ? [g.c0, g.c1] : [g.r0, g.r1];
    const sizes = Object.keys(kind === "col" ? s.col_widths : s.row_heights).map(Number);
    const hidden = sizes.filter((i) => i >= from - 1 && i <= to + 1 && axis.size(i) === 0);
    // Hiding always takes neighbours together, so follow a hidden run outwards.
    for (const step of [-1, 1]) {
      for (let i = (step < 0 ? from : to) + step; i >= 0 && axis.size(i) === 0; i += step) if (!hidden.includes(i)) hidden.push(i);
    }
    if (!hidden.length) return toast(`There are no hidden ${kind === "col" ? "columns" : "rows"} here`);
    await this.batch(
      hidden.map((i) =>
        kind === "col"
          ? { op: "set_col_width", sheet: this.sheet, from: i, to: i, width: axis.def }
          : { op: "set_row_height", sheet: this.sheet, from: i, to: i, height: axis.def },
      ),
    );
  }

  async askSize(kind: "row" | "col") {
    const g = this.grid.current;
    const now = kind === "col" ? book.sheet.cols.size(g.c0) : book.sheet.rows.size(g.r0);
    const v = await ask(kind === "col" ? "Column width" : "Row height", "Size in pixels", String(now));
    const n = Number(v);
    if (v === null || !Number.isFinite(n) || n < 0) return;
    await this.resize(kind, kind === "col" ? g.c0 : g.r0, kind === "col" ? g.c1 : g.r1, n);
  }

  /** After typing a number or date that doesn't fit, widens a column nobody has sized yet. */
  async widenFor(sheet: number, r: number, c: number) {
    const s = book.sheets.find((x) => x.id === sheet);
    if (!s || s.col_widths[c] !== undefined || sheet !== book.active) return;
    const [cell] = await book.view(sheet, [cellRange(r, c)]);
    if (cell?.k !== "n" || /^general$/i.test(book.styles[cell.s].num_fmt)) return;
    const w = this.grid.textWidth(cell);
    if (w > s.cols.size(c) && w < 300) await book.apply({ op: "set_col_width", sheet, from: c, to: c, width: w }, true).catch(() => {});
  }

  // --- contents ---

  clear(what: "contents" | "formats" | "all") {
    const ops: Op[] = this.grid.ranges.map((g) =>
      what === "formats"
        ? { op: "set_style", sheet: this.sheet, range: g, patch: book.styles[0] }
        : { op: "clear", sheet: this.sheet, range: g, formats: what === "all" },
    );
    return this.batch(ops);
  }

  async stamp(kind: "date" | "time") {
    const d = new Date();
    const two = (n: number) => String(n).padStart(2, "0");
    const text = kind === "date" ? `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}` : `${two(d.getHours())}:${two(d.getMinutes())}`;
    if (this.editor.editing) this.editor.insert(text);
    else await this.editor.start("enter", text);
  }

  insert(kind: "rows" | "cols") {
    const g = this.grid.current;
    return kind === "rows"
      ? this.run({ op: "insert_rows", sheet: this.sheet, at: g.r0, count: g.r1 - g.r0 + 1 })
      : this.run({ op: "insert_cols", sheet: this.sheet, at: g.c0, count: g.c1 - g.c0 + 1 });
  }

  async remove(kind: "rows" | "cols") {
    const g = this.grid.current;
    const ok = await (kind === "rows"
      ? this.run({ op: "delete_rows", sheet: this.sheet, at: g.r0, count: g.r1 - g.r0 + 1 })
      : this.run({ op: "delete_cols", sheet: this.sheet, at: g.c0, count: g.c1 - g.c0 + 1 }));
    if (ok) this.grid.select(g.r0, g.c0);
  }

  /** Ctrl++ and Ctrl+−: whole rows or columns, whichever is selected. */
  async insertOrDelete(what: "insert" | "delete") {
    const g = this.grid.current;
    const kind = fullCols(g) ? "cols" : fullRows(g) ? "rows" : null;
    if (!kind) return toast(`Select whole rows or columns to ${what} them`);
    await (what === "insert" ? this.insert(kind) : this.remove(kind));
  }

  async autoSum(fn = "SUM") {
    if (this.editor.editing) return;
    const g = this.grid.current;
    if (!isCell(g) && !fullCols(g) && !fullRows(g)) {
      // With a block selected, totals go in its last row if that's empty, or just below.
      const cells = await this.view(g);
      const last = cells.some((c) => c.r === g.r1 && c.t) ? g.r1 + 1 : g.r1;
      if (last >= MAX_ROWS) return;
      const out: [number, number, string][] = [];
      for (let c = g.c0; c <= g.c1; c++) {
        if (cells.some((x) => x.c === c && x.k === "n")) out.push([last, c, `=${fn}(${rangeName(range(g.r0, c, last - 1, c))})`]);
      }
      if (out.length) await this.run({ op: "set_cells", sheet: this.sheet, cells: out });
      return;
    }
    const [r, c] = this.grid.active;
    const above = r ? await book.view(this.sheet, [range(Math.max(0, r - 5000), c, r - 1, c)]) : [];
    const beside = c ? await book.view(this.sheet, [range(r, 0, r, c - 1)]) : [];
    const run = (list: typeof above, at: (x: (typeof above)[0]) => number, end: number) => {
      const nums = new Set(list.filter((x) => x.k === "n").map(at));
      let to = end;
      while (to >= 0 && end - to < 3 && !nums.has(to)) to--;
      let from = to;
      while (nums.has(from - 1)) from--;
      return nums.has(to) ? [from, end] : null;
    };
    const up = run(above, (x) => x.r, r - 1);
    const left = up ? null : run(beside, (x) => x.c, c - 1);
    const target = up ? rangeName(range(up[0], c, up[1], c)) : left ? rangeName(range(r, left[0], r, left[1])) : "";
    await this.editor.start("enter", `=${fn}(${target})`);
    if (!target) {
      const n = this.editor.cell.value.length - 1;
      this.editor.cell.setSelectionRange(n, n);
    }
  }

  async insertFunction(name: string) {
    if (this.editor.editing) this.editor.insert(`${name}(`);
    else await this.editor.start("enter", `=${name}(`);
  }

  fill(from: Range, to: Range) {
    return this.run({ op: "fill", sheet: this.sheet, from, to }).then((ok) => ok && this.grid.selectRange(to, false));
  }

  /** Ctrl+D and Ctrl+R: repeats the first row or column of the selection. */
  fillSelection(dir: "down" | "right") {
    let g = this.grid.current;
    if (dir === "down" && g.r0 === g.r1 && g.r0 > 0) g = { ...g, r0: g.r0 - 1 };
    if (dir === "right" && g.c0 === g.c1 && g.c0 > 0) g = { ...g, c0: g.c0 - 1 };
    const [from, to] = dir === "down" ? [{ ...g, r1: g.r0 }, { ...g, r0: g.r0 + 1 }] : [{ ...g, c1: g.c0 }, { ...g, c0: g.c0 + 1 }];
    if (to.r0 > to.r1 || to.c0 > to.c1) return;
    return this.run({ op: "paste", from_sheet: this.sheet, from, sheet: this.sheet, to });
  }

  /** Double-clicking the fill handle fills as far as the neighbouring data goes. */
  async fillDown() {
    const g = this.grid.current;
    const near = await invoke<Range>("region", { sheet: this.sheet, row: g.r0, col: g.c0 });
    if (near.r1 > g.r1) await this.fill(g, { ...g, r1: near.r1 });
  }

  async sort(ascending: boolean) {
    if (!(await this.ready())) return;
    const [r, c] = this.grid.active;
    let g = this.grid.current;
    if (isCell(g)) g = await invoke<Range>("region", { sheet: this.sheet, row: r, col: c });
    const head = await this.view({ ...g, r1: Math.min(g.r1, g.r0 + 1) });
    const first = head.filter((x) => x.r === g.r0 && x.t);
    const second = head.filter((x) => x.r === g.r0 + 1);
    // A first row of plain text above numbers, or in bold, is taken as a header.
    const isHeader =
      first.length > 0 &&
      first.every((x) => x.k === "t") &&
      (second.some((x) => x.k === "n") || first.every((x) => book.styles[x.s].bold && !book.styles[second.find((y) => y.c === x.c)?.s ?? 0].bold));
    const body = isHeader ? { ...g, r0: g.r0 + 1 } : g;
    if (body.r0 >= body.r1) return;
    if (await this.run({ op: "sort", sheet: this.sheet, range: body, col: Math.min(Math.max(c, g.c0), g.c1), ascending })) {
      toast(isHeader ? `Sorted ${rangeName(body)}, keeping row ${g.r0 + 1} as the header` : `Sorted ${rangeName(body)}`);
    }
  }

  freeze(rows: number, cols: number) {
    return this.run({ op: "freeze", sheet: this.sheet, rows, cols });
  }

  async recalculate() {
    if (!(await this.ready())) return;
    await invoke("recalculate");
    this.grid.refresh();
  }

  // --- clipboard ---

  async copy(cut: boolean) {
    if (!(await this.ready())) return;
    if (this.grid.ranges.length > 1) return problem("Select a single area to copy.", "Can't copy this selection");
    const g = this.grid.current;
    const sheet = this.sheet;
    const [rows, cols] = book.sheet.used;
    const r1 = Math.min(g.r1, Math.max(g.r0, rows - 1));
    const c1 = Math.min(g.c1, Math.max(g.c0, cols - 1));
    this.clip = { sheet, range: g, cut, text: "" };
    this.grid.ants = { sheet, range: g };
    this.grid.draw();
    let text = `${rangeName(g)} copied in Gridsmith`;
    let html = "";
    if ((r1 - g.r0 + 1) * (c1 - g.c0 + 1) <= 500_000) {
      const table = Array.from({ length: r1 - g.r0 + 1 }, () => new Array<string>(c1 - g.c0 + 1).fill(""));
      for (const c of await book.view(sheet, [{ ...g, r1, c1 }])) table[c.r - g.r0][c.c - g.c0] = c.t;
      text = toTsv(table);
      html = toHtml(table);
    }
    this.clip.text = tidy(text);
    try {
      const parts: Record<string, Blob> = { "text/plain": new Blob([text], { type: "text/plain" }) };
      if (html) parts["text/html"] = new Blob([html], { type: "text/html" });
      await navigator.clipboard.write([new ClipboardItem(parts)]);
    } catch {
      toast("Copied inside Gridsmith only; other programs can't paste it");
    }
  }

  async paste(text: string | null, valuesOnly = false) {
    if (!(await this.ready())) return;
    const g = this.grid.current;
    const own = this.clip;
    if (own && this.grid.ants && (text === null || tidy(text) === own.text)) {
      const op: Op = { op: "paste", from_sheet: own.sheet, from: own.range, sheet: this.sheet, to: g, cut: own.cut && !valuesOnly, values_only: valuesOnly };
      if (!(await this.run(op))) return;
      const from = own.range;
      const whole = fullCols(from) || fullRows(from);
      const [h, w] = [from.r1 - from.r0 + 1, from.c1 - from.c0 + 1];
      const tiled = !own.cut && (g.r1 - g.r0 + 1) % h === 0 && (g.c1 - g.c0 + 1) % w === 0;
      if (!whole && !tiled) this.grid.selectRange(range(g.r0, g.c0, g.r0 + h - 1, g.c0 + w - 1), false);
      if (own.cut) {
        this.clip = null;
        this.grid.ants = null;
        this.grid.draw();
      }
      return;
    }
    if (!text) return;
    const rows = fromTsv(text);
    const cells: [number, number, string][] = [];
    if (rows.length === 1 && rows[0].length === 1 && !fullCols(g) && !fullRows(g)) {
      for (let r = g.r0; r <= g.r1; r++) for (let c = g.c0; c <= g.c1; c++) cells.push([r, c, rows[0][0]]);
    } else {
      rows.forEach((row, i) => row.forEach((v, j) => cells.push([g.r0 + i, g.c0 + j, v])));
    }
    // Text from elsewhere that only looks like a formula is kept as text.
    const good = cells.map(([r, c, v]): [number, number, string] => [r, c, v.startsWith("=") && !balanced(v) ? `'${v}` : v]);
    if (await this.run({ op: "set_cells", sheet: this.sheet, cells: good })) {
      const w = Math.max(...rows.map((r) => r.length));
      if (rows.length * w > 1) this.grid.selectRange(range(g.r0, g.c0, g.r0 + rows.length - 1, g.c0 + w - 1), false);
    }
  }

  async pasteButton(valuesOnly = false) {
    let text: string | null = null;
    try {
      text = await navigator.clipboard.readText();
    } catch {
      if (!this.grid.ants) return toast("Press Ctrl+V to paste from another program");
    }
    await this.paste(text, valuesOnly);
  }

  move(from: Range, to: Range, copy: boolean) {
    return this.run({ op: "paste", from_sheet: this.sheet, from, sheet: this.sheet, to, cut: !copy }).then((ok) => ok && this.grid.selectRange(to, false));
  }

  stopCopy() {
    this.clip = null;
    this.grid.ants = null;
    this.painting = null;
    this.grid.draw();
  }

  // --- getting around ---

  /** Goes to what's typed in the name box, such as B7, A1:C3 or Sheet2!D4. */
  async goTo(text: string): Promise<boolean> {
    if (!(await this.ready())) return false;
    const bang = text.lastIndexOf("!");
    const name = bang < 0 ? null : text.slice(0, bang).trim().replace(/^'(.*)'$/, "$1").replaceAll("''", "'");
    const g = parseRange(text.slice(bang + 1).replaceAll("$", ""));
    const s = name === null ? book.sheet : book.sheets.find((x) => x.name.toLowerCase() === name.toLowerCase());
    if (!g || !s) return false;
    if (s.id !== book.active) {
      book.active = s.id;
      book.changed();
    }
    this.grid.selectRange(g);
    return true;
  }

  async edge(dr: number, dc: number, extend: boolean) {
    const [row, col] = extend ? this.grid.focus : this.grid.active;
    const [r, c] = await invoke<[number, number]>("edge", { sheet: this.sheet, row, col, dr, dc });
    this.grid.select(r, c, extend ? "extend" : "new");
  }

  async selectAll() {
    const [row, col] = this.grid.active;
    const near = await invoke<Range>("region", { sheet: this.sheet, row, col });
    const g = this.grid.current;
    const all = range(0, 0, MAX_ROWS - 1, MAX_COLS - 1);
    // The first press takes the data around the cell, the second everything.
    const next = isCell(near) || (g.r0 === near.r0 && g.c0 === near.c0 && g.r1 === near.r1 && g.c1 === near.c1) ? all : near;
    this.grid.ranges = [next];
    this.grid.anchor = [next.r0, next.c0];
    this.grid.focus = [row, col];
    this.grid.changedSelection();
  }

  showSheet(id: number) {
    if (id === book.active) return;
    book.active = id;
    book.changed();
  }
  nextSheet(by: number) {
    const i = book.sheets.findIndex((s) => s.id === book.active) + by;
    if (book.sheets[i]) this.showSheet(book.sheets[i].id);
  }
  async addSheet() {
    const i = book.sheets.findIndex((s) => s.id === book.active);
    const known = new Set(book.sheets.map((s) => s.id));
    if (!(await this.run({ op: "add_sheet", name: null, index: i + 1 }))) return;
    const added = book.sheets.find((s) => !known.has(s.id));
    if (added) this.showSheet(added.id);
  }
}

const tidy = (t: string) => t.replaceAll("\r", "").replace(/\n$/, "");

function balanced(f: string): boolean {
  let depth = 0;
  let quoted = false;
  for (const c of f) {
    if (c === '"') quoted = !quoted;
    else if (!quoted && c === "(") depth++;
    else if (!quoted && c === ")" && --depth < 0) return false;
  }
  return depth === 0 && !quoted && !/[=+\-*/^&<>,(]\s*$/.test(f);
}
