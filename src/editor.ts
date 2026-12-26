/** Typing into cells and the formula bar, including clicking cells to build formulas. */

import { type Book, book } from "./book";
import { SIGNATURES } from "./functions";
import { type Grid, fontStack, refColor } from "./grid";
import { listSep } from "./region";
import { type Range, canPointAt, cellRange, cycleAbsolute, enclosingCall, findRefs, quoteSheet, range, rangeName } from "./refs";

export type Mode = "ready" | "enter" | "edit" | "point";

export class Editor {
  mode: Mode = "ready";
  /** The cell being edited, which stays the same while visiting other sheets. */
  home = { sheet: 0, r: 0, c: 0 };
  functions: string[] = [];
  onMode: () => void = () => {};
  /** After a typed value was saved. */
  onCommitted: (sheet: number, r: number, c: number) => void = () => {};
  onProblem: (message: string) => Promise<void> = async () => {};

  private original = "";
  /** The reference being placed by clicking or arrow keys. */
  private pointed: { start: number; end: number; from: [number, number]; to: [number, number] } | null = null;
  private options: string[] = [];
  private option = 0;
  private composing = false;

  constructor(
    private grid: Grid,
    /** Always focused, invisible until something is typed. That way input methods for any language work. */
    readonly cell: HTMLTextAreaElement,
    readonly bar: HTMLTextAreaElement,
    private list: HTMLElement,
    private hint: HTMLElement,
  ) {
    for (const el of [cell, bar]) {
      el.addEventListener("input", () => this.typed(el));
      el.addEventListener("compositionstart", () => (this.composing = true));
      el.addEventListener("compositionend", () => (this.composing = false));
      el.addEventListener("click", () => this.caretMoved());
      el.addEventListener("keyup", (e) => {
        if (/^(Arrow|Home|End)/.test(e.key)) this.caretMoved();
      });
    }
    bar.addEventListener("focus", () => {
      if (this.mode === "ready") void this.start("edit", undefined, bar);
    });
    list.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      const i = (e.target as HTMLElement).closest<HTMLElement>("[data-i]")?.dataset.i;
      if (i) this.accept(Number(i));
    });
  }

  get editing() {
    return this.mode !== "ready";
  }
  private get field(): HTMLTextAreaElement {
    return document.activeElement === this.bar ? this.bar : this.cell;
  }
  get text() {
    return this.field.value;
  }

  focus() {
    if (!this.editing) {
      this.cell.value = "";
      this.cell.focus({ preventScroll: true });
    }
  }

  async start(mode: "enter" | "edit", text?: string, field: HTMLTextAreaElement = this.cell) {
    const [r, c] = this.grid.active;
    this.home = { sheet: book.active, r, c };
    this.mode = mode;
    this.pointed = null;
    this.grid.ants = null;
    if (text === undefined) {
      const home = this.home;
      this.original = await (book as Book).input(home.sheet, r, c);
      // Something else may have happened while waiting.
      if (home !== this.home || !this.editing) return;
      text = this.original;
      this.cell.value = this.bar.value = text;
    }
    this.cell.value = this.bar.value = text;
    if (document.activeElement !== field) field.focus({ preventScroll: true });
    if (field === this.cell) field.setSelectionRange(text.length, text.length);
    this.grid.reveal(r, c);
    this.update();
  }

  private typed(el: HTMLTextAreaElement) {
    if (this.mode === "ready") {
      const text = el.value;
      if (!text) return;
      const [r, c] = this.grid.active;
      this.home = { sheet: book.active, r, c };
      this.mode = "enter";
      this.grid.ants = null;
      this.grid.reveal(r, c);
      // Typing over a percentage cell keeps it a percentage, as in Excel.
      if (/^\d$/.test(text) && this.grid.styleAt(r, c).num_fmt.includes("%") && !this.composing) {
        el.value = `${text}%`;
        el.setSelectionRange(1, 1);
      }
    }
    this.pointed = null;
    if (this.mode === "point") this.mode = "enter";
    (el === this.cell ? this.bar : this.cell).value = el.value;
    this.suggest();
    this.update();
  }

  private caretMoved() {
    this.pointed = null;
    if (this.editing) {
      if (this.mode === "point") this.mode = "edit";
      this.showHint();
      this.onMode();
    }
  }

  /** Replaces part of the text and keeps both fields the same. */
  private splice(start: number, end: number, text: string) {
    const f = this.field;
    const v = f.value.slice(0, start) + text + f.value.slice(end);
    this.cell.value = this.bar.value = v;
    f.setSelectionRange(start + text.length, start + text.length);
    this.update();
  }

  insert(text: string) {
    this.splice(this.field.selectionStart, this.field.selectionEnd, text);
    this.pointed = null;
  }

  // --- building formulas by pointing at cells ---

  canPoint(): boolean {
    if (!this.editing) return false;
    return this.pointed !== null || canPointAt(this.text, this.field.selectionStart);
  }

  point(g: Range, from: [number, number], to: [number, number]) {
    const at = this.pointed ?? { start: this.field.selectionStart, end: this.field.selectionEnd };
    const sheet = book.active === this.home.sheet ? "" : `${quoteSheet(book.sheet.name)}!`;
    const text = sheet + rangeName(g);
    const { start, end } = at;
    this.splice(start, end, text);
    this.pointed = { start, end: start + text.length, from, to };
    this.mode = "point";
    this.closeList();
    this.onMode();
  }

  /** Arrow keys while a reference can be placed. */
  pointBy(dr: number, dc: number, extend: boolean): boolean {
    if (this.mode === "edit" || !this.canPoint()) return false;
    const base = this.pointed?.to ?? [this.home.r, this.home.c];
    const to: [number, number] = [Math.max(0, base[0] + dr), Math.max(0, base[1] + dc)];
    const from = extend && this.pointed ? this.pointed.from : to;
    this.point(book.whole(book.sheet, extend ? range(...from, ...to) : cellRange(...to)), from, to);
    this.grid.reveal(...to);
    return true;
  }

  // --- finishing ---

  /** Saves the text. False means it wasn't accepted and editing continues. */
  async commit(all?: Range[]): Promise<boolean> {
    if (!this.editing) return true;
    const text = this.text;
    const { sheet, r, c } = this.home;
    const unchanged = text === this.original && this.mode !== "enter" && !all;
    const back = this.mode;
    if (!unchanged) {
      const cells: [number, number, string][] = [];
      for (const g of all ?? [cellRange(r, c)]) {
        for (let y = g.r0; y <= g.r1 && cells.length < 100_000; y++) for (let x = g.c0; x <= g.c1; x++) cells.push([y, x, text]);
      }
      // Close first so that quick typing goes to the next cell, and reopen if there's a problem.
      this.finish();
      try {
        await book.apply({ op: "set_cells", sheet, cells });
      } catch (e) {
        await this.onProblem(String(e));
        if (book.active !== sheet) {
          book.active = sheet;
          book.changed();
        }
        this.grid.select(r, c);
        this.home = { sheet, r, c };
        this.mode = back === "point" ? "edit" : back;
        this.cell.value = this.bar.value = text;
        this.cell.focus({ preventScroll: true });
        this.cell.setSelectionRange(text.length, text.length);
        this.update();
        return false;
      }
      this.onCommitted(sheet, r, c);
      return true;
    }
    this.finish();
    return true;
  }

  cancel() {
    if (this.editing) this.finish();
  }

  private finish() {
    this.mode = "ready";
    this.pointed = null;
    this.original = "";
    this.cell.value = "";
    this.closeList();
    this.hint.hidden = true;
    this.grid.refs = [];
    if (book.active !== this.home.sheet && book.sheets.some((s) => s.id === this.home.sheet)) {
      book.active = this.home.sheet;
      book.changed();
    }
    this.cell.focus({ preventScroll: true });
    this.place();
    this.grid.draw();
    this.grid.changedSelection();
    this.onMode();
  }

  // --- keys that only matter while typing; true means the key was used ---

  key(e: KeyboardEvent): boolean {
    if (this.composing || e.isComposing) return true;
    if (!this.list.hidden) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        const n = this.options.length;
        this.option = (this.option + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
        this.drawList();
        e.preventDefault();
        return true;
      }
      if (e.key === "Tab") {
        this.accept(this.option);
        e.preventDefault();
        return true;
      }
      if (e.key === "Escape") {
        this.closeList();
        return true;
      }
    }
    if (e.key === "F4") {
      e.preventDefault();
      const f = this.field;
      const next = cycleAbsolute(f.value, f.selectionStart);
      if (next) {
        this.cell.value = this.bar.value = next.text;
        f.setSelectionRange(next.end, next.end);
        this.pointed = null;
        this.update();
      }
      return true;
    }
    if (e.key === "Enter" && e.altKey) {
      e.preventDefault();
      this.insert("\n");
      return true;
    }
    if (e.key === "F2") {
      e.preventDefault();
      this.mode = this.mode === "edit" ? "enter" : "edit";
      this.onMode();
      return true;
    }
    return false;
  }

  // --- function names and hints ---

  private suggest() {
    const f = this.field;
    const before = f.value.slice(0, f.selectionStart);
    const m = f.value.startsWith("=") ? /(?:^=|[(,;+\-*/^&<>=\s])([A-Za-z][A-Za-z0-9.]*)$/.exec(before) : null;
    const quoted = (before.match(/"/g)?.length ?? 0) % 2 === 1;
    const word = m?.[1].toUpperCase();
    this.options = word && !quoted ? this.functions.filter((n) => n.startsWith(word)).slice(0, 10) : [];
    this.option = 0;
    if (this.options.length) this.drawList();
    else this.closeList();
  }

  private drawList() {
    this.list.replaceChildren(
      ...this.options.map((n, i) => {
        const row = document.createElement("div");
        row.dataset.i = String(i);
        row.className = i === this.option ? "on" : "";
        const name = document.createElement("b");
        name.textContent = n;
        const help = document.createElement("span");
        help.textContent = SIGNATURES[n]?.[1] ?? "";
        row.append(name, help);
        return row;
      }),
    );
    this.list.hidden = false;
    this.hint.hidden = true;
    this.placeList(this.list);
  }

  private closeList() {
    this.list.hidden = true;
    this.options = [];
  }

  private accept(i: number) {
    const name = this.options[i];
    if (!name) return;
    const at = this.field.selectionStart;
    const word = /[A-Za-z][A-Za-z0-9.]*$/.exec(this.field.value.slice(0, at))![0];
    this.closeList();
    this.splice(at - word.length, at, `${name}(`);
  }

  private showHint() {
    const call = this.list.hidden ? enclosingCall(this.text, this.field.selectionStart, listSep) : null;
    const sig = call && SIGNATURES[call.name];
    if (!call || !sig) {
      this.hint.hidden = true;
      return;
    }
    const args = sig[0].split(", ");
    this.hint.replaceChildren(`${call.name}(`);
    args.forEach((a, i) => {
      const el = document.createElement(i === Math.min(call.arg, args.length - 1) ? "b" : "span");
      el.textContent = a;
      this.hint.append(i ? `${listSep} ` : "", el);
    });
    this.hint.append(")");
    this.hint.hidden = false;
    this.placeList(this.hint);
  }

  private placeList(el: HTMLElement) {
    const b = this.field.getBoundingClientRect();
    const below = b.bottom + 3 + el.offsetHeight < innerHeight;
    el.style.left = `${Math.max(4, Math.min(b.left, innerWidth - el.offsetWidth - 8))}px`;
    el.style.top = `${below ? b.bottom + 3 : b.top - el.offsetHeight - 3}px`;
  }

  // --- appearance ---

  private update() {
    const refs = findRefs(this.text);
    const seen: string[] = [];
    this.grid.refs = refs.flatMap((t) => {
      const key = this.text.slice(t.start, t.end).toUpperCase().replaceAll("$", "");
      if (!seen.includes(key)) seen.push(key);
      const onSheet = t.sheet ? t.sheet.toLowerCase() === book.sheet.name.toLowerCase() : book.active === this.home.sheet;
      return onSheet ? [{ range: t.range, color: refColor(seen.indexOf(key)) }] : [];
    });
    this.place();
    this.showHint();
    this.grid.draw();
    this.onMode();
  }

  /** Puts the cell editor over its cell and lets it grow with the text. */
  place() {
    const el = this.cell;
    const on = this.editing && book.active === this.home.sheet;
    el.classList.toggle("on", on);
    const [r, c] = this.editing ? [this.home.r, this.home.c] : this.grid.active;
    const m = book.mergeAt(book.sheet, r, c) ?? cellRange(r, c);
    const b = this.grid.box(m);
    const st = this.grid.styleAt(r, c);
    el.style.left = `${b.x - 1}px`;
    el.style.top = `${b.y - 1}px`;
    if (!on) {
      el.style.width = "10px";
      el.style.height = `${b.h}px`;
      return;
    }
    const z = this.grid.zoom;
    el.style.font = `${st.italic ? "italic " : ""}${st.bold ? "bold " : ""}${(st.size * 4 * z) / 3}px/1.25 ${fontStack(st.font)}`;
    el.style.color = st.color ?? "";
    el.style.background = st.fill ?? "#fff";
    el.style.whiteSpace = "pre";
    const room = this.grid.root.clientWidth - b.x - 20;
    el.style.width = `${b.w + 1}px`;
    el.style.height = `${b.h + 1}px`;
    el.style.width = `${Math.max(b.w + 1, Math.min(room, el.scrollWidth + 6))}px`;
    if (el.scrollWidth > el.clientWidth) el.style.whiteSpace = "pre-wrap";
    el.style.height = `${Math.max(b.h + 1, Math.min(el.scrollHeight + 2, this.grid.root.clientHeight - b.y - 20))}px`;
  }
}
