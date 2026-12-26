/** Tab-separated text, the format spreadsheets use on the clipboard. */

export function toTsv(rows: string[][]): string {
  return rows
    .map((r) => r.map((v) => (/[\t\n\r"]/.test(v) ? `"${v.replaceAll('"', '""')}"` : v)).join("\t"))
    .join("\r\n");
}

export function fromTsv(text: string): string[][] {
  const rows: string[][] = [[]];
  let field = "";
  let quoted = false;
  let start = true;
  const push = () => {
    rows.at(-1)!.push(field);
    field = "";
    start = true;
  };
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (quoted) {
      if (ch !== '"') field += ch;
      else if (text[i + 1] === '"') field += text[++i];
      else quoted = false;
    } else if (ch === '"' && start && closes(text, i)) {
      quoted = true;
      start = false;
    } else if (ch === "\t") push();
    else if (ch === "\n" || ch === "\r") {
      if (ch === "\r" && text[i + 1] === "\n") i++;
      push();
      // A line break at the very end doesn't start another row.
      if (i < text.length - 1) rows.push([]);
      else return rows;
    } else {
      field += ch;
      start = false;
    }
  }
  push();
  return rows;
}

/** True if a quote opening here also closes before a tab, line end or the end of the text. */
function closes(text: string, open: number): boolean {
  for (let i = open + 1; i < text.length; i++) {
    if (text[i] !== '"') continue;
    if (text[i + 1] === '"') i++;
    else return i + 1 === text.length || /[\t\r\n]/.test(text[i + 1]);
  }
  return false;
}

const escape = (s: string) =>
  s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!).replaceAll("\n", "<br>");

export function toHtml(rows: string[][]): string {
  return `<table>${rows.map((r) => `<tr>${r.map((v) => `<td>${escape(v)}</td>`).join("")}</tr>`).join("")}</table>`;
}
