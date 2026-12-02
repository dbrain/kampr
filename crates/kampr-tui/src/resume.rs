//! A program or a shell to resume after a reboot (docs/25), as `native.resumable` lists it.

use ratatui::text::Span;
use serde::Deserialize;
use std::ops::Range;

/// How many rows a list of them takes before it is cut short.
pub const ROWS: usize = 3;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Record {
    pub id: String,
    pub label: Option<String>,
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    /// A shell brought back under what it last showed, rather than a command somebody registered.
    pub shell: bool,
    pub ended: Option<i64>,
    pub workspace: Option<String>,
}

impl Record {
    pub fn program(&self) -> &str {
        self.argv
            .first()
            .and_then(|p| p.rsplit('/').next())
            .filter(|p| !p.is_empty())
            .unwrap_or("command")
    }

    /// The command as a shell would read it back, each argument quoted where it needs it, so what
    /// is shown is what runs (docs/25: a record is escaped for display).
    pub fn command(&self) -> String {
        self.argv.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ")
    }

    pub fn line(&self, now: i64) -> String {
        let cwd = self
            .cwd
            .as_deref()
            .map(|c| visible(&kampr_core::naming::home_relative(c)));
        let mut parts = Vec::new();
        if self.shell {
            parts.push(self.label.clone().unwrap_or_else(|| self.program().to_string()));
            parts.extend(self.workspace.clone());
            parts.extend(cwd);
            parts.push(match self.ended {
                Some(at) => format!("shell, ended {}", crate::sidebar::ago(at, now)),
                None => "shell".into(),
            });
        } else {
            parts.push(self.program().to_string());
            parts.extend(self.label.clone());
            parts.extend(cwd);
            parts.push(self.command());
        }
        parts.join(" · ")
    }

    /// All there is to read before it is run, nothing cut, in lines of `width`.
    pub fn whole(&self, width: usize) -> Vec<String> {
        let mut said = Vec::new();
        if !self.shell {
            said.push(self.command());
        }
        said.extend(self.cwd.as_ref().map(|cwd| format!("in {}", visible(cwd))));
        said.iter().flat_map(|text| folded(text, width)).collect()
    }
}

/// The rows of `n` drawn while `at` is picked.
pub fn window(n: usize, at: usize) -> Range<usize> {
    let from = at.saturating_sub(ROWS - 1).min(n.saturating_sub(ROWS));
    from..(from + ROWS).min(n)
}

pub(crate) fn folded(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for c in text.chars() {
        let w = cells(c);
        if used + w > width.max(8) {
            lines.push(String::new());
            used = 0;
        }
        lines.last_mut().expect("one").push(c);
        used += w;
    }
    lines
}

fn cells(c: char) -> usize {
    Span::raw(c.encode_utf8(&mut [0; 4]) as &str).width()
}

/// What draws in no cell, a bidi override among them, is spelled out.
fn visible(text: &str) -> String {
    text.chars()
        .map(|c| match c.is_control() || cells(c) == 0 {
            true => c.escape_default().to_string(),
            false => c.to_string(),
        })
        .collect()
}

fn quoted(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./=:@%+,-".contains(c));
    match plain {
        true => arg.to_string(),
        false => {
            let escaped = visible(&arg.replace('\'', "'\\''"));
            format!("'{escaped}'")
        }
    }
}

pub fn records(list: Option<&serde_json::Value>) -> Vec<Record> {
    list.cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}
