/** Cell references and the bits of formula syntax the editor needs. */

export const MAX_ROWS = 1048576;
export const MAX_COLS = 16384;

export interface Range {
  r0: number;
  c0: number;
  r1: number;
  c1: number;
}

export const cellRange = (r: number, c: number): Range => ({ r0: r, c0: c, r1: r, c1: c });
export const range = (r0: number, c0: number, r1: number, c1: number): Range => ({
  r0: Math.min(r0, r1),
  c0: Math.min(c0, c1),
  r1: Math.max(r0, r1),
  c1: Math.max(c0, c1),
});
export const contains = (g: Range, r: number, c: number) => r >= g.r0 && r <= g.r1 && c >= g.c0 && c <= g.c1;
export const intersects = (a: Range, b: Range) => a.r0 <= b.r1 && b.r0 <= a.r1 && a.c0 <= b.c1 && b.c0 <= a.c1;
export const isCell = (g: Range) => g.r0 === g.r1 && g.c0 === g.c1;
export const sameRange = (a: Range, b: Range) => a.r0 === b.r0 && a.c0 === b.c0 && a.r1 === b.r1 && a.c1 === b.c1;
export const fullRows = (g: Range) => g.c0 === 0 && g.c1 === MAX_COLS - 1;
export const fullCols = (g: Range) => g.r0 === 0 && g.r1 === MAX_ROWS - 1;

export function colName(c: number): string {
  let s = "";
  for (let n = c + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
}

export const cellName = (r: number, c: number) => colName(c) + (r + 1);

export function rangeName(g: Range): string {
  if (isCell(g)) return cellName(g.r0, g.c0);
  if (fullCols(g)) return `${colName(g.c0)}:${colName(g.c1)}`;
  if (fullRows(g)) return `${g.r0 + 1}:${g.r1 + 1}`;
  return `${cellName(g.r0, g.c0)}:${cellName(g.r1, g.c1)}`;
}

function parseCol(s: string): number | null {
  if (!/^[A-Z]{1,3}$/i.test(s)) return null;
  let n = 0;
  for (const ch of s.toUpperCase()) n = n * 26 + ch.charCodeAt(0) - 64;
  return n <= MAX_COLS ? n - 1 : null;
}

function parseEnd(s: string): { r: number | null; c: number | null } | null {
  const m = /^\$?([A-Z]{1,3})?\$?([1-9]\d{0,6})?$/i.exec(s);
  if (!m || (!m[1] && !m[2])) return null;
  const c = m[1] ? parseCol(m[1]) : null;
  const r = m[2] ? Number(m[2]) - 1 : null;
  if ((m[1] && c === null) || (r !== null && r >= MAX_ROWS)) return null;
  return { r, c };
}

/** Reads "B3", "A1:C5", "A:C" or "2:4". */
export function parseRange(s: string): Range | null {
  const [a, b, extra] = s.trim().split(":");
  if (extra !== undefined) return null;
  const x = parseEnd(a);
  const y = b === undefined ? x : parseEnd(b);
  if (!x || !y) return null;
  if (x.r !== null && x.c !== null && y.r !== null && y.c !== null) return range(x.r, x.c, y.r, y.c);
  if (b === undefined) return null;
  if (x.r === null && y.r === null && x.c !== null && y.c !== null) return range(0, x.c, MAX_ROWS - 1, y.c);
  if (x.c === null && y.c === null && x.r !== null && y.r !== null) return range(x.r, 0, y.r, MAX_COLS - 1);
  return null;
}

export function quoteSheet(name: string): string {
  const plain = /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) && !parseRange(name) && parseCol(name) === null;
  return plain && !/^(true|false)$/i.test(name) ? name : `'${name.replaceAll("'", "''")}'`;
}

export interface RefToken {
  start: number;
  end: number;
  sheet: string | null;
  range: Range;
}

const TOKEN =
  /"(?:[^"]|"")*"?|(?:(?:'((?:[^']|'')+)'|([\p{L}_][\p{L}\p{N}_.]*))!)?(\$?[A-Za-z]{1,3}\$?[1-9]\d{0,6}(?::\$?[A-Za-z]{1,3}\$?[1-9]\d{0,6})?|\$?[A-Za-z]{1,3}:\$?[A-Za-z]{1,3}|\$?[1-9]\d{0,6}:\$?[1-9]\d{0,6})(?![\p{L}\p{N}_.(!])|[\p{L}\p{N}_.$]+/gu;

/** Finds the references in a formula, for highlighting them on the sheet. */
export function findRefs(text: string): RefToken[] {
  if (!text.startsWith("=")) return [];
  const out: RefToken[] = [];
  for (const m of text.matchAll(TOKEN)) {
    if (!m[3]) continue;
    const g = parseRange(m[3]);
    if (!g) continue;
    const sheet = m[1] !== undefined ? m[1].replaceAll("''", "'") : (m[2] ?? null);
    out.push({ start: m.index, end: m.index + m[0].length, sheet, range: g });
  }
  return out;
}

/** Whether clicking a cell at this caret position should insert a reference. */
export function canPointAt(text: string, caret: number): boolean {
  if (!text.startsWith("=")) return false;
  const before = text.slice(0, caret);
  if ((before.match(/"/g)?.length ?? 0) % 2) return false;
  if (!/[=(,;+\-*/^&<>:{]\s*$/.test(before)) return false;
  return !/^[\s]*[\p{L}\p{N}_$.("']/u.test(text.slice(caret));
}

/** F4: A1 → $A$1 → A$1 → $A1 → A1. */
export function cycleAbsolute(text: string, caret: number): { text: string; start: number; end: number } | null {
  const ref = findRefs(text).find((t) => caret >= t.start && caret <= t.end);
  if (!ref) return null;
  const whole = text.slice(ref.start, ref.end);
  const bang = whole.lastIndexOf("!") + 1;
  const body = whole.slice(bang);
  const first = body.split(":")[0];
  const colAbs = first.startsWith("$");
  const rowAbs = /[A-Za-z]\$/.test(first);
  const isCellRef = /[A-Za-z]/.test(first) && /\d/.test(first);
  const [nc, nr] = !isCellRef
    ? [!colAbs, !colAbs]
    : colAbs && rowAbs
      ? [false, true]
      : rowAbs
        ? [true, false]
        : colAbs
          ? [false, false]
          : [true, true];
  const next = body
    .split(":")
    .map((p) => {
      const m = /^\$?([A-Za-z]*)\$?(\d*)$/.exec(p)!;
      return (m[1] ? (nc ? "$" : "") + m[1] : "") + (m[2] ? (nr ? "$" : "") + m[2] : "");
    })
    .join(":");
  const made = whole.slice(0, bang) + next;
  return { text: text.slice(0, ref.start) + made + text.slice(ref.end), start: ref.start, end: ref.start + made.length };
}

/** The function call the caret is inside of, and which argument it is on. */
export function enclosingCall(text: string, caret: number, sep = ","): { name: string; arg: number } | null {
  if (!text.startsWith("=")) return null;
  const stack: { name: string; arg: number }[] = [];
  let quoted = false;
  let word = "";
  for (const ch of text.slice(0, caret)) {
    if (ch === '"') quoted = !quoted;
    else if (quoted) continue;
    else if (ch === "(") stack.push({ name: word.toUpperCase(), arg: 0 });
    else if (ch === ")") stack.pop();
    else if (ch === sep && stack.length) stack[stack.length - 1].arg++;
    word = /[\p{L}\p{N}_.]/u.test(ch) ? word + ch : "";
  }
  const top = stack.at(-1);
  return top?.name ? top : null;
}
