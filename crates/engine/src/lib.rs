//! Spreadsheet engine: workbook model, formulas, recalculation and undo.
//! It has no knowledge of files, databases or the user interface.

pub mod addr;
pub mod book;
mod criteria;
pub mod date;
pub mod eval;
pub mod format;
mod graph;
pub mod input;
pub mod lexer;
mod ops;
pub mod parser;
mod scalar;
pub mod style;
pub mod value;

pub use addr::Range;
pub use book::{Book, Cell, Content, Formula, Name, Sheet, State};
pub use ops::Op;
pub use style::{Border, Borders, Style, Styles};
pub use value::{ErrorKind, Value};
