//! A watched task's output as it arrives: pieces of a stream, cut anywhere.

use kampr_core::conversation::TaskEnd;

#[derive(Debug, Default, Clone)]
pub struct Output {
    pub lines: Vec<String>,
    pub ended: Option<TaskEnd>,
    cut: bool,
    refused: bool,
    open: bool,
}

impl Output {
    /// What is held is served over again, from `at`.
    pub fn restart(&mut self, at: u64) {
        *self = Self {
            cut: at > 0,
            ..Self::default()
        };
    }

    pub fn push(&mut self, text: &str) {
        self.refused = false;
        for piece in text.split_inclusive('\n') {
            let line = piece.trim_end_matches(['\n', '\r']);
            match self.lines.last_mut().filter(|_| self.open) {
                Some(last) => last.push_str(line),
                None => self.lines.push(line.to_string()),
            }
            self.open = !piece.ends_with('\n');
        }
    }

    pub fn refuse(&mut self) -> bool {
        self.refused = self.lines.is_empty() && self.ended.is_none();
        self.refused
    }

    /// What stands above the lines, or in their place.
    pub fn note(&self) -> Option<&'static str> {
        match &self.ended {
            _ if !self.lines.is_empty() => self.cut.then_some("earlier output is not shown"),
            _ if self.refused => Some("its output could not be opened"),
            None => Some("waiting for output"),
            Some(end) => end.summary.is_none().then_some("no output"),
        }
    }
}
