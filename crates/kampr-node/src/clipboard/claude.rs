//! Claude's `/copy` in a herdr pane, where herdr keeps the `OSC 52` for its own client (#730). Claude
//! also leaves the text in a file and names the file in its transcript (#731), which is read here.

use crate::convo::wake::Tail;
use crate::herd::HerdModel;
use crate::state::Node;
use kampr_core::clipboard::{Clip, MAX};

use serde_json::Value;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::Duration;

/// A `/clear` moves Claude to another transcript, which nothing about the pane announces.
const RESOLVE: Duration = Duration::from_secs(15);
/// More than this between two looks is a transcript that was replaced or a machine that slept.
const READ: u64 = 4 * 1024 * 1024;

const ASKED: &str = "<command-name>/copy</command-name>";
const OPEN: &str = "<local-command-stdout>";
const CLOSE: &str = "</local-command-stdout>";

pub(super) async fn follow(node: Weak<Node>, pane: String) {
    let Some(mut herd) = node.upgrade().map(|n| n.subscribe_herd()) else {
        return;
    };
    let mut tail = Tail::default();
    let mut copies = Copies::default();
    loop {
        let running = harness(&herd.borrow_and_update(), &pane);
        let claude = running.is_some();
        let path = match claude {
            true => {
                let Some(node) = node.upgrade() else { return };
                let pane = pane.clone();
                tokio::task::spawn_blocking(move || crate::http::transcript_of(&node, &pane))
                    .await
                    .ok()
                    .flatten()
            }
            false => None,
        };
        copies.follow(path.as_deref());
        tail.follow(path.as_deref());
        let again = tokio::time::Instant::now() + RESOLVE;
        loop {
            for clip in copies.read() {
                if let Some(node) = node.upgrade() {
                    node.clipboards.publish(pane.clone(), clip);
                }
            }
            tokio::select! {
                () = tail.changed() => {}
                changed = herd.changed() => match changed {
                    Ok(()) if harness(&herd.borrow_and_update(), &pane) == running => {}
                    Ok(()) => break,
                    Err(_) => return,
                },
                () = tokio::time::sleep_until(again), if claude => break,
            }
        }
    }
}

/// What picks the transcript of a Claude in a herdr pane, or `None` for anything else.
fn harness(herd: &HerdModel, pane: &str) -> Option<(Option<String>, bool)> {
    let pane = herd.pane(pane)?;
    let claude = pane.provider.is_none() && pane.fleet.is_none() && pane.agent.as_deref() == Some("claude");
    claude.then(|| (pane.cwd.clone(), pane.has_conversation))
}

/// The `/copy`s a transcript gains after it is first looked at.
#[derive(Default)]
struct Copies {
    path: Option<PathBuf>,
    at: u64,
    partial: Vec<u8>,
    asked: bool,
}

impl Copies {
    fn follow(&mut self, path: Option<&Path>) {
        if self.path.as_deref() == path {
            return;
        }
        *self = Self {
            path: path.map(Path::to_path_buf),
            at: path
                .and_then(|p| std::fs::metadata(p).ok())
                .map_or(0, |m| m.len()),
            ..Self::default()
        };
    }

    fn read(&mut self) -> Vec<Clip> {
        let Some(path) = &self.path else {
            return Vec::new();
        };
        let Ok(mut file) = std::fs::File::open(path) else {
            return Vec::new();
        };
        let len = file.metadata().map_or(self.at, |m| m.len());
        if len < self.at || len - self.at > READ {
            self.at = len;
            self.partial.clear();
            self.asked = false;
            return Vec::new();
        }
        let mut fresh = Vec::new();
        if file.seek(SeekFrom::Start(self.at)).is_err()
            || file.take(len - self.at).read_to_end(&mut fresh).is_err()
        {
            return Vec::new();
        }
        self.at += fresh.len() as u64;
        self.partial.extend(fresh);
        let whole = self
            .partial
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |at| at + 1);
        let lines: Vec<u8> = self.partial.drain(..whole).collect();
        lines
            .split(|b| *b == b'\n')
            .filter_map(|line| self.record(line))
            .collect()
    }

    fn record(&mut self, line: &[u8]) -> Option<Clip> {
        let record: Value = serde_json::from_slice(line).ok()?;
        if record["type"] != "user" {
            return None;
        }
        let said = record["message"]["content"].as_str()?;
        if said.starts_with(ASKED) {
            self.asked = true;
            return None;
        }
        let told = said.strip_prefix(OPEN)?;
        std::mem::take(&mut self.asked).then(|| left(told)).flatten()
    }
}

/// `Copied to clipboard (1,036 characters, 3 lines)` over a line that ends in the file's path. The
/// file is one per user, so another Claude's `/copy` may already have replaced it: the count tells.
fn left(told: &str) -> Option<Clip> {
    let told = told.split(CLOSE).next()?;
    let (said, wrote) = told.trim_end().rsplit_once('\n')?;
    let path = Path::new(&wrote[wrote.find('/')?..]);
    let counted = said
        .rsplit_once('(')?
        .1
        .split_once(" character")?
        .0
        .replace(',', "");
    let counted: usize = counted.parse().ok()?;
    let file = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
    if file.len() > MAX as u64 {
        return Some(Clip {
            text: None,
            bytes: file.len() as usize,
        });
    }
    let text = std::fs::read_to_string(path).ok()?;
    (text.encode_utf16().count() == counted || text.chars().count() == counted)
        .then(|| Clip::of(text))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write as _;

    struct Session {
        dir: tempfile::TempDir,
        copies: Copies,
    }

    impl Session {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("t.jsonl");
            std::fs::write(&log, "").unwrap();
            let mut session = Self {
                dir,
                copies: Copies::default(),
            };
            session.copy(
                "old",
                "Copied to clipboard (3 characters, 1 lines)\nAlso written to",
            );
            session.copies.follow(Some(&log));
            session
        }

        fn says(&self, content: &str) {
            let mut log = std::fs::File::options()
                .append(true)
                .open(self.dir.path().join("t.jsonl"))
                .unwrap();
            let record = json!({ "type": "user", "message": { "role": "user", "content": content } });
            writeln!(log, "{record}").unwrap();
        }

        fn copy(&self, text: &str, told: &str) {
            let left = self.dir.path().join("response.md");
            std::fs::write(&left, text).unwrap();
            self.says(&format!(
                "{ASKED}\n            <command-message>copy</command-message>"
            ));
            self.says(&format!("{OPEN}{told} {}{CLOSE}", left.display()));
        }

        fn copied(&mut self) -> Vec<String> {
            self.copies.read().into_iter().filter_map(|c| c.text).collect()
        }
    }

    #[test]
    fn a_copy_is_read_from_the_file_claude_names_and_only_once() {
        let mut s = Session::new();
        assert!(s.copied().is_empty(), "what was copied before anybody looked");
        for (text, told) in [
            (
                "one\ntwo",
                "Copied to clipboard (7 characters, 2 lines)\nAlso written to",
            ),
            (
                "three",
                "Sent to your terminal's clipboard (5 characters, 1 lines)\nIf paste fails, use",
            ),
            (
                "né 🦀",
                "Copied to clipboard (5 characters, 1 lines)\nAlso written to",
            ),
        ] {
            s.copy(text, told);
            assert_eq!(s.copied(), [text]);
            assert!(s.copied().is_empty());
        }
        let long = "x".repeat(1036);
        s.copy(
            &long,
            "Copied to clipboard (1,036 characters, 1 lines)\nAlso written to",
        );
        assert_eq!(s.copied(), [long]);
    }

    #[test]
    fn nothing_else_a_transcript_says_is_a_copy() {
        let mut s = Session::new();
        s.copy(
            "another Claude's",
            "Copied to clipboard (5 characters, 1 lines)\nAlso written to",
        );
        assert!(s.copied().is_empty(), "the file was replaced since");
        let left = s.dir.path().join("response.md");
        s.says(&format!(
            "{OPEN}Copied to clipboard (16 characters, 1 lines)\nAlso written to {}{CLOSE}",
            left.display()
        ));
        assert!(s.copied().is_empty(), "no /copy asked for it");
    }
}
