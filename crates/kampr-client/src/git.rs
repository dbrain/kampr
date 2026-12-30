//! Git on a machine of the herd (docs/33): the writes as `manage` ops, and what the reads answer.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::{Value, json};

/// Where a patch goes. Reversed on the index it unstages, reversed on the worktree it discards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Index,
    Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    Discard(Vec<String>),
    Apply {
        patch: String,
        to: To,
        reverse: bool,
    },
    Commit {
        message: String,
        amend: bool,
    },
    Switch {
        branch: String,
        create: bool,
    },
    Fetch,
    Pull,
    Push,
    Pr {
        title: String,
        body: String,
        draft: bool,
        base: Option<String>,
    },
}

impl Op {
    /// As `NodeEntry.ops` names it, on a node that takes it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Stage(_) => "git.stage",
            Self::Unstage(_) => "git.unstage",
            Self::Discard(_) => "git.discard",
            Self::Apply { .. } => "git.apply",
            Self::Commit { .. } => "git.commit",
            Self::Switch { .. } => "git.switch",
            Self::Fetch => "git.fetch",
            Self::Pull => "git.pull",
            Self::Push => "git.push",
            Self::Pr { .. } => "git.pr",
        }
    }

    /// What [`crate::Client::manage`] sends. `root` is the repository's top as its summary gave it.
    pub fn at(&self, node: &str, root: &str) -> Value {
        let mut op = match self {
            Self::Stage(paths) | Self::Unstage(paths) | Self::Discard(paths) => json!({ "paths": paths }),
            Self::Apply { patch, to, reverse } => {
                let to = match to {
                    To::Index => "index",
                    To::Worktree => "worktree",
                };
                json!({ "patch": patch, "to": to, "reverse": reverse })
            }
            Self::Commit { message, amend } => json!({ "message": message, "amend": amend }),
            Self::Switch { branch, create } => json!({ "branch": branch, "create": create }),
            Self::Fetch | Self::Pull | Self::Push => json!({}),
            Self::Pr {
                title,
                body,
                draft,
                base,
            } => {
                let mut op = json!({ "title": title, "body": body, "draft": draft });
                if let Some(base) = base {
                    op["base"] = json!(base);
                }
                op
            }
        };
        op["op"] = json!(self.name());
        op["node"] = json!(node);
        op["root"] = json!(root);
        op
    }
}

/// Why git refused, from the ack's `code`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NothingStaged,
    /// The patch no longer applies: read the diff again.
    Conflict,
    Identity,
    Auth,
    /// The remote has moved on.
    Rejected,
    Hook,
    Other,
}

impl Refusal {
    pub fn of(code: &str) -> Self {
        match code {
            "git_nothing_staged" => Self::NothingStaged,
            "git_conflict" => Self::Conflict,
            "git_identity" => Self::Identity,
            "git_auth" => Self::Auth,
            "git_rejected" => Self::Rejected,
            "git_hook" => Self::Hook,
            _ => Self::Other,
        }
    }
}

/// Which two states of a file a diff is between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Between {
    Head,
    Staged,
    Unstaged,
}

/// How a diff is read. The default is the id every node takes; any other only a node whose `ops`
/// name `git.stage`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reading {
    pub ignore_whitespace: bool,
    pub context: Option<u32>,
}

/// The attachment id of a file's diff; `path` is absolute.
pub fn diff_id(between: Between, path: &str, reading: Reading) -> String {
    let tag = match between {
        Between::Head => "diff",
        Between::Staged => "staged",
        Between::Unstaged => "unstaged",
    };
    id(&[tag, path], reading)
}

/// The attachment id of one commit's patch.
pub fn commit_id(root: &str, sha: &str, reading: Reading) -> String {
    id(&["commit", root, sha], reading)
}

/// The attachment id of everything committed on the branch checked out in `root` since it left
/// [`Repo::base`], as one patch.
pub fn branch_id(root: &str, reading: Reading) -> String {
    id(&["branch", root], reading)
}

fn id(fields: &[&str], reading: Reading) -> String {
    let white = reading.ignore_whitespace.then(|| "w".to_string());
    let how: Vec<String> = white
        .into_iter()
        .chain(reading.context.map(|n| format!("u{n}")))
        .collect();
    let how = how.join(",");
    let how = (!how.is_empty()).then_some(how.as_str());
    let fields: Vec<&str> = fields.iter().copied().chain(how).collect();
    URL_SAFE_NO_PAD.encode(fields.join("\u{1f}"))
}

/// What the `repo` read answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Repo {
    pub root: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub changes: Vec<Change>,
    pub log: Vec<Commit>,
    /// Local branches, newest first.
    pub branches: Vec<Branch>,
    /// What the branch is measured from, as `origin/main`: there is a [`branch_id`] to read where
    /// this is.
    pub base: Option<String>,
    pub remote: bool,
    /// Where the remote the branch follows is, as `github.com/megaport/klaxon`.
    pub repo: Option<String>,
    /// `merge`, `rebase`, `cherry-pick` or `revert`, while one is under way.
    pub doing: Option<String>,
    pub pr: Option<Pr>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Change {
    pub path: String,
    pub abs: String,
    pub staged: String,
    pub unstaged: String,
    pub orig: Option<String>,
    pub conflict: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Commit {
    pub sha: String,
    pub short: String,
    pub subject: String,
    pub author: String,
    pub when: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Branch {
    pub name: String,
    pub upstream: Option<String>,
    pub current: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    /// `open`, `closed` or `merged`.
    pub state: String,
    pub draft: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_names_its_machine_its_repository_and_only_what_it_was_given() {
        for (op, wanted) in [
            (Op::Push, json!({ "op": "git.push" })),
            (
                Op::Stage(vec!["a b.rs".into()]),
                json!({ "op": "git.stage", "paths": ["a b.rs"] }),
            ),
            (
                Op::Apply {
                    patch: "p".into(),
                    to: To::Index,
                    reverse: true,
                },
                json!({ "op": "git.apply", "patch": "p", "to": "index", "reverse": true }),
            ),
            (
                Op::Pr {
                    title: "T".into(),
                    body: "B".into(),
                    draft: true,
                    base: None,
                },
                json!({ "op": "git.pr", "title": "T", "body": "B", "draft": true }),
            ),
        ] {
            let mut wanted = wanted;
            wanted["node"] = json!("N");
            wanted["root"] = json!("/r");
            assert_eq!(op.at("N", "/r"), wanted);
        }
    }

    #[test]
    fn an_id_says_how_the_diff_is_read_only_where_somebody_chose() {
        for (reading, fields) in [
            (Reading::default(), "staged\u{1f}/r/a"),
            (
                Reading {
                    ignore_whitespace: true,
                    context: Some(25),
                },
                "staged\u{1f}/r/a\u{1f}w,u25",
            ),
        ] {
            let id = diff_id(Between::Staged, "/r/a", reading);
            assert_eq!(URL_SAFE_NO_PAD.decode(id).expect("base64"), fields.as_bytes());
        }
        let without = Reading {
            ignore_whitespace: true,
            context: None,
        };
        for (id, fields) in [
            (
                commit_id("/r", "8a50ea5", without),
                "commit\u{1f}/r\u{1f}8a50ea5\u{1f}w",
            ),
            (branch_id("/r", Reading::default()), "branch\u{1f}/r"),
            (branch_id("/r", without), "branch\u{1f}/r\u{1f}w"),
        ] {
            assert_eq!(URL_SAFE_NO_PAD.decode(id).expect("base64"), fields.as_bytes());
        }
    }
}
