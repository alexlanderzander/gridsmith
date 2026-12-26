/** The File page, history panel, find box, function list, sheet tabs and import report. */

import { invoke } from "@tauri-apps/api/core";
import { type Opened, type Report, type Sheet, book } from "./book";
import type { Commands } from "./commands";
import { SIGNATURES } from "./functions";
import { icon } from "./icons";
import { cellName } from "./refs";
import { $, ask, confirm, dialog, h, menu, notice, problem, toast, when } from "./ui";

interface Recent {
  id: string;
  name: string;
  folder: string;
  draft: boolean;
  time: number;
}

// --- files ---

export class Files {
  private busy = false;

  constructor(
    private cmd: Commands,
    private shown: (o: Opened) => void,
  ) {}

  /** Runs one file action at a time and shows any problem. */
  private async run(f: () => Promise<void>) {
    if (this.busy || !(await this.cmd.editor.commit())) return;
    this.busy = true;
    try {
      await f();
    } catch (e) {
      await problem(e);
    } finally {
      this.busy = false;
      this.cmd.editor.focus();
    }
  }

  private accept(o: Opened | null) {
    if (!o) return;
    this.close();
    this.shown(o);
    if (o.report && o.source) this.reported(o.report, o.source);
    else if (o.source) notice(`This is a copy of ${o.source}. The original stays unchanged.`);
    else $("notice").hidden = true;
  }

  create = () => this.run(async () => this.accept(await invoke<Opened>("new_workbook")));
  open = () => this.run(async () => this.accept(await invoke<Opened | null>("open_dialog")));
  private recent = (id: string) => this.run(async () => this.accept(await invoke<Opened>("open_recent", { id })));

  save = (askWhere = false) =>
    this.run(async () => {
      const r = await invoke<{ name: string } | null>("save", { ask: askWhere });
      if (!r) return;
      book.name = r.name;
      book.draft = false;
      this.close();
      book.changed();
      toast("Saved, with a version you can go back to");
    });

  export = (kind: "xlsx" | "csv") =>
    this.run(async () => {
      const r = await invoke<{ name: string; replaced: string[] } | null>("export", { kind, sheet: book.active });
      if (!r) return;
      this.close();
      if (!r.replaced.length) return toast(`Exported ${r.name}`);
      const list = r.replaced.slice(0, 200);
      await dialog(
        `Exported ${r.name}`,
        [
          h("p", {}, "These cells have formulas that reach outside the workbook. For safety they were exported as plain values:"),
          h("ul", { class: "cells" }, ...list.map((c) => h("li", {}, c))),
          r.replaced.length > list.length && h("p", {}, `…and ${r.replaced.length - list.length} more.`),
        ],
        [{ label: "OK", value: "ok", main: true }],
      );
    });

  reported(r: Report, source: string) {
    const lost = r.dropped.length + r.kept_total + r.different_total;
    const text = `This is a copy of ${source}. The original stays unchanged.`;
    if (!lost) return notice(`${text} Everything in it was carried over.`);
    notice(`${text} Some things couldn't be carried over fully.`, [{ label: "See what", run: () => void this.details(r) }]);
  }

  private details(r: Report) {
    const list = (notes: Report["kept"], total: number) => [
      h("ul", { class: "cells" }, ...notes.map((n) => h("li", {}, h("b", {}, `${n.sheet}!${n.cell}`), ` ${n.note}`))),
      total > notes.length && h("p", {}, `…and ${total - notes.length} more.`),
    ];
    return dialog(
      "What was carried over",
      [
        h("p", {}, `${r.sheets} sheet${r.sheets === 1 ? "" : "s"}, ${r.cells.toLocaleString()} cells and ${r.formulas.toLocaleString()} formulas were read.`),
        r.dropped.length > 0 && h("h3", {}, "Left out of this copy"),
        r.dropped.length > 0 && h("ul", {}, ...r.dropped.map((d) => h("li", {}, d))),
        r.kept_total > 0 && h("h3", {}, "Formulas showing Excel's last result"),
        r.kept_total > 0 && h("p", {}, "Gridsmith can't calculate these. They're marked with an orange corner and won't update."),
        ...(r.kept_total ? list(r.kept, r.kept_total) : []),
        r.different_total > 0 && h("h3", {}, "Results that differ from Excel's"),
        ...(r.different_total ? list(r.different, r.different_total) : []),
      ],
      [{ label: "Close", value: "ok", main: true }],
      true,
    );
  }

  close() {
    $("file-page").hidden = true;
    this.cmd.editor.focus();
  }

  async page() {
    if (!(await this.cmd.editor.commit())) return;
    const page = $("file-page");
    const list = h("div", { class: "recent" });
    const action = (ic: string, label: string, help: string, run: () => void) => h("button", { class: "file-action", onclick: run }, icon(ic, 20), h("span", {}, h("b", {}, label), h("small", {}, help)));
    page.replaceChildren(
      h(
        "nav",
        {},
        h("button", { class: "back", onclick: () => this.close(), "aria-label": "Back to the workbook" }, icon("back", 20)),
        action("file", "New", "Start an empty workbook", this.create),
        action("open", "Open", "Gridsmith, Excel or CSV", this.open),
        action("save", "Save", "Keeps a version too", () => this.save()),
        action("save", "Save as", "Under another name", () => this.save(true)),
        action("export", "Export to Excel", "An .xlsx file", () => this.export("xlsx")),
        action("export", "Export to CSV", "This sheet, values only", () => this.export("csv")),
      ),
      h("section", {}, h("h1", {}, "Recent"), list),
    );
    page.hidden = false;
    page.querySelector<HTMLElement>("nav button:nth-child(2)")!.focus();
    await this.fillRecent(list);
  }

  private async fillRecent(list: HTMLElement) {
    const items = await invoke<Recent[]>("recent").catch(() => []);
    if (!items.length) return list.replaceChildren(h("p", {}, "Workbooks you open or save will be listed here."));
    list.replaceChildren(
      ...items.map((r) =>
        h(
          "div",
          { class: "recent-row" },
          h("button", { onclick: () => void this.recent(r.id) }, icon("file", 20), h("span", {}, h("b", {}, r.name), h("small", {}, r.draft ? "Not saved yet" : r.folder)), h("time", {}, when(r.time))),
          r.draft &&
            h("button", { class: "x", title: `Delete ${r.name}`, "aria-label": `Delete ${r.name}`, onclick: () => void this.discard(r, list) }, icon("close", 12)),
        ),
      ),
    );
  }

  private async discard(r: Recent, list: HTMLElement) {
    if (!(await confirm("Delete this unsaved workbook?", `${r.name} and its history will be permanently deleted.`, "Delete"))) return;
    await invoke("discard_draft", { id: r.id }).catch(problem);
    await this.fillRecent(list);
  }

  /** Points out work from last time that was never saved. */
  async offerDrafts() {
    const drafts = (await invoke<Recent[]>("recent").catch(() => [])).filter((r) => r.draft);
    if (!drafts.length) return;
    const [d] = drafts;
    notice(`${d.name} from ${when(d.time).toLowerCase()} was never saved to a file. It's still here.`, [
      { label: "Open it", run: () => void this.recent(d.id) },
      ...(drafts.length > 1 ? [{ label: "Show all", run: () => void this.page() }] : []),
    ]);
  }
}

// --- history ---

export class History {
  private tab: "versions" | "changes" = "versions";
  private timer = 0;

  constructor(private cmd: Commands) {
    book.onChange(() => {
      clearTimeout(this.timer);
      if (!$("history").hidden) this.timer = window.setTimeout(() => void this.draw(), 250);
    });
  }

  toggle() {
    const el = $("history");
    el.hidden = !el.hidden;
    if (!el.hidden) void this.draw();
    else this.cmd.editor.focus();
  }

  private async draw() {
    const tab = (id: "versions" | "changes", label: string) =>
      h("button", { role: "tab", "aria-selected": this.tab === id, onclick: () => ((this.tab = id), void this.draw()) }, label);
    const body = h("div", { class: "history-body" });
    try {
      await (this.tab === "versions" ? this.versions(body) : this.changes(body));
    } catch (e) {
      body.append(h("p", {}, String(e)));
    }
    $("history").replaceChildren(
      h("header", {}, h("h2", {}, "History"), h("button", { class: "x", "aria-label": "Close history", title: "Close", onclick: () => this.toggle() }, icon("close", 12))),
      h("div", { class: "history-tabs", role: "tablist" }, tab("versions", "Versions"), tab("changes", "Changes")),
      body,
    );
  }

  private async versions(body: HTMLElement) {
    const list = await invoke<{ id: number; time: number; author: string; label: string }[]>("versions");
    body.append(
      h("button", { class: "wide-button", onclick: () => void this.add() }, icon("plus", 12), "Save a version now"),
      ...list.map((v) =>
        h("div", { class: "entry" }, h("b", {}, v.label), h("small", {}, `${when(v.time)} · ${v.author}`), h("button", { class: "link", onclick: () => void this.restore(v.id, v.time) }, "Go back to this")),
      ),
    );
  }

  private async add() {
    const label = await ask("Save a version", "Name (optional)", "", "Save");
    if (label === null || !(await this.cmd.editor.commit())) return;
    await invoke("add_version", { label }).catch(problem);
    await this.draw();
    this.cmd.editor.focus();
  }

  private async restore(id: number, time: number) {
    if (!(await confirm("Go back to this version?", `The workbook will return to how it was on ${when(time)}. The current state is kept as a version, and you can undo this.`, "Go back"))) return;
    this.cmd.editor.cancel();
    await book.restore(id).then(() => toast("Went back to the older version"), problem);
    this.cmd.grid.forgetScroll();
    this.cmd.grid.refresh();
    this.cmd.editor.focus();
  }

  private async changes(body: HTMLElement, before: number | null = null) {
    const list = await invoke<{ id: number; time: number; author: string; summary: string; cells: number }[]>("changes", { before });
    body.append(
      ...list.map((c) => {
        const cells = h("div", { class: "change-cells", hidden: true });
        const row = h("button", { class: "entry", "aria-expanded": "false" }, h("span", {}, c.summary), h("small", {}, `${when(c.time)} · ${c.author}`));
        row.addEventListener("click", async () => {
          if (!cells.childElementCount) {
            const all = await invoke<{ sheet: string; cell: string; before: string; after: string }[]>("change_cells", { id: c.id });
            cells.append(
              ...all.slice(0, 100).map((x) => h("div", {}, h("b", {}, x.cell), h("span", {}, x.before || "(empty)"), " → ", h("span", {}, x.after || "(empty)"))),
              all.length === 0 ? h("div", {}, "No cell contents changed.") : all.length > 100 ? h("div", {}, `…and ${all.length - 100} more`) : "",
            );
          }
          cells.hidden = !cells.hidden;
          row.setAttribute("aria-expanded", String(!cells.hidden));
        });
        return h("div", {}, row, cells);
      }),
    );
    if (list.length === 100) {
      const more: HTMLElement = h("button", { class: "wide-button", onclick: () => (more.remove(), void this.changes(body, list[99].id)) }, "Show older changes");
      body.append(more);
    }
  }
}

// --- find and replace ---

export class Find {
  private hits: [number, number][] = [];
  private query = "";

  constructor(private cmd: Commands) {}

  async open(replace: boolean) {
    if (!(await this.cmd.editor.commit())) return;
    const box = $("find");
    const query = h("input", { type: "text", placeholder: "Find in this sheet", "aria-label": "Find", spellcheck: false, value: this.query });
    const text = h("input", { type: "text", placeholder: "Replace with", "aria-label": "Replace with", spellcheck: false });
    const count = h("span", { class: "count", role: "status" });
    const go = async (step: 1 | -1) => {
      this.query = query.value;
      this.hits = query.value ? await invoke<[number, number][]>("find", { sheet: book.active, query: query.value }) : [];
      if (!this.hits.length) return void (count.textContent = query.value ? "Not found" : "");
      const [r, c] = this.cmd.grid.active;
      const after = (h: [number, number]) => h[0] > r || (h[0] === r && h[1] > c);
      const i = step > 0 ? this.hits.findIndex(after) : this.hits.findLastIndex((h) => !after(h) && !(h[0] === r && h[1] === c));
      const at = i < 0 ? (step > 0 ? 0 : this.hits.length - 1) : i;
      this.cmd.grid.select(...this.hits[at]);
      count.textContent = `${at + 1} of ${this.hits.length}`;
    };
    const change = async (all: boolean) => {
      if (!query.value) return;
      try {
        const n = await book.replaceAll(query.value, text.value, all ? null : [...this.cmd.grid.active]);
        if (all) count.textContent = n ? `Replaced in ${n} cell${n === 1 ? "" : "s"}` : "Not found";
        else await go(1);
      } catch (e) {
        await problem(e);
      }
    };
    const b = (ic: string, title: string, run: () => void) => h("button", { class: "small", title, "aria-label": title, onclick: run }, icon(ic, 14));
    box.replaceChildren(
      h("div", { class: "row" }, query, count, b("up", "Previous", () => void go(-1)), b("down", "Next", () => void go(1)), b("close", "Close", () => this.close())),
      ...(replace ? [h("div", { class: "row" }, text, h("button", { class: "text-button", onclick: () => void change(false) }, "Replace"), h("button", { class: "text-button", onclick: () => void change(true) }, "Replace all"))] : []),
    );
    box.onkeydown = (e) => {
      if (e.key === "Escape") this.close();
      else if (e.key === "Enter" && e.target === query) void go(e.shiftKey ? -1 : 1);
      else if (e.key === "Enter" && e.target === text) void change(false);
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    box.hidden = false;
    query.focus();
    query.select();
  }

  close() {
    $("find").hidden = true;
    this.cmd.editor.focus();
  }
}

// --- function list ---

export async function functionList(cmd: Commands, names: string[]) {
  const search = h("input", { type: "text", placeholder: "Search, for example “average” or “lookup”", "aria-label": "Search functions", autocomplete: "off" });
  const list = h("select", { size: 12, "aria-label": "Functions" });
  const help = h("p", { class: "fn-help" });
  const describe = () => {
    const sig = SIGNATURES[list.value];
    help.textContent = !list.value ? "" : sig ? `${list.value}(${sig[0]}) – ${sig[1]}` : `${list.value}(…)`;
  };
  const fill = () => {
    const q = search.value.trim().toLowerCase();
    const hits = names.filter((n) => n.toLowerCase().includes(q) || SIGNATURES[n]?.[1].toLowerCase().includes(q));
    // Functions with a description are the common ones, so they come first.
    hits.sort((a, b) => Number(b in SIGNATURES) - Number(a in SIGNATURES) || a.localeCompare(b));
    list.replaceChildren(...hits.map((n) => h("option", { value: n }, n)));
    list.selectedIndex = 0;
    describe();
  };
  search.addEventListener("input", fill);
  search.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    list.selectedIndex = Math.min(list.options.length - 1, Math.max(0, list.selectedIndex + (e.key === "ArrowDown" ? 1 : -1)));
    describe();
  });
  list.addEventListener("change", describe);
  list.addEventListener("dblclick", () => list.closest("form")!.querySelector<HTMLButtonElement>("button.main")!.click());
  fill();
  const r = await dialog("Insert function", [search, list, help], [{ label: "Cancel", value: "" }, { label: "Insert", value: "ok", main: true }]);
  if (r === "ok" && list.value) await cmd.insertFunction(list.value);
}

// --- sheet tabs ---

export class SheetTabs {
  private dragging: number | null = null;

  constructor(private cmd: Commands) {
    book.onChange(() => this.draw());
  }

  draw() {
    const el = $("sheets");
    if (el.querySelector("input")) return;
    const { cmd } = this;
    el.replaceChildren(
      ...book.sheets.map((s, i) => {
        const b = h("button", { role: "tab", "aria-selected": s.id === book.active, draggable: true, title: s.name }, s.name);
        b.addEventListener("pointerdown", (e) => {
          if (e.button !== 0) return;
          // While a formula is being typed, visiting another sheet lets you pick cells there.
          if (cmd.editor.editing && !cmd.editor.canPoint()) void cmd.editor.commit();
          cmd.showSheet(s.id);
        });
        b.addEventListener("dblclick", () => this.rename(s));
        b.addEventListener("contextmenu", (e) => {
          e.preventDefault();
          void this.menu(s, e.clientX, e.clientY);
        });
        b.addEventListener("dragstart", () => (this.dragging = s.id));
        b.addEventListener("dragover", (e) => {
          if (this.dragging !== null) e.preventDefault();
        });
        b.addEventListener("drop", (e) => {
          e.preventDefault();
          if (this.dragging !== null && this.dragging !== s.id) void cmd.run({ op: "move_sheet", sheet: this.dragging, index: i });
          this.dragging = null;
        });
        return b;
      }),
    );
    el.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  private rename(s: Sheet) {
    const el = $("sheets");
    const b = el.children[book.sheets.findIndex((x) => x.id === s.id)] as HTMLElement;
    const input = h("input", { type: "text", value: s.name, maxLength: 31, spellcheck: false, "aria-label": "Sheet name" });
    let done = false;
    const end = async (keep: boolean) => {
      if (done) return;
      done = true;
      const name = input.value.trim();
      input.remove();
      this.draw();
      this.cmd.editor.focus();
      if (keep && name !== s.name) await this.cmd.run({ op: "rename_sheet", sheet: s.id, name });
    };
    input.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") void end(true);
      if (e.key === "Escape") void end(false);
    });
    input.addEventListener("blur", () => void end(true));
    b.replaceWith(input);
    input.style.width = `${Math.max(60, b.offsetWidth, s.name.length * 8 + 24)}px`;
    input.focus();
    input.select();
  }

  private async menu(s: Sheet, x: number, y: number) {
    if (!(await this.cmd.editor.commit())) return;
    this.cmd.showSheet(s.id);
    const i = book.sheets.findIndex((q) => q.id === s.id);
    const last = book.sheets.length - 1;
    menu({ x, y }, [
      { label: "Rename", run: () => this.rename(book.sheet) },
      { label: "Duplicate", run: () => void this.duplicate(s) },
      { label: "New sheet", icon: "sheet", run: () => void this.cmd.addSheet() },
      "-",
      { label: "Move left", off: i === 0, run: () => void this.cmd.run({ op: "move_sheet", sheet: s.id, index: i - 1 }) },
      { label: "Move right", off: i === last, run: () => void this.cmd.run({ op: "move_sheet", sheet: s.id, index: i + 1 }) },
      "-",
      { label: "Delete", off: last === 0, run: () => void this.remove(s) },
    ]);
  }

  private async duplicate(s: Sheet) {
    const known = new Set(book.sheets.map((x) => x.id));
    if (!(await this.cmd.run({ op: "duplicate_sheet", sheet: s.id }))) return;
    const made = book.sheets.find((x) => !known.has(x.id));
    if (made) this.cmd.showSheet(made.id);
  }

  private async remove(s: Sheet) {
    const empty = s.used[0] === 0;
    if (empty || (await confirm(`Delete ${s.name}?`, "Its contents will be removed. You can undo this with Ctrl+Z.", "Delete"))) {
      await this.cmd.run({ op: "delete_sheet", sheet: s.id });
    }
  }
}

export const activeName = (r: number, c: number) => {
  const m = book.mergeAt(book.sheet, r, c);
  return m ? cellName(m.r0, m.c0) : cellName(r, c);
};
