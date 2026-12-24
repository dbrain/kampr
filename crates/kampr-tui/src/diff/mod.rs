//! Patches read into files, hunks and numbered lines, and drawn as GitHub draws them.
//!
//! `parse` takes git's own output, a bare unified diff, hunks with no header at all and Codex's
//! `*** Begin Patch` envelope. `lay` gives a file's rows at a width, `header` its one-line heading.

mod intra;
mod parse;
mod partial;
mod pick;
mod render;
mod view;
mod widen;
mod within;

pub use parse::{deleted, message, parse};
pub use partial::{Holds, Part, by_file, partial};
pub use pick::{Target, lossy};
pub use render::{Cells, Look, Mark, Row, header, lay};
pub use view::{Did, DiffView};
pub use widen::widen;
pub use within::Span;

use std::ops::Range;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Change {
    #[default]
    Modified,
    Added,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    /// The name it had, where that is another one.
    pub from: Option<String>,
    pub change: Change,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hunk {
    /// `@@ -1,4 +1,6 @@`, or nothing where the patch gave no numbers.
    pub range: String,
    /// What git says the hunk is inside of.
    pub context: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file`
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
    /// The bytes that differ from the line this one replaced or was replaced by.
    pub marks: Vec<Range<usize>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Unified,
    #[default]
    Split,
}

/// Narrower than this, two halves leave neither side enough to read.
pub const SPLIT_MIN: usize = 90;

impl Mode {
    pub fn flip(self) -> Self {
        match self {
            Self::Unified => Self::Split,
            Self::Split => Self::Unified,
        }
    }

    pub fn at(self, width: usize) -> Self {
        match width < SPLIT_MIN {
            true => Self::Unified,
            false => self,
        }
    }
}
