//! Comments on an agent's work, kept on this desk until they are sent as one message (docs/33).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const FENCE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub path: String,
    pub side: Side,
    pub first: u32,
    pub last: u32,
    /// The lines it is about, as they were when it was written.
    pub text: String,
    pub said: String,
}

impl Comment {
    pub fn place(&self) -> String {
        match self.first == self.last {
            true => format!("{}:{}", self.path, self.first),
            false => format!("{}:{}-{}", self.path, self.first, self.last),
        }
    }

    fn written(&self) -> String {
        let removed = match (self.side, self.first == self.last) {
            (Side::New, _) => "",
            (Side::Old, true) => " (removed line)",
            (Side::Old, false) => " (removed lines)",
        };
        let name = self.path.rsplit('/').next().unwrap_or_default();
        let tag = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        let fence = "`".repeat(longest_run(&self.text).max(FENCE - 1) + 1);
        format!(
            "{}{removed}\n{fence}{tag}\n{}\n{fence}\n{}",
            self.place(),
            self.text,
            self.said.trim()
        )
    }
}

fn longest_run(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or_default()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub comments: Vec<Comment>,
    pub note: String,
}

impl Draft {
    /// In the order somebody reads the files, whatever order they were written in.
    fn sort(&mut self) {
        self.comments
            .sort_by(|a, b| (&a.path, a.first, a.last).cmp(&(&b.path, b.first, b.last)));
    }

    fn empty(&self) -> bool {
        self.comments.is_empty() && self.note.trim().is_empty()
    }

    /// The one message, which is the same from every client.
    pub fn message(&self, branch: &str) -> String {
        let many = match self.comments.len() {
            1 => "1 comment".to_owned(),
            n => format!("{n} comments"),
        };
        let numbered = (1..)
            .zip(&self.comments)
            .map(|(n, c)| format!("{n}. {}", c.written()));
        let note = Some(self.note.trim().to_owned()).filter(|note| !note.is_empty());
        std::iter::once(format!("Review of {branch}, {many}:"))
            .chain(numbered)
            .chain(note)
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// Files ticked as read, by the patches each was read as: one that has changed since is not. A file is read
/// staged, not staged, in a commit and over the branch, and a tick on one of those is not one on another.
type Ticks = BTreeMap<String, Vec<String>>;

/// How many patches of one file are remembered as read.
const READINGS: usize = 12;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Held {
    reviews: BTreeMap<String, Draft>,
    read: BTreeMap<String, Ticks>,
}

/// A node, a repository on it and the branch it is on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Of {
    pub node: String,
    pub root: String,
    pub branch: String,
}

impl Of {
    fn key(&self) -> String {
        [&*self.node, &*self.root, &*self.branch].join(" ")
    }
}

#[derive(Debug, Default)]
pub struct Reviews {
    path: Option<PathBuf>,
    held: Held,
}

impl Reviews {
    /// Kept beside this desk's settings, or only for as long as it runs where there is nowhere to.
    pub fn open(dir: Option<PathBuf>) -> Self {
        let mut this = Self {
            path: dir.map(|dir| dir.join("reviews.json")),
            held: Held::default(),
        };
        this.read();
        this
    }

    fn read(&mut self) {
        let text = self
            .path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok());
        if let Some(held) = text.and_then(|text| serde_json::from_str(&text).ok()) {
            self.held = held;
        }
    }

    /// Another client on this desk may have written since, and what it wrote stands.
    fn change(&mut self, with: impl FnOnce(&mut Held)) -> std::io::Result<()> {
        self.read();
        with(&mut self.held);
        self.held.reviews.retain(|_, draft| !draft.empty());
        self.held.read.retain(|_, ticks| !ticks.is_empty());
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.held).map_err(std::io::Error::other)?;
        crate::replace::whole(path, &text)
    }

    pub fn of(&self, of: &Of) -> Draft {
        self.held.reviews.get(&of.key()).cloned().unwrap_or_default()
    }

    pub fn write(&mut self, of: &Of, with: impl FnOnce(&mut Draft)) -> std::io::Result<()> {
        self.change(|held| {
            let draft = held.reviews.entry(of.key()).or_default();
            with(draft);
            draft.sort();
        })
    }

    pub fn is_read(&self, of: &Of, path: &str, patch: &str) -> bool {
        let ticks = self.held.read.get(&of.key());
        let prints = ticks.and_then(|ticks| ticks.get(path));
        prints.is_some_and(|prints| prints.contains(&print(patch)))
    }

    pub fn tick(&mut self, of: &Of, path: &str, patch: &str, read: bool) -> std::io::Result<()> {
        self.change(|held| {
            let ticks = held.read.entry(of.key()).or_default();
            let (prints, this) = (ticks.entry(path.into()).or_default(), print(patch));
            prints.retain(|print| *print != this);
            if read {
                prints.push(this);
            }
            prints.drain(..prints.len().saturating_sub(READINGS));
            ticks.retain(|_, prints| !prints.is_empty());
        })
    }
}

/// FNV-1a of the lines changed, which is the same in the next build and with more around them.
fn print(patch: &str) -> String {
    let changed = patch.lines().filter(|l| l.starts_with(['+', '-']));
    let hash = changed
        .flat_map(|line| line.bytes().chain(*b"\n"))
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, b| {
            (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(path: &str, side: Side, (first, last): (u32, u32), text: &str, said: &str) -> Comment {
        Comment {
            path: path.into(),
            side,
            first,
            last,
            text: text.into(),
            said: said.into(),
        }
    }

    #[test]
    fn a_review_is_the_message_every_client_sends() {
        let draft = Draft {
            comments: vec![
                comment(
                    "src/main.rs",
                    Side::New,
                    (42, 44),
                    "the\n\nlines",
                    "What the comment says.\n",
                ),
                comment("src/lib.rs", Side::Old, (7, 7), "the line", "Two\nlines."),
                comment("Makefile", Side::Old, (1, 2), "````\nx", "Why?"),
            ],
            note: "An overall note.\n".into(),
        };
        assert_eq!(
            draft.message("fix/it"),
            "Review of fix/it, 3 comments:\n\n\
             1. src/main.rs:42-44\n```rs\nthe\n\nlines\n```\nWhat the comment says.\n\n\
             2. src/lib.rs:7 (removed line)\n```rs\nthe line\n```\nTwo\nlines.\n\n\
             3. Makefile:1-2 (removed lines)\n`````\n````\nx\n`````\nWhy?\n\n\
             An overall note."
        );
        let one = Draft {
            comments: vec![comment("a", Side::New, (1, 1), "x", "y")],
            note: String::new(),
        };
        assert_eq!(
            one.message("main"),
            "Review of main, 1 comment:\n\n1. a:1\n```\nx\n```\ny"
        );
    }

    #[test]
    fn a_review_survives_a_restart_beside_another_clients_and_is_gone_once_sent() {
        let dir = tempfile::tempdir().expect("a directory");
        let of = |branch: &str| Of {
            node: "N".into(),
            root: "/r".into(),
            branch: branch.into(),
        };
        let open = || Reviews::open(Some(dir.path().join("kampr")));
        let (mut one, mut two) = (open(), open());
        let late = comment("b", Side::New, (1, 1), "x", "late");
        let early = comment("a", Side::New, (9, 9), "x", "early");
        one.write(&of("main"), |d| d.comments.push(late.clone()))
            .expect("kept");
        two.write(&of("main"), |d| d.comments.push(early.clone()))
            .expect("kept");
        two.write(&of("other"), |d| d.note = "n".into()).expect("kept");
        assert_eq!(open().of(&of("main")).comments, [early, late]);
        one.write(&of("main"), |d| *d = Draft::default()).expect("kept");
        assert_eq!(open().of(&of("main")), Draft::default());
        assert_eq!(open().of(&of("other")).note, "n");
    }

    #[test]
    fn a_tick_is_for_the_patch_that_was_read() {
        let of = Of::default();
        let mut reviews = Reviews::default();
        reviews.tick(&of, "a", "+x", true).expect("kept");
        assert!(reviews.is_read(&of, "a", "+x") && !reviews.is_read(&of, "a", "+y"));
        // The same change over the whole branch is another reading, and more around one is not.
        reviews.tick(&of, "a", "+x\n+z", true).expect("kept");
        assert!(reviews.is_read(&of, "a", " more\n+x"));
        reviews.tick(&of, "a", "+x", false).expect("kept");
        assert!(!reviews.is_read(&of, "a", "+x") && reviews.is_read(&of, "a", "+x\n+z"));
    }
}
