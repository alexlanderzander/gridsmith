/** The interface's picture of the open workbook. All real state lives in the Rust engine. */

import { invoke } from "@tauri-apps/api/core";
import { Axis } from "./axis";
import { MAX_COLS, MAX_ROWS, type Range, contains, intersects } from "./refs";

export interface Border {
  style: string;
  color: string;
}
export interface Style {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  font: string;
  size: number;
  color: string | null;
  fill: string | null;
  align: string | null;
  valign: string | null;
  wrap: boolean;
  num_fmt: string;
  borders: { top: Border | null; right: Border | null; bottom: Border | null; left: Border | null };
}
export interface CellView {
  r: number;
  c: number;
  t: string;
  s: number;
  k: "" | "n" | "t" | "b" | "e";
  fc?: string;
  kept?: boolean;
}
interface SheetInfo {
  id: number;
  name: string;
  col_widths: Record<string, number>;
  row_heights: Record<string, number>;
  col_styles: Record<string, number>;
  row_styles: Record<string, number>;
  merges: Range[];
  freeze_rows: number;
  freeze_cols: number;
}
export interface Sheet extends SheetInfo {
  rows: Axis;
  cols: Axis;
  used: [number, number];
}
interface Update {
  sheets: SheetInfo[] | null;
  styles: Style[];
  used: [number, number, number][];
  can_undo: boolean;
  can_redo: boolean;
}
export interface Note {
  sheet: string;
  cell: string;
  note: string;
}
export interface Report {
  sheets: number;
  cells: number;
  formulas: number;
  dropped: string[];
  kept: Note[];
  kept_total: number;
  different: Note[];
  different_total: number;
}
export interface Opened {
  name: string;
  draft: boolean;
  report: Report | null;
  source: string | null;
  update: Update;
}
export interface Stats {
  count: number;
  numbers: number;
  sum: number;
  min: number;
  max: number;
}

export type Op = { op: string; [key: string]: unknown };

type Listener = () => void;

export class Book {
  sheets: Sheet[] = [];
  styles: Style[] = [];
  /** Id of the sheet on screen. */
  active = 0;
  name = "";
  draft = true;
  source: string | null = null;
  canUndo = false;
  canRedo = false;
  private listeners: Listener[] = [];
  private queue: Promise<unknown> = Promise.resolve();

  /** Runs after anything about the workbook changed. */
  onChange(f: Listener) {
    this.listeners.push(f);
  }
  changed() {
    for (const f of this.listeners) f();
  }

  get sheet(): Sheet {
    return this.sheets.find((s) => s.id === this.active) ?? this.sheets[0];
  }

  open(o: Opened) {
    this.styles = [];
    this.sheets = [];
    this.name = o.name;
    this.draft = o.draft;
    this.source = o.source;
    this.take(o.update);
    this.active = this.sheets[0].id;
    this.changed();
  }

  take(u: Update) {
    this.styles.push(...u.styles);
    if (u.sheets) {
      const at = this.sheets.findIndex((s) => s.id === this.active);
      this.sheets = u.sheets.map((s) => ({
        ...s,
        rows: new Axis(MAX_ROWS, 20, s.row_heights),
        cols: new Axis(MAX_COLS, 64, s.col_widths),
        used: [0, 0],
      }));
      if (at >= 0 && !this.sheets.some((s) => s.id === this.active)) {
        this.active = this.sheets[Math.min(at, this.sheets.length - 1)].id;
      }
    }
    for (const [id, rows, cols] of u.used) {
      const s = this.sheets.find((x) => x.id === id);
      if (s) s.used = [rows, cols];
    }
    this.canUndo = u.can_undo;
    this.canRedo = u.can_redo;
  }

  /** Runs backend work strictly in order, so quick typing can't overtake itself. */
  private inOrder<T>(f: () => Promise<T>): Promise<T> {
    const p = this.queue.then(f, f);
    this.queue = p.catch(() => {});
    return p;
  }

  /** `join` makes this undo together with the edit before it. */
  apply(op: Op, join = false): Promise<void> {
    return this.inOrder(async () => {
      this.take(await invoke<Update>("apply", { op, styles: this.styles.length, join }));
      this.changed();
    });
  }

  step(kind: "undo" | "redo"): Promise<void> {
    return this.inOrder(async () => {
      const u = await invoke<Update | null>(kind, { styles: this.styles.length });
      if (!u) return;
      this.take(u);
      this.changed();
    });
  }

  replaceAll(query: string, text: string, only: [number, number] | null): Promise<number> {
    return this.inOrder(async () => {
      const args = { sheet: this.active, query, text, only, styles: this.styles.length };
      const [n, u] = await invoke<[number, Update | null]>("replace", args);
      if (u) {
        this.take(u);
        this.changed();
      }
      return n;
    });
  }

  restore(id: number): Promise<void> {
    return this.inOrder(async () => {
      const u = await invoke<Update>("restore_version", { id });
      this.styles = [];
      this.take(u);
      this.changed();
    });
  }

  view(sheet: number, ranges: Range[]): Promise<CellView[]> {
    return invoke("view", { sheet, ranges });
  }
  input(sheet: number, row: number, col: number): Promise<string> {
    return this.inOrder(() => invoke("input", { sheet, row, col }));
  }

  /** The style of a cell with no contents of its own. */
  lineStyle(s: Sheet, r: number, c: number): number {
    return s.row_styles[r] ?? s.col_styles[c] ?? 0;
  }

  mergeAt(s: Sheet, r: number, c: number): Range | undefined {
    return s.merges.length ? s.merges.find((m) => contains(m, r, c)) : undefined;
  }

  /** Grows a range until it doesn't cut through any merged cells. */
  whole(s: Sheet, g: Range): Range {
    let out = g;
    for (let again = true; again; ) {
      again = false;
      for (const m of s.merges) {
        if (intersects(m, out) && (m.r0 < out.r0 || m.c0 < out.c0 || m.r1 > out.r1 || m.c1 > out.c1)) {
          out = {
            r0: Math.min(m.r0, out.r0),
            c0: Math.min(m.c0, out.c0),
            r1: Math.max(m.r1, out.r1),
            c1: Math.max(m.c1, out.c1),
          };
          again = true;
        }
      }
    }
    return out;
  }
}

export const book = new Book();
