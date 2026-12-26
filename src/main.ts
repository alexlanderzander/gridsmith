/** Starts the app and connects the keyboard, grid, ribbon and panels. */

import { invoke } from "@tauri-apps/api/core";
import { type Opened, type Stats, book } from "./book";
import { Commands } from "./commands";
import { Editor } from "./editor";
import { Grid } from "./grid";
import { icon } from "./icons";
import { Files, Find, History, SheetTabs, activeName, functionList } from "./panels";
import { MAX_COLS, MAX_ROWS, cellRange, isCell, rangeName } from "./refs";
import { dayFirst, decimal, group } from "./region";
import { FORMATS, Ribbon } from "./ribbon";
import { $, type Item, h, menu, notice, problem, toast } from "./ui";

const cellBox = $<HTMLTextAreaElement>("cell");
const bar = $<HTMLTextAreaElement>("fx");
const nameBox = $<HTMLInputElement>("name-box");

const grid: Grid = new Grid($("grid"), $<HTMLCanvasElement>("canvas"), $("scroller"), $("spacer"), {
  pointing: () => editor.canPoint(),
  point(g, phase) {
    if (!editor.canPoint()) return false;
    if (phase !== "up") editor.point(g, [g.r0, g.c0], [g.r1, g.c1]);
    return true;
  },
  beforeSelect() {
    tabFrom = null;
    if (editor.editing) void editor.commit();
    else cellBox.focus({ preventScroll: true });
    return true;
  },
  selected: () => selectionChanged(),
  edit: () => void editor.start("edit"),
  menu: (x, y, where) => menu({ x, y }, contextItems(where)),
  fill: (from, to) => void cmd.fill(from, to),
  fillDown: () => void cmd.fillDown(),
  move: (from, to, copy) => void cmd.move(from, to, copy),
  resize: (kind, from, to, size) => void cmd.resize(kind, from, to, size),
  autofit: (kind, from, to) => void cmd.autofit(kind, from, to),
  zoomed: () => {
    showZoom();
    editor.place();
  },
});
const editor: Editor = new Editor(grid, cellBox, bar, $("fn-list"), $("fn-hint"));
const cmd: Commands = new Commands(grid, editor);
let functions: string[] = [];

const files = new Files(cmd, show);
const history = new History(cmd);
const find = new Find(cmd);
new SheetTabs(cmd);
const ribbon = new Ribbon(cmd, {
  file: () => void files.page(),
  open: () => void files.open(),
  find: (replace) => void find.open(replace),
  history: () => {
    history.toggle();
    ribbon.sync();
  },
  functionList: () => void functionList(cmd, functions),
});

editor.onProblem = (m) => problem(m, "Check this formula");
editor.onCommitted = (sheet, r, c) => void cmd.widenFor(sheet, r, c);
editor.onMode = () => {
  const names = { ready: "Ready", enter: "Enter", edit: "Edit", point: "Point" };
  $("mode").textContent = names[editor.mode];
  for (const id of ["bar-ok", "bar-cancel"]) $<HTMLButtonElement>(id).disabled = !editor.editing;
};

function show(o: Opened) {
  editor.cancel();
  cmd.stopCopy();
  grid.forgetScroll();
  grid.ranges = [cellRange(0, 0)];
  grid.active = grid.anchor = grid.focus = [0, 0];
  book.open(o);
}

// --- keeping everything on screen up to date ---

const places = new Map<number, Pick<Grid, "ranges" | "active" | "anchor" | "focus">>();
let onSheet = 0;

book.onChange(() => {
  // Each sheet remembers its own selection.
  if (onSheet !== book.active) {
    if (onSheet && !editor.editing) places.set(onSheet, { ranges: grid.ranges, active: grid.active, anchor: grid.anchor, focus: grid.focus });
    onSheet = book.active;
    Object.assign(grid, places.get(book.active) ?? { ranges: [cellRange(0, 0)], active: [0, 0], anchor: [0, 0], focus: [0, 0] });
  }
  grid.refresh();
  $("doc-name").textContent = book.name;
  $("doc-state").textContent = book.draft ? (book.source ? `Copy of ${book.source}, not saved to a file yet` : "Not saved to a file yet") : "All changes saved";
  $<HTMLButtonElement>("undo").disabled = !book.canUndo;
  $<HTMLButtonElement>("redo").disabled = !book.canRedo;
  selectionChanged();
});

let ticket = 0;
let queued = false;
/** Refreshes what depends on the selection, at most once per frame. */
function selectionChanged() {
  if (queued || !book.sheets.length) return;
  queued = true;
  requestAnimationFrame(async () => {
    queued = false;
    ribbon.sync();
    editor.place();
    const [r, c] = grid.active;
    if (document.activeElement !== nameBox) nameBox.value = activeName(r, c);
    const mine = ++ticket;
    const [text, stats] = await Promise.all([book.input(book.active, r, c), invoke<Stats>("stats", { sheet: book.active, ranges: grid.ranges })]);
    if (mine !== ticket) return;
    if (!editor.editing) {
      bar.value = text;
      const g = grid.current;
      $("spoken").textContent = `${isCell(g) ? activeName(r, c) : rangeName(g)} ${grid.cell(r, c)?.t ?? ""}`;
    }
    showStats(stats);
  });
}

function showStats(s: Stats) {
  const fmt = grid.styleAt(...grid.active).num_fmt;
  const percent = fmt.includes("%");
  const num = (n: number) => (percent ? `${(n * 100).toLocaleString(undefined, { maximumFractionDigits: 2 })}%` : n.toLocaleString(undefined, { maximumFractionDigits: 6 }));
  const parts: [string, string][] = s.count < 2 ? [] : [["Count", s.count.toLocaleString()]];
  if (s.numbers > 1) {
    parts.unshift(["Average", num(s.sum / s.numbers)]);
    parts.push(["Min", num(s.min)], ["Max", num(s.max)], ["Sum", num(s.sum)]);
  }
  $("stats").replaceChildren(...parts.map(([k, v]) => h("button", { title: "Copy", onclick: () => void navigator.clipboard.writeText(v).then(() => toast(`Copied ${v}`)) }, `${k}: `, h("b", {}, v))));
}

function showZoom() {
  const p = Math.round(grid.zoom * 100);
  $("zoom-text").textContent = `${p}%`;
  $<HTMLInputElement>("zoom-range").value = String(p);
}

function contextItems(where: "cell" | "row" | "col"): Item[] {
  const clip: Item[] = [
    { label: "Cut", icon: "cut", keys: "Ctrl+X", run: () => void cmd.copy(true) },
    { label: "Copy", icon: "copy", keys: "Ctrl+C", run: () => void cmd.copy(false) },
    { label: "Paste", icon: "paste", keys: "Ctrl+V", run: () => void cmd.pasteButton() },
    { label: "Paste values only", icon: "values", keys: "Ctrl+Shift+V", run: () => void cmd.pasteButton(true) },
    "-",
  ];
  const clear: Item = { label: "Clear contents", icon: "clear", keys: "Delete", run: () => void cmd.clear("contents") };
  const g = grid.current;
  if (where === "cell") {
    return [
      ...clip,
      { label: "Insert rows above", icon: "rows", run: () => void cmd.insert("rows") },
      { label: "Insert columns to the left", icon: "cols", run: () => void cmd.insert("cols") },
      { label: "Delete rows", run: () => void cmd.remove("rows") },
      { label: "Delete columns", run: () => void cmd.remove("cols") },
      clear,
      "-",
      ...ribbon.sortItems(),
    ];
  }
  const [kind, plural, word] = where === "row" ? (["row", "rows", "row"] as const) : (["col", "cols", "column"] as const);
  const [from, to] = where === "row" ? [g.r0, g.r1] : [g.c0, g.c1];
  return [
    ...clip,
    { label: "Insert", icon: "insert", keys: "Ctrl++", run: () => void cmd.insert(plural) },
    { label: "Delete", icon: "delete", keys: "Ctrl+−", run: () => void cmd.remove(plural) },
    clear,
    "-",
    { label: where === "row" ? "Row height…" : "Column width…", run: () => void cmd.askSize(kind) },
    { label: `Fit to contents`, run: () => void cmd.autofit(kind, from, to) },
    { label: `Hide`, run: () => void cmd.resize(kind, from, to, 0) },
    { label: `Show hidden ${word}s`, run: () => void cmd.show(kind) },
  ];
}

// --- keyboard ---

const ARROWS: Record<string, [number, number]> = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] };
/** The column Tab was first pressed in, where Enter returns to. */
let tabFrom: number | null = null;
let pasteValues = false;

function step(dr: number, dc: number, extend = false) {
  const s = book.sheet;
  let [r, c] = extend ? grid.focus : grid.active;
  const m = extend ? undefined : book.mergeAt(s, r, c);
  if (dr) r = s.rows.visible(Math.min(MAX_ROWS - 1, Math.max(0, (m ? (dr > 0 ? m.r1 : m.r0) : r) + dr)), dr > 0 ? 1 : -1);
  if (dc) c = s.cols.visible(Math.min(MAX_COLS - 1, Math.max(0, (m ? (dc > 0 ? m.c1 : m.c0) : c) + dc)), dc > 0 ? 1 : -1);
  grid.select(r, c, extend ? "extend" : "new");
}

/** Enter and Tab: inside a selection they walk through it, otherwise they move on. */
function advance(dr: number, dc: number) {
  const g = grid.current;
  const merged = book.mergeAt(book.sheet, ...grid.active);
  if (!isCell(g) && !(merged && g.r0 === merged.r0 && g.r1 === merged.r1 && g.c0 === merged.c0 && g.c1 === merged.c1)) return grid.cycle(dr, dc);
  if (dc) {
    tabFrom ??= grid.active[1];
    const from = tabFrom;
    step(0, dc);
    tabFrom = from;
  } else {
    const back = tabFrom;
    step(dr, 0);
    if (back !== null) grid.select(grid.active[0], back);
    tabFrom = null;
  }
}

async function leave(dr: number, dc: number) {
  const ok = editor.commit();
  // Move right away, so fast typing lands in the next cell. A mistake brings the editor back.
  advance(dr, dc);
  await ok;
}

document.addEventListener("keydown", (e) => {
  const t = e.target as HTMLElement;
  if (document.querySelector("dialog[open]") || t.closest(".menu")) return;
  if (!$("file-page").hidden) {
    if (e.key === "Escape") files.close();
    return;
  }
  // If nothing has the focus, typing belongs to the sheet.
  if (t === document.body) cellBox.focus({ preventScroll: true });
  const ctrl = e.ctrlKey || e.metaKey;
  if (shortcut(e, ctrl)) {
    e.preventDefault();
    return;
  }
  if (t !== cellBox && t !== bar && t !== document.body) return;
  if (editor.editing) editKey(e, ctrl);
  else if (!e.isComposing) moveKey(e, ctrl);
});

/** Shortcuts that work anywhere, whether or not a cell is being edited. */
function shortcut(e: KeyboardEvent, ctrl: boolean): boolean {
  const k = e.key.toLowerCase();
  if (ctrl && !e.altKey) {
    if (k === "s") return void files.save(e.shiftKey), true;
    if (k === "o") return void files.open(), true;
    if (k === "n") return void files.create(), true;
    if (k === "f" && !e.shiftKey) return void find.open(false), true;
    if (k === "h") return void find.open(true), true;
    // The web view would otherwise print or reload the interface.
    if (k === "p" || k === "r" && editor.editing) return true;
  }
  if (e.key === "F12") return void files.save(true), true;
  if (e.key === "F5" || (ctrl && k === "g")) return nameBox.focus(), nameBox.select(), true;
  if (e.key === "F3" && e.shiftKey) return void functionList(cmd, functions), true;
  if (e.key === "F11" && e.shiftKey) return void cmd.addSheet(), true;
  if (e.key === "F9") return void cmd.recalculate(), true;
  if (e.key === "F7" || e.key === "F3") return true;
  return false;
}

function editKey(e: KeyboardEvent, ctrl: boolean) {
  if (editor.key(e)) return;
  const arrow = ARROWS[e.key];
  if (e.key === "Enter") {
    e.preventDefault();
    if (ctrl) void editor.commit(grid.ranges);
    else void leave(e.shiftKey ? -1 : 1, 0);
  } else if (e.key === "Tab") {
    e.preventDefault();
    void leave(0, e.shiftKey ? -1 : 1);
  } else if (e.key === "Escape") {
    e.preventDefault();
    editor.cancel();
  } else if (arrow && !ctrl && !e.altKey) {
    if (editor.pointBy(...arrow, e.shiftKey)) e.preventDefault();
    else if (editor.mode !== "edit" && !e.shiftKey && e.target === cellBox) {
      e.preventDefault();
      const done = editor.commit();
      step(...arrow);
      void done;
    }
  } else if (ctrl && (e.key === ";" || e.key === ":")) {
    e.preventDefault();
    void cmd.stamp(e.key === ";" ? "date" : "time");
  }
}

function moveKey(e: KeyboardEvent, ctrl: boolean) {
  const used = () => e.preventDefault();
  const arrow = ARROWS[e.key];
  const [r, c] = e.shiftKey ? grid.focus : grid.active;
  const how = e.shiftKey ? "extend" : "new";
  if (arrow || /^(Home|End|Page)/.test(e.key)) tabFrom = null;

  if (e.altKey) {
    if (e.key === "=") used(), void cmd.autoSum();
    else if (e.key === "PageDown") used(), grid.select(r, c + grid.pageCols(), how);
    else if (e.key === "PageUp") used(), grid.select(r, c - grid.pageCols(), how);
    // AltGr counts as Ctrl+Alt and is needed to type characters such as @ and €.
    return;
  }
  if (arrow) {
    used();
    if (ctrl) void cmd.edge(...arrow, e.shiftKey);
    else step(...arrow, e.shiftKey);
    return;
  }
  switch (e.key) {
    case "Enter":
      used();
      if (grid.ants && !ctrl) void cmd.paste(null).then(() => cmd.stopCopy());
      else advance(e.shiftKey ? -1 : 1, 0);
      return;
    case "Tab":
      used();
      return advance(0, e.shiftKey ? -1 : 1);
    case "Home":
      used();
      return grid.select(ctrl ? book.sheet.freeze_rows : r, book.sheet.freeze_cols, how);
    case "End":
      used();
      if (ctrl) grid.select(Math.max(0, book.sheet.used[0] - 1), Math.max(0, book.sheet.used[1] - 1), how);
      return;
    case "PageDown":
    case "PageUp": {
      used();
      const by = e.key === "PageDown" ? 1 : -1;
      if (ctrl) return cmd.nextSheet(by);
      return grid.select(r + by * grid.pageRows(), c, how);
    }
    case "Delete":
      used();
      return void cmd.clear("contents");
    case "Backspace":
      used();
      return void (ctrl ? grid.reveal(...grid.active) : editor.start("enter", ""));
    case "Escape":
      return cmd.stopCopy();
    case "F2":
      used();
      return void editor.start("edit");
    case "F4":
    case "F1":
      return used();
    case " ":
      if (!ctrl && !e.shiftKey) return;
      used();
      if (ctrl && e.shiftKey) return void cmd.selectAll();
      grid.selectRange(ctrl ? { ...grid.current, r0: 0, r1: MAX_ROWS - 1 } : { ...grid.current, c0: 0, c1: MAX_COLS - 1 }, false);
      grid.active = [r, c];
      return grid.changedSelection();
  }
  if (!ctrl) return;
  const code = e.code;
  const k = e.key.toLowerCase();
  if (k === "v") {
    // The paste event that follows carries the text.
    pasteValues = e.shiftKey;
    return;
  }
  const run: Record<string, () => unknown> = {
    a: () => cmd.selectAll(),
    b: () => cmd.toggle("bold"),
    i: () => cmd.toggle("italic"),
    u: () => cmd.toggle("underline"),
    c: () => cmd.copy(false),
    x: () => cmd.copy(true),
    z: () => cmd.step(e.shiftKey ? "redo" : "undo"),
    y: () => cmd.step("redo"),
    d: () => cmd.fillSelection("down"),
    r: () => cmd.fillSelection("right"),
    ";": () => cmd.stamp("date"),
    ":": () => cmd.stamp("time"),
    "-": () => cmd.insertOrDelete("delete"),
    "+": () => cmd.insertOrDelete("insert"),
  };
  // Number formats use the key's position, since Shift changes the character.
  const digits: Record<string, () => unknown> = {
    Digit1: () => cmd.style({ num_fmt: "#,##0.00" }),
    Digit2: () => cmd.style({ num_fmt: "hh:mm" }),
    Digit3: () => cmd.style({ num_fmt: "d mmm yyyy" }),
    Digit4: () => cmd.style({ num_fmt: FORMATS[3][1] }),
    Digit5: () => cmd.style({ num_fmt: "0%" }),
  };
  const f = (e.shiftKey ? digits[code] : code === "Digit5" ? () => cmd.toggle("strike") : undefined) ?? run[k];
  if (!f) return;
  used();
  void f();
}

for (const el of [cellBox, bar]) {
  el.addEventListener("paste", (e) => {
    if (editor.editing) return;
    e.preventDefault();
    const valuesOnly = pasteValues;
    pasteValues = false;
    void cmd.paste(e.clipboardData?.getData("text/plain") ?? null, valuesOnly);
  });
}

// --- controls around the grid ---

const quick = (id: string, ic: string, title: string, run: () => void) => h("button", { id, title, "aria-label": title, onclick: run }, icon(ic));
$("quick").append(
  quick("save", "save", "Save (Ctrl+S)", () => void files.save()),
  quick("undo", "undo", "Undo (Ctrl+Z)", () => void cmd.step("undo")),
  quick("redo", "redo", "Redo (Ctrl+Y)", () => void cmd.step("redo")),
);
$("top-right").append(
  h("button", { title: "Versions and changes", onclick: () => (history.toggle(), ribbon.sync()) }, icon("history"), "History"),
);

const fixed: [string, string, () => void][] = [
  ["bar-cancel", "close", () => editor.cancel()],
  ["bar-ok", "check", () => void editor.commit()],
  ["bar-fx", "fx", () => void functionList(cmd, functions)],
  ["bar-more", "down", () => {
    $("bar").classList.toggle("tall");
    grid.layout();
  }],
  ["add-sheet", "plus", () => void cmd.addSheet()],
  ["zoom-out", "minus", () => grid.setZoom(grid.zoom - 0.1)],
  ["zoom-in", "plus", () => grid.setZoom(grid.zoom + 0.1)],
];
for (const [id, ic, run] of fixed) {
  $(id).append(icon(ic, 14));
  $(id).addEventListener("pointerdown", (e) => e.preventDefault());
  $(id).addEventListener("click", run);
}
$("zoom-text").addEventListener("click", () => grid.setZoom(1));
$("zoom-range").addEventListener("input", (e) => grid.setZoom(Number((e.target as HTMLInputElement).value) / 100));
$("zoom-range").addEventListener("change", () => editor.focus());

nameBox.addEventListener("focus", () => nameBox.select());
nameBox.addEventListener("keydown", async (e) => {
  if (e.key === "Escape") return editor.focus();
  if (e.key !== "Enter") return;
  e.preventDefault();
  if (await cmd.goTo(nameBox.value)) editor.focus();
  else {
    await problem("Type a cell such as B7, an area such as A1:C10, or Sheet2!A1.", "That isn't a cell");
    nameBox.select();
  }
});
nameBox.addEventListener("blur", () => selectionChanged());

// The format painter applies as soon as the mouse button is released.
$("scroller").addEventListener("pointerup", () => {
  const st = cmd.painting;
  if (!st) return;
  cmd.painting = null;
  void cmd.style(st);
});
$("scroller").addEventListener("scroll", () => editor.place());
addEventListener("contextmenu", (e) => {
  if (!(e.target as HTMLElement).closest("textarea, input")) e.preventDefault();
});
// Clicking an empty part of the window shouldn't stop typing from working.
addEventListener("pointerup", () => {
  if (document.activeElement === document.body && $("file-page").hidden) editor.focus();
});
addEventListener("focus", () => {
  if (document.activeElement === document.body && $("file-page").hidden) editor.focus();
});

// --- start ---

const started = await invoke<{ opened: Opened; functions: string[]; problem: string | null }>("start", {
  offset: -new Date().getTimezoneOffset(),
  decimal,
  group,
  dayFirst,
});
functions = editor.functions = started.functions;
show(started.opened);
showZoom();
editor.onMode();
editor.focus();
if (started.problem) void problem(started.problem, "The file couldn't be opened");
else if (started.opened.report && started.opened.source) files.reported(started.opened.report, started.opened.source);
else if (started.opened.source) notice(`This is a copy of ${started.opened.source}. The original stays unchanged.`);
else void files.offerDrafts();
