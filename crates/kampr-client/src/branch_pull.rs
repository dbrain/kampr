//! docs/37 §8 as a client reads it: the `prs.one` answer. Every word of it is somebody else's.

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BranchPull {
    /// When GitHub was asked, in unix seconds.
    pub at: i64,
    pub url: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub state: String,
    pub review: Option<String>,
    pub checks: Option<String>,
    pub passed: u32,
    pub pending: u32,
    pub failing: Vec<PullCheck>,
    /// In the order of the files, unresolved first.
    pub threads: Vec<PullThread>,
    pub said: Vec<PullReview>,
    /// How many of a list were not sent.
    pub more: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PullCheck {
    pub name: String,
    pub url: Option<String>,
    pub summary: Option<String>,
    pub notes: Vec<PullNote>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PullNote {
    pub path: String,
    pub line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PullThread {
    pub id: String,
    pub path: String,
    /// Absent on one about a whole file, or whose line is gone.
    pub line: Option<u32>,
    pub from: Option<u32>,
    pub side: String,
    pub resolved: bool,
    pub outdated: bool,
    pub url: String,
    pub said: Vec<PullSaid>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PullSaid {
    pub who: String,
    pub bot: bool,
    pub when: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PullReview {
    #[serde(flatten)]
    pub said: PullSaid,
    pub how: String,
    pub url: String,
}

/// `repo` as a repository's summary names it. An answer half a minute old does unless `fresh`.
pub fn ask(repo: &str, branch: &str, fresh: bool) -> Value {
    let mut op = json!({ "op": "prs.one", "name": repo, "args": [branch] });
    if fresh {
        op["mode"] = json!("fresh");
    }
    op
}
