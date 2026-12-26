# Gridsmith

A desktop spreadsheet that feels familiar to Excel users. The engine is written in Rust, the interface in TypeScript, and [Tauri](https://tauri.app) joins the two.

**This is an early version (0.1).** It has been tested on Windows 11 only. Excel import and export have been tested with generated files, not yet with files saved by Excel itself, so keep your originals.

## What it does

- Ribbon, formula bar, sheet tabs, fill handle and the usual shortcuts
- Common formulas, with only the affected cells recalculated
- Opens `.xlsx`, `.xlsm` and CSV files as a copy, and lists anything it couldn't carry over. Macros never run.
- Exports to `.xlsx` and CSV
- Saves every edit immediately, with a change log and versions you can go back to
- Follows the number, date and formula style set in Windows

## Not there yet

Working together at the same time, charts, pivot tables, filters, conditional formatting, dropdown lists, comments, tables, managing named ranges, printing, `LET` and `LAMBDA`, and results that spread over several cells.

## Building it

You need [Rust](https://rustup.rs), [Bun](https://bun.sh) and Tauri's [prerequisites](https://v2.tauri.app/start/prerequisites/).

```
bun install
bun run app      # start in development mode
```

To run the tests or make an optimized program, build the interface first:

```
bun run build
bun run test
cargo build --release -p gridsmith --features tauri/custom-protocol
```

The program ends up in `target/release`.

## Where things are

| Folder | What it does |
| --- | --- |
| `crates/engine` | Cells, formulas, recalculation, undo. Knows nothing about files or screens. |
| `crates/xlsx` | Reads and writes Excel and CSV files. |
| `crates/store` | The `.gridsmith` file: an SQLite database with the sheets, every change, and saved versions. |
| `src-tauri` | The desktop app: windows, dialogs, open files. |
| `src` | The interface: canvas grid, ribbon, editor, panels. |

## Rules worth keeping

- An Excel file is opened as a copy, and the original is never written to.
- Formulas that reach outside the workbook are exported as plain values.
- Every edit is on disk before it appears on screen, and the app only ever adds to the change log.
- Files hold numbers and formulas in one neutral form (`1.5`, `=SUM(A1,2)`). `region.rs` translates to the style set in Windows (`1,5`, `=SUM(A1;2)`).

## Licence

[Apache License 2.0](LICENSE). Libraries it depends on keep their own licences.

Gridsmith is an independent project and isn't affiliated with Microsoft. Excel and Windows are trademarks of Microsoft.
