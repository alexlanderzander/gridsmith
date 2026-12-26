/** The ribbon: tabs, groups and buttons, laid out where Excel users expect them. */

import { type Style, book } from "./book";
import type { Commands } from "./commands";
import { SIGNATURES } from "./functions";
import { icon } from "./icons";
import { isCell } from "./refs";
import { country } from "./region";
import { $, type Item, h, menu, problem } from "./ui";

const FONTS = ["Aptos", "Arial", "Calibri", "Cambria", "Consolas", "Courier New", "Georgia", "Segoe UI", "Tahoma", "Times New Roman", "Trebuchet MS", "Verdana"];
const SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];

const SYMBOL = country === "GB" ? "£" : ["US", "CA", "AU", "NZ"].includes(country ?? "") ? "$" : "€";
const money = (s: string) => (s === "€" ? '#,##0.00 "€"' : `${s}#,##0.00`);

export const FORMATS: [label: string, code: string][] = [
  ["General", "General"],
  ["Number", "0.00"],
  ["Number with separators", "#,##0.00"],
  ["Currency", money(SYMBOL)],
  ["Accounting", SYMBOL === "€" ? '#,##0.00 "€";(#,##0.00 "€")' : `${SYMBOL}#,##0.00;(${SYMBOL}#,##0.00)`],
  ...["€", "$", "£"].filter((s) => s !== SYMBOL).map((s): [string, string] => [`Currency (${s})`, money(s)]),
  ["Percentage", "0.00%"],
  ["Scientific", "0.00E+00"],
  ["Date (2024-03-14)", "yyyy-mm-dd"],
  ["Date (14.03.2024)", "dd.mm.yyyy"],
  ["Date (3/14/2024)", "m/d/yyyy"],
  ["Date (14 Mar 2024)", "d mmm yyyy"],
  ["Time", "hh:mm:ss"],
  ["Text", "@"],
];

const COLORS = [
  ["#ffffff", "#000000", "#e8e8e8", "#3b4a54", "#1f6f8b", "#d9722e", "#3f8f5b", "#8a5fb0", "#c9a227", "#b83c4b"],
  ["#f2f2f2", "#7f7f7f", "#d0d0d0", "#d5dce1", "#d2e6ed", "#f8e1d3", "#d8ecdf", "#e6dcf0", "#f7edcb", "#f4d6da"],
  ["#d9d9d9", "#595959", "#aeaeae", "#abb9c3", "#a5cddb", "#f1c3a7", "#b1d9bf", "#cdb9e1", "#efdb97", "#e9adb5"],
  ["#bfbfbf", "#404040", "#757575", "#5f7686", "#4f9ab3", "#e39a6b", "#7dbb92", "#ad8dcb", "#e0c25a", "#d67583"],
  ["#a6a6a6", "#262626", "#4a4a4a", "#26313a", "#154c60", "#9c4f1d", "#2b6340", "#5f3f7d", "#8c701a", "#7f2833"],
  ["#c00000", "#ff0000", "#ffc000", "#ffff00", "#92d050", "#00b050", "#00b0f0", "#0070c0", "#002060", "#7030a0"],
];

type Sync = (st: Style) => void;

export class Ribbon {
  private syncs: Sync[] = [];
  private lastFill = "#ffff00";
  private lastColor = "#c00000";

  constructor(
    private cmd: Commands,
    private app: {
      file(): void;
      open(): void;
      find(replace: boolean): void;
      history(): void;
      functionList(): void;
    },
  ) {
    const tabs = ["File", "Home", "Insert", "Formulas", "Data", "View"];
    $("tabs").replaceChildren(
      ...tabs.map((t) =>
        h("button", { role: "tab", "data-tab": t, class: t === "File" ? "file" : "", onclick: () => (t === "File" ? this.app.file() : this.show(t)) }, t),
      ),
    );
    // Buttons mustn't take the focus away from the cell, or typing would go nowhere.
    for (const id of ["ribbon", "tabs", "quick"]) {
      $(id).addEventListener("pointerdown", (e) => {
        if (!(e.target as HTMLElement).closest("input, select")) e.preventDefault();
      });
    }
    this.show("Home");
  }

  show(tab: string) {
    this.syncs = [];
    for (const b of $("tabs").querySelectorAll<HTMLElement>("button")) b.setAttribute("aria-selected", String(b.dataset.tab === tab));
    const groups = { Home: this.home, Insert: this.insert, Formulas: this.formulas, Data: this.data, View: this.viewTab }[tab]!.call(this);
    $("ribbon").replaceChildren(...groups);
    this.sync();
  }

  sync() {
    if (!book.sheets.length) return;
    const st = this.cmd.grid.styleAt(...this.cmd.grid.active);
    if (st) for (const f of this.syncs) f(st);
  }

  // --- building blocks ---

  private group(name: string, ...rows: HTMLElement[]) {
    return h("div", { class: "group", role: "group", "aria-label": name }, h("div", { class: "group-body" }, ...rows), h("div", { class: "group-name" }, name));
  }
  private rows(...rows: HTMLElement[][]) {
    return h("div", { class: "rows" }, ...rows.map((r) => h("div", { class: "row" }, ...r)));
  }
  private big(ic: string, label: string, title: string, run: (b: HTMLElement) => void, arrow = false) {
    const b = h("button", { class: "big", title, onclick: () => run(b) }, icon(ic, 24), h("span", {}, label), arrow && icon("down", 10));
    return b;
  }
  private small(ic: string, title: string, run: (b: HTMLElement) => void, on?: (st: Style) => boolean, label = "", arrow = false): HTMLButtonElement {
    const b = h("button", { class: label ? "small text" : "small", title, "aria-label": title, onclick: () => run(b) }, icon(ic), label, arrow && icon("down", 10));
    if (on) this.syncs.push((st) => b.setAttribute("aria-pressed", String(on(st))));
    return b;
  }
  private letter(text: string, css: string, title: string, run: () => void, on: (st: Style) => boolean) {
    const b = h("button", { class: `small letter ${css}`, title, "aria-label": title, onclick: run }, text);
    this.syncs.push((st) => b.setAttribute("aria-pressed", String(on(st))));
    return b;
  }
  private menuButton(ic: string, label: string, title: string, items: () => Item[]) {
    return this.small(ic, title, (b) => menu(b, items()), undefined, label, true);
  }

  private colorButton(ic: string, title: string, last: () => string, pick: (c: string | null) => void, none: string) {
    const bar = h("i", { class: "swatch" });
    const paint = () => (bar.style.background = last());
    paint();
    const use = (c: string | null) => {
      pick(c);
      paint();
    };
    const main = h("button", { class: "small color", title, "aria-label": title, onclick: () => use(last()) }, ic === "A" ? h("b", {}, "A") : icon(ic), bar);
    const more = h("button", { class: "arrow", title: `${title}: more`, "aria-label": `${title}: more` }, icon("down", 10));
    more.addEventListener("click", () => menu(more, [{ custom: (close) => palette(none, (c) => (close(), use(c))) }]));
    return h("span", { class: "split" }, main, more);
  }

  // --- tabs ---

  private home() {
    const c = this.cmd;
    const font = h("select", { class: "font", title: "Font", "aria-label": "Font", onchange: () => (c.style({ font: font.value }), c.editor.focus()) });
    const size = h("input", { class: "size", title: "Font size", "aria-label": "Font size", type: "text", inputMode: "decimal", autocomplete: "off" });
    const sizeMore: HTMLElement = h("button", { class: "arrow", title: "Font sizes", "aria-label": "Font sizes" }, icon("down", 10));
    sizeMore.addEventListener("click", () => menu(sizeMore, SIZES.map((s) => ({ label: String(s), run: () => void c.style({ size: s }) }))));
    const useSize = () => {
      const n = Number(size.value.replace(",", "."));
      if (n >= 1 && n <= 409) void c.style({ size: n });
      else if (size.value) void problem("Font size must be between 1 and 409.");
    };
    size.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        useSize();
        c.editor.focus();
      } else if (e.key === "Escape") c.editor.focus();
      else return;
      e.preventDefault();
    });
    this.syncs.push((st) => {
      const names = FONTS.includes(st.font) ? FONTS : [st.font, ...FONTS];
      if (font.options.length !== names.length || font.options[0]?.value !== names[0]) font.replaceChildren(...names.map((f) => h("option", { value: f }, f)));
      font.value = st.font;
      if (document.activeElement !== size) size.value = String(st.size);
    });

    const format = h("button", { class: "drop", title: "Number format" }, h("span"), icon("down", 10));
    format.addEventListener("click", () => {
      const now = c.grid.styleAt(...c.grid.active).num_fmt;
      menu(format, FORMATS.map(([label, code]) => ({ label, checked: code === now, run: () => void c.style({ num_fmt: code }) })));
    });
    this.syncs.push((st) => (format.firstElementChild!.textContent = FORMATS.find((f) => f[1] === st.num_fmt)?.[0].replace(/ \(\d.*/, "") ?? "Custom"));

    const align = (v: string) => (st: Style) => st.align === v;
    const setAlign = (v: string) => () => void c.style({ align: c.grid.styleAt(...c.grid.active).align === v ? null : v });
    const valign = (v: string) => (st: Style) => (st.valign ?? "bottom") === v;

    return [
      this.group(
        "Clipboard",
        this.big("paste", "Paste", "Paste (Ctrl+V)", () => void c.pasteButton()),
        this.rows(
          [this.small("cut", "Cut (Ctrl+X)", () => void c.copy(true)), this.small("copy", "Copy (Ctrl+C)", () => void c.copy(false))],
          [this.small("values", "Paste values only (Ctrl+Shift+V)", () => void c.pasteButton(true)), this.small("painter", "Copy formatting to other cells", () => c.paint(), () => !!c.painting)],
        ),
      ),
      this.group(
        "Font",
        this.rows(
          [
            font,
            h("span", { class: "split" }, size, sizeMore),
            this.small("bigger", "Bigger text", () => void c.fontSize(1)),
            this.small("smaller", "Smaller text", () => void c.fontSize(-1)),
          ],
          [
            this.letter("B", "b", "Bold (Ctrl+B)", () => void c.toggle("bold"), (s) => s.bold),
            this.letter("I", "i", "Italic (Ctrl+I)", () => void c.toggle("italic"), (s) => s.italic),
            this.letter("U", "u", "Underline (Ctrl+U)", () => void c.toggle("underline"), (s) => s.underline),
            this.letter("S", "s", "Strikethrough (Ctrl+5)", () => void c.toggle("strike"), (s) => s.strike),
            this.menuButton("borders", "", "Borders", () => this.borderItems()),
            this.colorButton("fill", "Fill colour", () => this.lastFill, (v) => ((this.lastFill = v ?? this.lastFill), void c.style({ fill: v })), "No fill"),
            this.colorButton("A", "Text colour", () => this.lastColor, (v) => ((this.lastColor = v ?? this.lastColor), void c.style({ color: v })), "Automatic"),
          ],
        ),
      ),
      this.group(
        "Alignment",
        this.rows(
          [
            this.small("al-top", "Align top", () => void c.style({ valign: "top" }), valign("top")),
            this.small("al-mid", "Align middle", () => void c.style({ valign: "middle" }), valign("middle")),
            this.small("al-bot", "Align bottom", () => void c.style({ valign: "bottom" }), valign("bottom")),
            this.small("wrap", "Wrap long text", () => void c.toggle("wrap"), (s) => s.wrap, "Wrap text"),
          ],
          [
            this.small("al-left", "Align left", setAlign("left"), align("left")),
            this.small("al-center", "Centre", setAlign("center"), align("center")),
            this.small("al-right", "Align right", setAlign("right"), align("right")),
            this.small("merge", "Merge the selected cells and centre", () => void c.toggleMerge(), () => !!book.mergeAt(book.sheet, ...c.grid.active), "Merge & centre"),
          ],
        ),
      ),
      this.group(
        "Number",
        this.rows(
          [format],
          [
            this.letter(SYMBOL, "", "Currency", () => void c.style({ num_fmt: money(SYMBOL) }), (s) => s.num_fmt === money(SYMBOL)),
            this.letter("%", "", "Percentage (Ctrl+Shift+5)", () => void c.style({ num_fmt: "0%" }), (s) => s.num_fmt.includes("%")),
            this.letter(",", "", "Thousands separator", () => void c.style({ num_fmt: "#,##0.00" }), (s) => s.num_fmt === "#,##0.00"),
            this.small("dec-more", "More decimals", () => void c.decimals(1)),
            this.small("dec-less", "Fewer decimals", () => void c.decimals(-1)),
          ],
        ),
      ),
      this.group(
        "Cells",
        this.rows(
          [this.menuButton("insert", "Insert", "Insert cells", () => this.insertItems()), this.menuButton("delete", "Delete", "Delete cells", () => this.deleteItems())],
          [this.menuButton("cols", "Row & column size", "Row and column size", () => this.sizeItems())],
        ),
      ),
      this.group(
        "Editing",
        this.rows(
          [this.menuButton("sum", "AutoSum", "AutoSum (Alt+=)", () => this.sumItems()), this.menuButton("sort", "Sort", "Sort", () => this.sortItems())],
          [
            this.menuButton("clear", "Clear", "Clear", () => [
              { label: "Everything", run: () => void c.clear("all") },
              { label: "Formatting only", run: () => void c.clear("formats") },
              { label: "Contents only", keys: "Delete", run: () => void c.clear("contents") },
            ]),
            this.menuButton("find", "Find", "Find and select", () => [
              { label: "Find…", keys: "Ctrl+F", run: () => this.app.find(false) },
              { label: "Replace…", keys: "Ctrl+H", run: () => this.app.find(true) },
              { label: "Go to…", keys: "Ctrl+G", run: () => $("name-box").focus() },
            ]),
          ],
        ),
      ),
    ];
  }

  private insert() {
    const c = this.cmd;
    return [
      this.group(
        "Cells",
        this.big("rows", "Rows", "Insert rows above the selection", () => void c.insert("rows")),
        this.big("cols", "Columns", "Insert columns left of the selection", () => void c.insert("cols")),
      ),
      this.group("Sheets", this.big("sheet", "Sheet", "New sheet (Shift+F11)", () => void c.addSheet())),
      this.group("Function", this.big("fx", "Function", "Insert function (Shift+F3)", () => this.app.functionList())),
      this.group(
        "Date and time",
        this.rows(
          [this.small("history", "Insert today's date (Ctrl+;)", () => void c.stamp("date"), undefined, "Today's date")],
          [this.small("history", "Insert the current time (Ctrl+Shift+;)", () => void c.stamp("time"), undefined, "Current time")],
        ),
      ),
    ];
  }

  private formulas() {
    const pick = (names: string[]) => (): Item[] => names.map((n) => ({ label: `${n}  –  ${SIGNATURES[n]?.[1] ?? ""}`, run: () => void this.cmd.insertFunction(n) }));
    return [
      this.group(
        "Function library",
        this.big("fx", "Insert function", "Insert function (Shift+F3)", () => this.app.functionList()),
        this.big("sum", "AutoSum", "AutoSum (Alt+=)", (b) => menu(b, this.sumItems()), true),
        this.rows(
          [
            this.menuButton("calc", "Logical", "Logical functions", pick(["IF", "IFS", "IFERROR", "IFNA", "SWITCH", "AND", "OR", "NOT"])),
            this.menuButton("find", "Lookup", "Lookup functions", pick(["XLOOKUP", "VLOOKUP", "HLOOKUP", "INDEX", "MATCH", "CHOOSE"])),
            this.menuButton("file", "Text", "Text functions", pick(["LEFT", "RIGHT", "MID", "LEN", "TRIM", "UPPER", "LOWER", "PROPER", "TEXTJOIN", "SUBSTITUTE", "SEARCH", "TEXT", "VALUE"])),
          ],
          [
            this.menuButton("sum", "Math", "Math functions", pick(["SUM", "SUMIF", "SUMIFS", "SUMPRODUCT", "ROUND", "ROUNDUP", "ROUNDDOWN", "MOD", "ABS", "COUNTIF", "COUNTIFS", "AVERAGEIF"])),
            this.menuButton("history", "Date", "Date functions", pick(["TODAY", "NOW", "DATE", "YEAR", "MONTH", "DAY", "WEEKDAY", "EDATE", "EOMONTH", "DATEDIF", "NETWORKDAYS", "WORKDAY"])),
            this.menuButton("values", "Financial", "Financial functions", pick(["PMT", "PV", "FV", "NPV", "IRR"])),
          ],
        ),
      ),
      this.group("Calculation", this.big("calc", "Calculate now", "Recalculate everything (F9)", () => void this.cmd.recalculate())),
    ];
  }

  private data() {
    const c = this.cmd;
    return [
      this.group("Get data", this.big("open", "From file", "Open a copy of an Excel or CSV file", () => this.app.open())),
      this.group(
        "Sort",
        this.big("asc", "A to Z", "Sort by the current column, smallest first", () => void c.sort(true)),
        this.big("desc", "Z to A", "Sort by the current column, largest first", () => void c.sort(false)),
      ),
      this.group(
        "Fill",
        this.rows(
          [this.small("fill-down", "Repeat the first row downwards (Ctrl+D)", () => void c.fillSelection("down"), undefined, "Fill down")],
          [this.small("redo", "Repeat the first column to the right (Ctrl+R)", () => void c.fillSelection("right"), undefined, "Fill right")],
        ),
      ),
      this.group("Find", this.big("find", "Find & replace", "Find and replace (Ctrl+H)", () => this.app.find(true))),
    ];
  }

  private viewTab() {
    const c = this.cmd;
    const lines: HTMLElement = this.small("lines", "Show gridlines", () => ((c.grid.gridlines = !c.grid.gridlines), c.grid.draw(), this.sync()), () => c.grid.gridlines, "Gridlines");
    return [
      this.group(
        "Window",
        this.big("freeze", "Freeze panes", "Keep rows or columns in view while scrolling", (b) => {
          const [r, col] = c.grid.active;
          const s = book.sheet;
          menu(b, [
            { label: "Freeze up to the selected cell", off: !r && !col, run: () => void c.freeze(r, col) },
            { label: "Freeze top row", run: () => void c.freeze(1, 0) },
            { label: "Freeze first column", run: () => void c.freeze(0, 1) },
            "-",
            { label: "Unfreeze", off: !s.freeze_rows && !s.freeze_cols, run: () => void c.freeze(0, 0) },
          ]);
        }, true),
      ),
      this.group("Show", this.rows([lines], [this.small("history", "Show versions and changes", () => this.app.history(), () => !$("history").hidden, "History")])),
      this.group(
        "Zoom",
        this.big("find", "100%", "Back to normal size", () => c.grid.setZoom(1)),
        this.rows([this.small("plus", "Zoom in", () => c.grid.setZoom(c.grid.zoom + 0.1), undefined, "Zoom in")], [this.small("minus", "Zoom out", () => c.grid.setZoom(c.grid.zoom - 0.1), undefined, "Zoom out")]),
      ),
    ];
  }

  // --- menus shared with the right-click menus ---

  insertItems(): Item[] {
    return [
      { label: "Rows above", icon: "rows", run: () => void this.cmd.insert("rows") },
      { label: "Columns to the left", icon: "cols", run: () => void this.cmd.insert("cols") },
      "-",
      { label: "Sheet", icon: "sheet", keys: "Shift+F11", run: () => void this.cmd.addSheet() },
    ];
  }
  deleteItems(): Item[] {
    return [
      { label: "Selected rows", icon: "rows", run: () => void this.cmd.remove("rows") },
      { label: "Selected columns", icon: "cols", run: () => void this.cmd.remove("cols") },
    ];
  }
  sizeItems(): Item[] {
    const c = this.cmd;
    const g = c.grid.current;
    return [
      { label: "Row height…", run: () => void c.askSize("row") },
      { label: "Fit row height", run: () => void c.autofit("row", g.r0, Math.min(g.r1, Math.max(g.r0, book.sheet.used[0]))) },
      { label: "Hide rows", run: () => void c.resize("row", g.r0, g.r1, 0) },
      { label: "Show hidden rows", run: () => void c.show("row") },
      "-",
      { label: "Column width…", run: () => void c.askSize("col") },
      { label: "Fit column width", run: () => void c.autofit("col", g.c0, Math.min(g.c1, Math.max(g.c0, book.sheet.used[1]))) },
      { label: "Hide columns", run: () => void c.resize("col", g.c0, g.c1, 0) },
      { label: "Show hidden columns", run: () => void c.show("col") },
    ];
  }
  private sumItems(): Item[] {
    const f = (label: string, fn: string, keys?: string): Item => ({ label, keys, run: () => void this.cmd.autoSum(fn) });
    return [f("Sum", "SUM", "Alt+="), f("Average", "AVERAGE"), f("Count numbers", "COUNT"), f("Maximum", "MAX"), f("Minimum", "MIN")];
  }
  sortItems(): Item[] {
    return [
      { label: "Smallest first (A to Z)", icon: "asc", run: () => void this.cmd.sort(true) },
      { label: "Largest first (Z to A)", icon: "desc", run: () => void this.cmd.sort(false) },
    ];
  }
  private borderItems(): Item[] {
    const b = (label: string, kind: string, style = "thin"): Item => ({ label, run: () => void this.cmd.border(kind, style) });
    const several = !isCell(this.cmd.grid.current);
    return [
      b("Bottom border", "bottom"),
      b("Top border", "top"),
      b("Left border", "left"),
      b("Right border", "right"),
      "-",
      b("No border", "none"),
      b("All borders", "all"),
      ...(several ? [b("Outside borders", "outside")] : []),
      b("Thick outside borders", "outside", "medium"),
      "-",
      b("Double bottom border", "bottom", "double"),
      b("Thick bottom border", "bottom", "medium"),
    ];
  }
}

function palette(none: string, pick: (c: string | null) => void): HTMLElement {
  const custom = h("input", { type: "color", "aria-label": "Custom colour" });
  custom.addEventListener("change", () => pick(custom.value));
  return h(
    "div",
    { class: "palette" },
    h("button", { class: "none", onclick: () => pick(null) }, none),
    ...COLORS.map((row) => h("div", { class: "row" }, ...row.map((c) => h("button", { class: "cell", title: c, "aria-label": c, style: `background:${c}`, onclick: () => pick(c) })))),
    h("label", { class: "custom" }, custom, "Custom colour…"),
  );
}
