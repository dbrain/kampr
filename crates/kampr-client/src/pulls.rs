//! docs/37 as a client reads it: the `prs.list` answer.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullList {
    /// When GitHub was asked, in unix seconds.
    pub at: i64,
    /// In the order to draw them.
    pub prs: Vec<Pull>,
    /// How many of a group were not sent.
    pub more: BTreeMap<String, u32>,
    pub accounts: Vec<PullAccount>,
    /// A repository or an organisation, and its mode.
    pub notify: BTreeMap<String, String>,
}

/// Every word in it is open to more than this build knows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pull {
    pub url: String,
    pub host: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub login: String,
    pub state: String,
    pub updated: i64,
    pub group: String,
    pub why: String,
    pub who: Option<String>,
    pub when: Option<i64>,
    /// How many more were asked by name.
    pub others: u32,
    pub review: Option<String>,
    pub checks: Option<String>,
    pub bot: Option<PullBot>,
    pub loud: bool,
    /// The sessions with its branch checked out.
    pub panes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullBot {
    pub who: String,
    pub when: Option<i64>,
}

/// A login, and the machine that read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullAccount {
    pub host: String,
    pub login: String,
    pub node: String,
    pub blocked: Vec<String>,
    pub trouble: Option<String>,
}
