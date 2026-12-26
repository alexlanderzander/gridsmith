/** Draws the sheet on a canvas and handles selecting, resizing, filling and moving with the mouse. */

import { type CellView, type Sheet, type Style, book } from "./book";
import {
  MAX_COLS,
  MAX_ROWS,
  type Range,
  cellRange,
  colName,
  contains,
  fullCols,
  fullRows,
  intersects,
  isCell,
  range,
  sameRange,
} from "./refs";
import { decimal, toNumber } from "./region";

const HEAD_H = 22;
const ACCENT = "#0f5f6b";
const REF_COLORS = ["#1f6feb", "#c2410c", "#7c3aed", "#15803d", "#be185d", "#a16207"];

/** Calibri isn't on every computer; Carlito has the same widths. */
export const fontStack = (f: string) => `"${f.replaceAll('"', "")}", ${f === "Calibri" ? 'Carlito, "Segoe UI", ' : ""}sans-serif`;
const px = (pt: number) => (pt * 4) / 3;

export interface Highlight {
  range: Range;
  color: string;
}

export interface GridEvents {
  /** Whether a click would add a reference to the formula being edited. */
  pointing(): boolean;
  /** Return true to use the click for the formula being edited instead of selecting. */
  point(g: Range, phase: "down" | "move" | "up"): boolean;
  beforeSelect(): boolean;
  selected(): void;
  edit(): void;
  menu(x: number, y: number, where: "cell" | "row" | "col"): void;
  fill(from: Range, to: Range): void;
  fillDown(): void;
  move(from: Range, to: Range, copy: boolean): void;
  resize(kind: "row" | "col", from: number, to: number, size: number): void;
  autofit(kind: "row" | "col", from: number, to: number): void;
  zoomed(): void;
}

type Drag =
  | { kind: "cells" | "rows" | "cols" }
  | { kind: "point"; from: [number, number] }
  | { kind: "fill"; from: Range; to: Range }
  | { kind: "move"; from: Range; to: Range; grab: [number, number]; copy: boolean }
  | { kind: "size-row" | "size-col"; index: number; start: number; size: number };

export class Grid {
  /** Selected areas; the last one is being extended. */
  ranges: Range[] = [cellRange(0, 0)];
  active: [number, number] = [0, 0];
  /** The corner that stays put, and the one that moves, while extending. */
  anchor: [number, number] = [0, 0];
  focus: [number, number] = [0, 0];
  zoom = 1;
  gridlines = true;
  /** Dashed outline around copied cells. */
  ants: { sheet: number; range: Range } | null = null;
  refs: Highlight[] = [];

  private ctx: CanvasRenderingContext2D;
  private cells = new Map<number, CellView>();
  private cached: { sheet: number; main: Range } | null = null;
  private loading = 0;
  private drag: Drag | null = null;
  private frame = 0;
  private antStep = 0;
  private scrolls = new Map<number, [number, number]>();
  private shown = 0;
  private pointer: [number, number] = [0, 0];
  private auto = 0;

  constructor(
    readonly root: HTMLElement,
    private canvas: HTMLCanvasElement,
    readonly scroller: HTMLElement,
    private spacer: HTMLElement,
    private on: GridEvents,
  ) {
    this.ctx = canvas.getContext("2d")!;
    new ResizeObserver(() => this.layout()).observe(root);
    scroller.addEventListener("scroll", () => this.scrolled(), { passive: true });
    scroller.addEventListener("pointerdown", (e) => this.down(e));
    scroller.addEventListener("pointermove", (e) => this.moveTo(e));
    scroller.addEventListener("pointerup", (e) => this.up(e));
    scroller.addEventListener("pointercancel", (e) => this.up(e));
    scroller.addEventListener("dblclick", (e) => this.double(e));
    scroller.addEventListener("contextmenu", (e) => this.context(e));
    scroller.addEventListener("wheel", (e) => this.wheel(e), { passive: false });
    const still = matchMedia("(prefers-reduced-motion: reduce)");
    setInterval(() => {
      if (this.ants && this.ants.sheet === book.active && !still.matches) {
        this.antStep = (this.antStep + 1) % 8;
        this.draw();
      }
    }, 90);
  }

  get sheet(): Sheet {
    return book.sheet;
  }

  // --- geometry (screen pixels relative to the grid) ---

  private get headW() {
    return Math.max(38, String(this.lastRow()).length * 8 + 14);
  }
  private get frozenW() {
    return this.sheet.cols.pos(this.sheet.freeze_cols) * this.zoom;
  }
  private get frozenH() {
    return this.sheet.rows.pos(this.sheet.freeze_rows) * this.zoom;
  }
  private get viewW() {
    return this.scroller.clientWidth;
  }
  private get viewH() {
    return this.scroller.clientHeight;
  }
  private lastRow() {
    const s = this.sheet;
    return Math.min(MAX_ROWS, s.rows.at((this.scroller.scrollTop + this.viewH) / this.zoom) + 1);
  }

  x(c: number): number {
    const x = this.sheet.cols.pos(c) * this.zoom;
    return this.headW + (c < this.sheet.freeze_cols ? x : x - this.scroller.scrollLeft);
  }
  y(r: number): number {
    const y = this.sheet.rows.pos(r) * this.zoom;
    return HEAD_H + (r < this.sheet.freeze_rows ? y : y - this.scroller.scrollTop);
  }
  /** Screen rectangle of a range. */
  box(g: Range): { x: number; y: number; w: number; h: number } {
    const s = this.sheet;
    const x = this.x(g.c0);
    const y = this.y(g.r0);
    const right = g.c1 + 1 <= s.freeze_cols ? this.x(g.c1) + s.cols.size(g.c1) * this.zoom : this.farX(g.c1);
    const bottom = g.r1 + 1 <= s.freeze_rows ? this.y(g.r1) + s.rows.size(g.r1) * this.zoom : this.farY(g.r1);
    return { x, y, w: right - x, h: bottom - y };
  }
  // Areas that continue past frozen panes never end before the panes do.
  private farX(c: number) {
    const x = this.headW + this.sheet.cols.pos(c + 1) * this.zoom - this.scroller.scrollLeft;
    return Math.max(x, this.headW + this.frozenW);
  }
  private farY(r: number) {
    const y = HEAD_H + this.sheet.rows.pos(r + 1) * this.zoom - this.scroller.scrollTop;
    return Math.max(y, HEAD_H + this.frozenH);
  }

  private colAt(x: number): number {
    const v = x - this.headW;
    return this.sheet.cols.at(Math.max(0, v < this.frozenW ? v : v + this.scroller.scrollLeft) / this.zoom);
  }
  private rowAt(y: number): number {
    const v = y - HEAD_H;
    return this.sheet.rows.at(Math.max(0, v < this.frozenH ? v : v + this.scroller.scrollTop) / this.zoom);
  }

  /** Rows and columns in the scrolling part of the window. */
  private visible(): Range {
    const s = this.sheet;
    const { scrollLeft, scrollTop } = this.scroller;
    return {
      r0: Math.max(s.freeze_rows, s.rows.at((scrollTop + this.frozenH) / this.zoom)),
      c0: Math.max(s.freeze_cols, s.cols.at((scrollLeft + this.frozenW) / this.zoom)),
      r1: s.rows.at((scrollTop + this.viewH - HEAD_H) / this.zoom),
      c1: s.cols.at((scrollLeft + this.viewW - this.headW) / this.zoom),
    };
  }
  /** Rows that fit on one screen, for Page Up and Page Down. */
  pageRows() {
    const v = this.visible();
    return Math.max(1, v.r1 - v.r0 - 1);
  }
  pageCols() {
    const v = this.visible();
    return Math.max(1, v.c1 - v.c0 - 1);
  }

  // --- layout and data ---

  layout() {
    const { clientWidth: w, clientHeight: h } = this.root;
    const d = devicePixelRatio;
    this.canvas.width = Math.round(w * d);
    this.canvas.height = Math.round(h * d);
    this.canvas.style.width = `${w}px`;
    this.canvas.style.height = `${h}px`;
    this.extent();
    this.load();
    this.draw();
  }

  /** The scrollable area covers the data and a little beyond, growing as you move on. */
  private extent() {
    const s = this.sheet;
    if (!s) return;
    const v = this.visible();
    const rows = Math.min(MAX_ROWS, Math.max(s.used[0] + 40, v.r1 + 30, this.focus[0] + 30, 100));
    const cols = Math.min(MAX_COLS, Math.max(s.used[1] + 10, v.c1 + 8, this.focus[1] + 8, 26));
    this.spacer.style.width = `${this.headW + s.cols.pos(cols) * this.zoom}px`;
    this.spacer.style.height = `${HEAD_H + s.rows.pos(rows) * this.zoom}px`;
  }

  /** Call when the workbook or the visible sheet changed. */
  refresh() {
    if (!this.sheet) return;
    if (this.shown !== book.active) {
      this.shown = book.active;
      this.cells.clear();
      this.cached = null;
      this.extent();
      const [l, t] = this.scrolls.get(book.active) ?? [0, 0];
      this.scroller.scrollTo(l, t);
    }
    this.extent();
    this.cached = null;
    this.load();
    this.draw();
  }

  forgetScroll() {
    this.scrolls.clear();
    this.shown = 0;
  }

  private scrolled() {
    if (this.shown !== book.active) return;
    this.scrolls.set(book.active, [this.scroller.scrollLeft, this.scroller.scrollTop]);
    this.extent();
    this.load();
    this.draw();
  }

  /** Fetches the cells around the visible area unless they're already here. */
  private async load() {
    const s = this.sheet;
    if (!s) return;
    const v = this.visible();
    const have = this.cached;
    if (have?.sheet === s.id && have.main.r0 <= v.r0 && have.main.r1 >= v.r1 && have.main.c0 <= v.c0 && have.main.c1 >= v.c1)
      return;
    const h = v.r1 - v.r0 + 10;
    // Extra columns on the left catch long text that runs into view.
    const main = {
      r0: Math.max(0, v.r0 - h),
      r1: Math.min(MAX_ROWS - 1, v.r1 + h),
      c0: Math.max(0, v.c0 - 20),
      c1: Math.min(MAX_COLS - 1, v.c1 + 20),
    };
    this.cached = { sheet: s.id, main };
    const parts = [main];
    if (s.freeze_rows) parts.push({ r0: 0, r1: s.freeze_rows - 1, c0: main.c0, c1: main.c1 });
    if (s.freeze_cols) parts.push({ r0: main.r0, r1: main.r1, c0: 0, c1: s.freeze_cols - 1 });
    if (s.freeze_rows && s.freeze_cols) parts.push({ r0: 0, r1: s.freeze_rows - 1, c0: 0, c1: s.freeze_cols - 1 });
    const ticket = ++this.loading;
    const cells = await book.view(s.id, parts);
    // A newer request is on its way; its answer will be the right one.
    if (ticket !== this.loading) return;
    this.cells = new Map(cells.map((c) => [c.r * MAX_COLS + c.c, c]));
    this.draw();
    this.on.selected();
  }

  cell(r: number, c: number): CellView | undefined {
    return this.cells.get(r * MAX_COLS + c);
  }
  styleAt(r: number, c: number): Style {
    return book.styles[this.cell(r, c)?.s ?? book.lineStyle(this.sheet, r, c)] ?? book.styles[0];
  }

  // --- selection ---

  get current(): Range {
    return this.ranges[this.ranges.length - 1];
  }

  select(r: number, c: number, how: "new" | "extend" | "add" = "new", scroll = true) {
    const s = this.sheet;
    r = Math.min(MAX_ROWS - 1, Math.max(0, r));
    c = Math.min(MAX_COLS - 1, Math.max(0, c));
    if (how === "extend") {
      this.focus = [r, c];
      this.ranges[this.ranges.length - 1] = book.whole(s, range(this.anchor[0], this.anchor[1], r, c));
    } else {
      const m = book.mergeAt(s, r, c);
      if (m) [r, c] = [m.r0, m.c0];
      this.active = this.anchor = this.focus = [r, c];
      const g = m ?? cellRange(r, c);
      if (how === "add") this.ranges.push(g);
      else this.ranges = [g];
    }
    if (scroll) this.reveal(...this.focus);
    this.changedSelection();
  }

  selectRange(g: Range, scroll = true) {
    g = book.whole(this.sheet, g);
    this.ranges = [g];
    this.active = this.anchor = [g.r0, g.c0];
    this.focus = [g.r1, g.c1];
    if (scroll) this.reveal(g.r0, g.c0);
    this.changedSelection();
  }

  changedSelection() {
    this.extent();
    this.draw();
    this.on.selected();
  }

  /** Moves the active cell inside a multi-cell selection, as Enter and Tab do. */
  cycle(dr: number, dc: number) {
    const g = this.current;
    let [r, c] = this.active;
    if (dr) {
      r += dr;
      if (r > g.r1) [r, c] = [g.r0, c < g.c1 ? c + 1 : g.c0];
      if (r < g.r0) [r, c] = [g.r1, c > g.c0 ? c - 1 : g.c1];
    } else {
      c += dc;
      if (c > g.c1) [r, c] = [r < g.r1 ? r + 1 : g.r0, g.c0];
      if (c < g.c0) [r, c] = [r > g.r0 ? r - 1 : g.r1, g.c1];
    }
    this.active = [r, c];
    this.reveal(r, c);
    this.changedSelection();
  }

  reveal(r: number, c: number) {
    const s = this.sheet;
    const z = this.zoom;
    this.extent();
    let { scrollLeft: l, scrollTop: t } = this.scroller;
    if (r >= s.freeze_rows) {
      const top = s.rows.pos(r) * z;
      const bottom = top + s.rows.size(r) * z;
      if (bottom > t + this.viewH - HEAD_H) t = bottom - (this.viewH - HEAD_H);
      if (top < t + this.frozenH) t = top - this.frozenH;
    }
    if (c >= s.freeze_cols) {
      const left = s.cols.pos(c) * z;
      const right = left + s.cols.size(c) * z;
      if (right > l + this.viewW - this.headW) l = right - (this.viewW - this.headW);
      if (left < l + this.frozenW) l = left - this.frozenW;
    }
    if (l !== this.scroller.scrollLeft || t !== this.scroller.scrollTop) this.scroller.scrollTo(l, t);
  }

  setZoom(z: number) {
    z = Math.min(4, Math.max(0.25, Math.round(z * 100) / 100));
    if (z === this.zoom) return;
    const { scrollLeft, scrollTop } = this.scroller;
    const k = z / this.zoom;
    this.zoom = z;
    this.extent();
    this.scroller.scrollTo(scrollLeft * k, scrollTop * k);
    this.load();
    this.draw();
    this.on.zoomed();
  }

  // --- mouse ---

  private local(e: MouseEvent): [number, number] {
    const b = this.root.getBoundingClientRect();
    return [e.clientX - b.left, e.clientY - b.top];
  }

  /** What's under the pointer. */
  private hit(x: number, y: number) {
    const s = this.sheet;
    if (x < this.headW && y < HEAD_H) return { kind: "corner" as const };
    if (y < HEAD_H) {
      const c = this.colAt(x);
      const start = this.x(c);
      if (x - start < 4 && c > 0) return { kind: "size-col" as const, index: s.cols.visible(c - 1, -1) };
      if (start + s.cols.size(c) * this.zoom - x < 4) return { kind: "size-col" as const, index: c };
      return { kind: "col" as const, index: c };
    }
    if (x < this.headW) {
      const r = this.rowAt(y);
      const start = this.y(r);
      if (y - start < 3 && r > 0) return { kind: "size-row" as const, index: s.rows.visible(r - 1, -1) };
      if (start + s.rows.size(r) * this.zoom - y < 3) return { kind: "size-row" as const, index: r };
      return { kind: "row" as const, index: r };
    }
    if (this.ranges.length === 1 && !this.on.pointing()) {
      const b = this.box(this.current);
      if (Math.abs(x - (b.x + b.w)) <= 5 && Math.abs(y - (b.y + b.h)) <= 5) return { kind: "fill" as const };
      const inX = x > b.x - 3 && x < b.x + b.w + 3;
      const inY = y > b.y - 3 && y < b.y + b.h + 3;
      const edge = Math.min(Math.abs(x - b.x), Math.abs(x - b.x - b.w)) <= 3 || Math.min(Math.abs(y - b.y), Math.abs(y - b.y - b.h)) <= 3;
      if (inX && inY && edge) return { kind: "move" as const };
    }
    return { kind: "cell" as const };
  }

  private down(e: PointerEvent) {
    if (e.button !== 0) return;
    const [x, y] = this.local(e);
    // Leave the scrollbars alone.
    if (x >= this.viewW || y >= this.viewH) return;
    e.preventDefault();
    this.scroller.setPointerCapture(e.pointerId);
    const h = this.hit(x, y);
    const [r, c] = [this.rowAt(y), this.colAt(x)];
    if (h.kind === "cell" && this.on.point(cellRange(r, c), "down")) {
      this.drag = { kind: "point", from: [r, c] };
      return;
    }
    if ((h.kind === "col" || h.kind === "row") && this.on.point(this.line(h.kind, h.index, h.index), "down")) return;
    if (!this.on.beforeSelect()) return;
    const how = e.shiftKey ? "extend" : e.ctrlKey || e.metaKey ? "add" : "new";
    switch (h.kind) {
      case "corner":
        this.selectRange(range(0, 0, MAX_ROWS - 1, MAX_COLS - 1), false);
        break;
      case "col":
      case "row":
        this.selectLine(h.kind, h.index, how);
        this.drag = { kind: h.kind === "col" ? "cols" : "rows" };
        break;
      case "size-col":
        this.drag = { kind: "size-col", index: h.index, start: x, size: this.sheet.cols.size(h.index) };
        break;
      case "size-row":
        this.drag = { kind: "size-row", index: h.index, start: y, size: this.sheet.rows.size(h.index) };
        break;
      case "fill":
        this.drag = { kind: "fill", from: this.current, to: this.current };
        break;
      case "move":
        this.drag = { kind: "move", from: this.current, to: this.current, grab: [r, c], copy: e.ctrlKey };
        break;
      default:
        this.select(r, c, how, false);
        this.drag = { kind: "cells" };
    }
  }

  private line(kind: "row" | "col", a: number, b: number): Range {
    return kind === "col" ? range(0, a, MAX_ROWS - 1, b) : range(a, 0, b, MAX_COLS - 1);
  }

  selectLine(kind: "row" | "col", i: number, how: "new" | "extend" | "add" = "new") {
    const v = this.visible();
    if (how === "extend") {
      const from = kind === "col" ? this.anchor[1] : this.anchor[0];
      this.ranges[this.ranges.length - 1] = this.line(kind, from, i);
    } else {
      const g = this.line(kind, i, i);
      if (how === "add") this.ranges.push(g);
      else this.ranges = [g];
      this.active = this.anchor = kind === "col" ? [v.r0, i] : [i, v.c0];
      // The active cell sits at the start of the row or column.
      this.active = kind === "col" ? [0, i] : [i, 0];
      this.anchor = this.active;
    }
    this.focus = kind === "col" ? [v.r0, i] : [i, v.c0];
    this.changedSelection();
  }

  private moveTo(e: PointerEvent) {
    const [x, y] = (this.pointer = this.local(e));
    if (!this.drag) {
      const cursors = { corner: "cell", col: "s-resize", row: "e-resize", "size-col": "col-resize", "size-row": "row-resize", fill: "crosshair", move: "move", cell: "cell" };
      const inside = x < this.viewW && y < this.viewH;
      this.scroller.style.cursor = inside ? cursors[this.hit(x, y).kind] : "default";
      return;
    }
    this.dragTo(x, y);
    // Keep scrolling while the pointer is held outside the window.
    const outside = x > this.viewW || y > this.viewH || x < this.headW || y < HEAD_H;
    if (outside && !this.auto && !this.drag.kind.startsWith("size")) {
      this.auto = window.setInterval(() => {
        const [px, py] = this.pointer;
        const by = (v: number, lo: number, hi: number) => (v < lo ? Math.max(-60, v - lo) : v > hi ? Math.min(60, v - hi) : 0);
        const kind = this.drag?.kind;
        const dx = kind === "rows" ? 0 : by(px, this.headW, this.viewW);
        const dy = kind === "cols" ? 0 : by(py, HEAD_H, this.viewH);
        if (!dx && !dy) return;
        this.scroller.scrollBy(dx, dy);
        this.dragTo(px, py);
      }, 40);
    } else if (!outside) this.stopAuto();
  }

  private stopAuto() {
    clearInterval(this.auto);
    this.auto = 0;
  }

  private dragTo(x: number, y: number) {
    const d = this.drag;
    if (!d) return;
    const r = this.rowAt(Math.min(y, this.viewH));
    const c = this.colAt(Math.min(x, this.viewW));
    switch (d.kind) {
      case "cells":
        if (r !== this.focus[0] || c !== this.focus[1]) this.select(r, c, "extend", false);
        break;
      case "cols":
        this.selectLine("col", c, "extend");
        break;
      case "rows":
        this.selectLine("row", r, "extend");
        break;
      case "point":
        this.on.point(book.whole(this.sheet, range(...d.from, r, c)), "move");
        break;
      case "fill": {
        const g = d.from;
        const past = [r - g.r1, g.r0 - r, c - g.c1, g.c0 - c];
        const most = Math.max(...past);
        // Fill goes in whichever direction the pointer went furthest.
        if (most <= 0) d.to = g;
        else if (past[0] === most) d.to = { ...g, r1: r };
        else if (past[1] === most) d.to = { ...g, r0: r };
        else if (past[2] === most) d.to = { ...g, c1: c };
        else d.to = { ...g, c0: c };
        this.draw();
        break;
      }
      case "move": {
        const g = d.from;
        const dr = Math.min(MAX_ROWS - 1 - g.r1, Math.max(-g.r0, r - d.grab[0]));
        const dc = Math.min(MAX_COLS - 1 - g.c1, Math.max(-g.c0, c - d.grab[1]));
        d.to = { r0: g.r0 + dr, r1: g.r1 + dr, c0: g.c0 + dc, c1: g.c1 + dc };
        this.draw();
        break;
      }
      default:
        this.draw();
    }
  }

  private sizing(): { kind: "row" | "col"; index: number; size: number } | null {
    const d = this.drag;
    if (d?.kind !== "size-col" && d?.kind !== "size-row") return null;
    const col = d.kind === "size-col";
    const moved = (this.pointer[col ? 0 : 1] - d.start) / this.zoom;
    return { kind: col ? "col" : "row", index: d.index, size: Math.round(Math.max(0, d.size + moved)) };
  }

  private up(e: PointerEvent) {
    const d = this.drag;
    this.stopAuto();
    if (!d) return;
    this.pointer = this.local(e);
    const size = this.sizing();
    this.drag = null;
    if (d.kind === "point") this.on.point(cellRange(...d.from), "up");
    if (size && size.size !== (d as { size: number }).size) {
      // Resizing one of several selected columns resizes them all.
      const [from, to] = this.group(size.kind, size.index);
      this.on.resize(size.kind, from, to, size.size);
    }
    if (d.kind === "fill" && !sameRange(d.from, d.to)) this.on.fill(d.from, d.to);
    if (d.kind === "move" && !sameRange(d.from, d.to)) this.on.move(d.from, d.to, d.copy);
    if (d.kind === "cells") this.on.selected();
    this.draw();
  }

  private group(kind: "row" | "col", i: number): [number, number] {
    const g = this.current;
    if (kind === "col" && fullCols(g) && i >= g.c0 && i <= g.c1) return [g.c0, g.c1];
    if (kind === "row" && fullRows(g) && i >= g.r0 && i <= g.r1) return [g.r0, g.r1];
    return [i, i];
  }

  private double(e: MouseEvent) {
    const [x, y] = this.local(e);
    if (x >= this.viewW || y >= this.viewH) return;
    const h = this.hit(x, y);
    if (h.kind === "size-col") this.on.autofit("col", ...this.group("col", h.index));
    else if (h.kind === "size-row") this.on.autofit("row", ...this.group("row", h.index));
    else if (h.kind === "fill") this.on.fillDown();
    else if (h.kind === "cell") this.on.edit();
  }

  private context(e: MouseEvent) {
    e.preventDefault();
    const [x, y] = this.local(e);
    if (x >= this.viewW || y >= this.viewH || !this.on.beforeSelect()) return;
    const h = this.hit(x, y);
    const [r, c] = [this.rowAt(y), this.colAt(x)];
    const where = y < HEAD_H ? "col" : x < this.headW ? "row" : "cell";
    const inside = this.ranges.some((g) => contains(g, where === "col" ? g.r0 : r, where === "row" ? g.c0 : c) && (where === "cell" || (where === "col" ? fullCols(g) : fullRows(g))));
    if (!inside && h.kind !== "corner") {
      if (where === "cell") this.select(r, c, "new", false);
      else this.selectLine(where, where === "col" ? c : r);
    }
    this.on.menu(e.clientX, e.clientY, where);
  }

  private wheel(e: WheelEvent) {
    if (!e.ctrlKey) return;
    e.preventDefault();
    this.setZoom(this.zoom + (e.deltaY < 0 ? 0.1 : -0.1));
  }

  // --- drawing ---

  draw() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.paint();
    });
  }

  private clip(x: number, y: number, w: number, h: number, f: () => void) {
    if (w <= 0 || h <= 0) return;
    const { ctx } = this;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w, h);
    ctx.clip();
    f();
    ctx.restore();
  }

  private paint() {
    const s = this.sheet;
    if (!s) return;
    const { ctx } = this;
    const [w, h] = [this.root.clientWidth, this.root.clientHeight];
    ctx.setTransform(devicePixelRatio, 0, 0, devicePixelRatio, 0, 0);
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, w, h);
    const v = this.visible();
    const [hw, fw, fh] = [this.headW, this.frozenW, this.frozenH];
    const top = { r0: 0, r1: s.freeze_rows - 1 };
    const left = { c0: 0, c1: s.freeze_cols - 1 };
    const panes: [number, number, number, number, Range][] = [
      [hw + fw, HEAD_H + fh, w, h, v],
      [hw + fw, HEAD_H, w, fh, { ...top, c0: v.c0, c1: v.c1 }],
      [hw, HEAD_H + fh, fw, h, { ...left, r0: v.r0, r1: v.r1 }],
      [hw, HEAD_H, fw, fh, { ...top, ...left }],
    ];
    for (const [x, y, pw, ph, g] of panes) {
      if (g.r1 < g.r0 || g.c1 < g.c0) continue;
      this.clip(x, y, pw, ph, () => {
        this.paintCells(g);
        this.paintSelection(g);
      });
    }
    ctx.fillStyle = "#8a979b";
    if (s.freeze_cols) ctx.fillRect(hw + fw - 1, HEAD_H, 1, h);
    if (s.freeze_rows) ctx.fillRect(hw, HEAD_H + fh - 1, w, 1);
    this.paintHeads(v, w, h);
    const size = this.sizing();
    if (size) {
      ctx.fillStyle = ACCENT;
      if (size.kind === "col") ctx.fillRect(this.x(size.index) + size.size * this.zoom, 0, 1, h);
      else ctx.fillRect(0, this.y(size.index) + size.size * this.zoom, w, 1);
    }
  }

  private paintCells(g: Range) {
    const s = this.sheet;
    const { ctx, zoom: z } = this;
    const xs: number[] = [];
    const ys: number[] = [];
    for (let c = g.c0; c <= g.c1 + 1; c++) xs.push(c <= g.c1 ? this.x(c) : this.x(g.c1) + s.cols.size(g.c1) * z);
    for (let r = g.r0; r <= g.r1 + 1; r++) ys.push(r <= g.r1 ? this.y(r) : this.y(g.r1) + s.rows.size(g.r1) * z);
    const [x0, x1, y0, y1] = [xs[0], xs[xs.length - 1], ys[0], ys[ys.length - 1]];

    if (this.gridlines) {
      ctx.fillStyle = "#dfe4e5";
      for (const x of xs) ctx.fillRect(Math.round(x) - 1, y0, 1, y1 - y0);
      for (const y of ys) ctx.fillRect(x0, Math.round(y) - 1, x1 - x0, 1);
    }

    const merges = s.merges.filter((m) => intersects(m, g));
    const covered = (r: number, c: number) => merges.some((m) => contains(m, r, c));

    for (let r = g.r0; r <= g.r1; r++) {
      for (let c = g.c0; c <= g.c1; c++) {
        const fill = this.styleAt(r, c).fill;
        if (!fill || covered(r, c)) continue;
        ctx.fillStyle = fill;
        const [x, y] = [Math.round(xs[c - g.c0]) - 1, Math.round(ys[r - g.r0]) - 1];
        ctx.fillRect(x, y, Math.round(xs[c - g.c0 + 1]) - x, Math.round(ys[r - g.r0 + 1]) - y);
      }
    }
    for (const m of merges) {
      const b = this.box(m);
      ctx.fillStyle = this.styleAt(m.r0, m.c0).fill ?? "#fff";
      ctx.fillRect(Math.round(b.x), Math.round(b.y), Math.round(b.x + b.w) - Math.round(b.x) - 1, Math.round(b.y + b.h) - Math.round(b.y) - 1);
    }

    // Start a little to the left, where long text may begin.
    const from = g.c0 >= s.freeze_cols ? Math.max(s.freeze_cols, g.c0 - 20) : g.c0;
    for (let r = g.r0; r <= g.r1; r++) {
      if (!s.rows.size(r)) continue;
      for (let c = from; c <= g.c1; c++) {
        const cell = this.cell(r, c);
        if (cell && (cell.t || cell.kept) && !(merges.length && covered(r, c))) this.paintText(cell, cellRange(r, c));
      }
    }
    for (const m of merges) {
      const cell = this.cell(m.r0, m.c0);
      if (cell?.t) this.paintText(cell, m);
    }

    for (let r = g.r0; r <= g.r1; r++) {
      for (let c = g.c0; c <= g.c1; c++) {
        const b = this.styleAt(r, c).borders;
        if (!b.top && !b.right && !b.bottom && !b.left) continue;
        const m = merges.find((m) => contains(m, r, c));
        const [x, y] = [Math.round(xs[c - g.c0]) - 1, Math.round(ys[r - g.r0]) - 1];
        const [xe, ye] = [Math.round(xs[c - g.c0 + 1]) - 1, Math.round(ys[r - g.r0 + 1]) - 1];
        // Lines inside a merged area aren't shown.
        if (b.top && (!m || r === m.r0)) this.line2(x, y, xe, y, b.top);
        if (b.bottom && (!m || r === m.r1)) this.line2(x, ye, xe, ye, b.bottom);
        if (b.left && (!m || c === m.c0)) this.line2(x, y, x, ye, b.left);
        if (b.right && (!m || c === m.c1)) this.line2(xe, y, xe, ye, b.right);
      }
    }
  }

  private line2(x0: number, y0: number, x1: number, y1: number, b: { style: string; color: string }) {
    const { ctx } = this;
    const flat = y0 === y1;
    ctx.fillStyle = ctx.strokeStyle = b.color;
    const bar = (off: number, t: number) =>
      flat ? ctx.fillRect(x0, y0 + off, x1 - x0 + 1, t) : ctx.fillRect(x0 + off, y0, t, y1 - y0 + 1);
    if (b.style === "double") {
      bar(-1, 1);
      bar(1, 1);
    } else if (b.style === "dashed" || b.style === "dotted") {
      ctx.lineWidth = 1;
      ctx.setLineDash(b.style === "dashed" ? [4, 3] : [1, 2]);
      ctx.beginPath();
      ctx.moveTo(x0 + 0.5, y0 + 0.5);
      ctx.lineTo(x1 + 0.5, y1 + 0.5);
      ctx.stroke();
      ctx.setLineDash([]);
    } else {
      const t = b.style === "thick" ? 3 : b.style === "medium" ? 2 : 1;
      bar(t === 1 ? 0 : -1, t);
    }
  }

  private font(st: Style) {
    return `${st.italic ? "italic " : ""}${st.bold ? "bold " : ""}${px(st.size) * this.zoom}px ${fontStack(st.font)}`;
  }

  private paintText(cell: CellView, g: Range) {
    const s = this.sheet;
    const { ctx, zoom: z } = this;
    const st = book.styles[cell.s] ?? book.styles[0];
    const b = this.box(g);
    if (b.w <= 1) return;
    if (cell.kept) {
      // A small corner marks results that came from Excel.
      ctx.fillStyle = "#d97706";
      ctx.beginPath();
      ctx.moveTo(b.x, b.y);
      ctx.lineTo(b.x + 6 * z, b.y);
      ctx.lineTo(b.x, b.y + 6 * z);
      ctx.fill();
    }
    ctx.font = this.font(st);
    ctx.fillStyle = cell.fc ?? st.color ?? "#1a1f21";
    ctx.textBaseline = "alphabetic";
    const pad = 3 * z;
    const inner = b.w - 2 * pad;
    const lineH = px(st.size) * 1.25 * z;
    const align = st.align ?? (cell.k === "n" ? "right" : cell.k === "b" || cell.k === "e" ? "center" : "left");

    let lines: string[];
    if (cell.k === "n") {
      lines = [this.fitNumber(cell.t, st, inner)];
    } else {
      const parts = cell.t.split("\n");
      // Line breaks only show when wrapping is on, like in Excel.
      lines = st.wrap ? parts.flatMap((p) => wrap(ctx, p, inner)) : [parts.join(" ")];
    }
    const total = lines.length * lineH;
    let y =
      st.valign === "top" ? b.y + 1 * z : st.valign === "middle" ? b.y + (b.h - total) / 2 : b.y + b.h - total - 1 * z;
    if (total > b.h) y = Math.max(y, b.y);

    // Long text may run over empty neighbours.
    let [x0, x1] = [b.x, b.x + b.w];
    const width = ctx.measureText(lines[0]).width;
    if (cell.k === "t" && !st.wrap && isCell(g) && width > inner) {
      const free = (c: number) => c >= 0 && c < MAX_COLS && !this.cell(g.r0, c)?.t && !book.mergeAt(s, g.r0, c);
      const extra = width + 2 * pad - b.w;
      const [needL, needR] = align === "left" ? [0, extra] : align === "right" ? [extra, 0] : [extra / 2, extra / 2];
      let c = g.c1 + 1;
      for (let left = needR; left > 0 && free(c); c++) {
        x1 += s.cols.size(c) * z;
        left -= s.cols.size(c) * z;
      }
      c = g.c0 - 1;
      for (let left = needL; left > 0 && free(c); c--) {
        x0 -= s.cols.size(c) * z;
        left -= s.cols.size(c) * z;
      }
      // Hide the gridlines the text runs across.
      if (this.gridlines) {
        ctx.save();
        ctx.fillStyle = "#fff";
        for (let k = g.c1; this.x(k + 1) < Math.min(x1, b.x + width + pad); k++) {
          if (!this.styleAt(g.r0, k).fill && !this.styleAt(g.r0, k + 1).fill) ctx.fillRect(Math.round(this.x(k + 1)) - 1, Math.round(b.y), 1, Math.round(b.h) - 1);
        }
        ctx.restore();
      }
    }
    this.clip(x0, b.y, x1 - x0 - 1, b.h, () => {
      for (const line of lines) {
        const w = ctx.measureText(line).width;
        const x = align === "right" ? b.x + b.w - pad - w : align === "center" ? b.x + (b.w - w) / 2 : b.x + pad;
        const base = y + lineH * 0.78;
        ctx.fillText(line, x, base);
        const t = Math.max(1, Math.round(z));
        if (st.underline) ctx.fillRect(x, Math.round(base + 2 * z), w, t);
        if (st.strike) ctx.fillRect(x, Math.round(base - px(st.size) * 0.28 * z), w, t);
        y += lineH;
      }
    });
  }

  /** Shortens General numbers to fit; other numbers become ### rather than being cut off. */
  private fitNumber(t: string, st: Style, room: number): string {
    const { ctx } = this;
    if (ctx.measureText(t).width <= room) return t;
    if (/^general$/i.test(st.num_fmt)) {
      const n = toNumber(t);
      const whole = Math.trunc(Math.abs(n)).toString().length;
      for (let d = Math.min(10, t.length); d >= whole; d--) {
        const short = String(Number(n.toPrecision(Math.max(1, d))));
        if (!short.includes("e") && ctx.measureText(short).width <= room) return short.replace(".", decimal);
      }
      for (let d = 5; d >= 0; d--) {
        const short = n.toExponential(d).replace(/e([+-])(\d)$/, "E$10$2").replace("e", "E");
        if (ctx.measureText(short).width <= room) return short.replace(".", decimal);
      }
    }
    return "#".repeat(Math.max(1, Math.floor(room / ctx.measureText("#").width)));
  }

  /** Draws outlines in one pane, skipping any that are scrolled out of it. */
  private paintSelection(pane: Range) {
    const { ctx } = this;
    const here = (g: Range) => intersects(g, pane);
    const multi = this.ranges.length > 1;
    const [ar, ac] = this.active;
    const s = this.sheet;
    const active = this.box(book.mergeAt(s, ar, ac) ?? cellRange(ar, ac));
    for (const g of this.ranges.filter(here)) {
      const b = this.box(g);
      ctx.fillStyle = "rgba(15,95,107,.11)";
      ctx.beginPath();
      ctx.rect(b.x, b.y, b.w, b.h);
      if (contains(g, ar, ac)) ctx.rect(active.x, active.y, active.w, active.h);
      ctx.fill("evenodd");
    }
    ctx.strokeStyle = ACCENT;
    ctx.lineWidth = 2;
    if (multi) {
      ctx.lineWidth = 1;
      if (here(cellRange(ar, ac))) ctx.strokeRect(active.x, active.y, active.w - 1, active.h - 1);
    } else if (here(this.current)) {
      const b = this.box(this.current);
      ctx.strokeRect(b.x - 0.5, b.y - 0.5, b.w, b.h);
      ctx.fillStyle = "#fff";
      ctx.fillRect(b.x + b.w - 5, b.y + b.h - 5, 8, 8);
      ctx.fillStyle = ACCENT;
      ctx.fillRect(b.x + b.w - 4, b.y + b.h - 4, 6, 6);
    }
    const d = this.drag;
    if ((d?.kind === "fill" || d?.kind === "move") && !sameRange(d.from, d.to) && here(d.to)) {
      const b = this.box(d.to);
      ctx.lineWidth = 2;
      ctx.setLineDash(d.kind === "fill" ? [3, 2] : []);
      ctx.strokeRect(b.x - 0.5, b.y - 0.5, b.w, b.h);
      ctx.setLineDash([]);
    }
    if (this.ants?.sheet === book.active && here(this.ants.range)) {
      const b = this.box(this.ants.range);
      ctx.lineWidth = 2;
      ctx.strokeStyle = "#fff";
      ctx.strokeRect(b.x, b.y, b.w - 1, b.h - 1);
      ctx.strokeStyle = ACCENT;
      ctx.setLineDash([5, 3]);
      ctx.lineDashOffset = -this.antStep;
      ctx.strokeRect(b.x, b.y, b.w - 1, b.h - 1);
      ctx.setLineDash([]);
    }
    for (const h of this.refs.filter((h) => here(h.range))) {
      const b = this.box(h.range);
      ctx.strokeStyle = h.color;
      ctx.lineWidth = 2;
      ctx.globalAlpha = 0.08;
      ctx.fillStyle = h.color;
      ctx.fillRect(b.x, b.y, b.w, b.h);
      ctx.globalAlpha = 1;
      ctx.strokeRect(b.x + 0.5, b.y + 0.5, b.w - 2, b.h - 2);
    }
  }

  private paintHeads(v: Range, w: number, h: number) {
    const s = this.sheet;
    const { ctx, zoom: z } = this;
    const hw = this.headW;
    ctx.fillStyle = "#f1f4f4";
    ctx.fillRect(0, 0, w, HEAD_H);
    ctx.fillRect(0, 0, hw, h);
    ctx.font = `12px "Segoe UI", sans-serif`;
    ctx.textBaseline = "middle";
    ctx.textAlign = "center";
    const head = (x: number, y: number, bw: number, bh: number, text: string, hit: boolean, whole: boolean, col: boolean) => {
      ctx.fillStyle = whole ? ACCENT : hit ? "#d3e2e4" : "#f1f4f4";
      ctx.fillRect(x, y, bw, bh);
      ctx.fillStyle = "#c9d1d3";
      if (col) ctx.fillRect(Math.round(x + bw) - 1, y, 1, bh);
      else ctx.fillRect(x, Math.round(y + bh) - 1, bw, 1);
      if (hit && !whole) {
        ctx.fillStyle = ACCENT;
        if (col) ctx.fillRect(x, y + bh - 2, bw, 2);
        else ctx.fillRect(x + bw - 2, y, 2, bh);
      }
      ctx.fillStyle = whole ? "#fff" : hit ? ACCENT : "#4b585c";
      if ((col ? bw : bh) > 9) ctx.fillText(text, x + bw / 2, y + bh / 2 + 1);
    };
    const cols = (a: number, b: number) => {
      for (let c = a; c <= b; c++) {
        const bw = s.cols.size(c) * z;
        const hit = this.ranges.filter((g) => c >= g.c0 && c <= g.c1);
        if (bw) head(this.x(c), 0, bw, HEAD_H, colName(c), hit.length > 0, hit.some(fullCols), true);
      }
    };
    const rows = (a: number, b: number) => {
      for (let r = a; r <= b; r++) {
        const bh = s.rows.size(r) * z;
        const hit = this.ranges.filter((g) => r >= g.r0 && r <= g.r1);
        if (bh) head(0, this.y(r), hw, bh, String(r + 1), hit.length > 0, hit.some(fullRows), false);
      }
    };
    this.clip(hw + this.frozenW, 0, w, HEAD_H, () => cols(v.c0, v.c1));
    this.clip(hw, 0, this.frozenW, HEAD_H, () => cols(0, s.freeze_cols - 1));
    this.clip(0, HEAD_H + this.frozenH, hw, h, () => rows(v.r0, v.r1));
    this.clip(0, HEAD_H, hw, this.frozenH, () => rows(0, s.freeze_rows - 1));
    ctx.textAlign = "left";
    ctx.fillStyle = "#f1f4f4";
    ctx.fillRect(0, 0, hw, HEAD_H);
    ctx.fillStyle = "#c9d1d3";
    ctx.fillRect(0, HEAD_H - 1, w, 1);
    ctx.fillRect(hw - 1, 0, 1, h);
    ctx.fillStyle = "#a9b5b8";
    ctx.beginPath();
    ctx.moveTo(hw - 5, HEAD_H - 14);
    ctx.lineTo(hw - 5, HEAD_H - 5);
    ctx.lineTo(hw - 14, HEAD_H - 5);
    ctx.fill();
  }

  // --- measuring, for automatic sizes ---

  /** Width that shows a cell's text in full, unzoomed. */
  textWidth(cell: CellView): number {
    const z = this.zoom;
    this.zoom = 1;
    const st = book.styles[cell.s] ?? book.styles[0];
    this.ctx.font = this.font(st);
    const w = Math.max(...cell.t.split("\n").map((l) => this.ctx.measureText(l).width));
    this.zoom = z;
    return Math.ceil(w) + 9;
  }

  /** Height a cell needs in a column of the given width, unzoomed. */
  textHeight(cell: CellView, width: number): number {
    const z = this.zoom;
    this.zoom = 1;
    const st = book.styles[cell.s] ?? book.styles[0];
    this.ctx.font = this.font(st);
    const lines = st.wrap && cell.k !== "n" ? cell.t.split("\n").flatMap((p) => wrap(this.ctx, p, width - 6)).length : 1;
    this.zoom = z;
    return Math.ceil(lines * px(st.size) * 1.25 + 1.5);
  }
}

export const refColor = (i: number) => REF_COLORS[i % REF_COLORS.length];

function wrap(ctx: CanvasRenderingContext2D, text: string, room: number): string[] {
  if (ctx.measureText(text).width <= room) return [text];
  const out: string[] = [];
  let line = "";
  for (const word of text.split(/(?<=[\s-])/)) {
    if (ctx.measureText((line + word).trimEnd()).width <= room) {
      line += word;
      continue;
    }
    if (line) out.push(line.trimEnd());
    line = word;
    // A single word longer than the cell is broken wherever it has to be.
    while (ctx.measureText(line.trimEnd()).width > room && line.length > 1) {
      let n = line.length - 1;
      while (n > 1 && ctx.measureText(line.slice(0, n)).width > room) n--;
      out.push(line.slice(0, n));
      line = line.slice(n);
    }
  }
  out.push(line.trimEnd());
  return out;
}
