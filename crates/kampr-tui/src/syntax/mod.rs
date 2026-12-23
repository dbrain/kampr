//! Syntax highlighting a line at a time, ported from the web client's `conversation/syntax`.

mod flow;
mod ink;
mod langs;
mod scanner;

pub use flow::{Fold, flow, found, over};
pub use ink::{ink, mix, paint};
pub use langs::{Lang, of_name, of_tag};
pub use scanner::{Scanner, Span, Token};
