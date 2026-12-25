//! docs/35 as a client reads it: `away.digest` and `away.summary` answers.

use serde::{Deserialize, Serialize};

/// What one agent did in the window, as its machine tells it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwayAgent {
    pub pane: String,
    pub agent: String,
    /// `asking`, `stuck`, `working`, `stopped` or `finished`, and open to more.
    pub state: String,
    pub question: Option<String>,
    pub trouble: Option<String>,
    pub quiet: Option<i64>,
    pub asked: Option<String>,
    pub asks: u32,
    pub did: Option<String>,
    pub turn: Option<String>,
    pub files: Vec<AwayFile>,
    pub changed: u32,
    pub tools: u32,
    pub workers: u32,
    pub links: Vec<AwayLink>,
    pub began: i64,
    pub ended: i64,
    pub busy: i64,
    pub repo: Option<AwayRepo>,
    pub summary: Option<AwaySummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwayFile {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwayLink {
    pub url: String,
    pub pr: bool,
}

/// The repository the work is in, whoever committed to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwayRepo {
    pub root: String,
    pub branch: Option<String>,
    pub commits: Vec<String>,
    pub committed: usize,
    pub uncommitted: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwaySummary {
    pub text: String,
    pub model: String,
    pub usd: f64,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

impl AwayAgent {
    /// What wants somebody first, then the newest.
    pub fn rank(&self) -> (u8, std::cmp::Reverse<i64>) {
        let state = match self.state.as_str() {
            "asking" => 0,
            "stuck" => 1,
            "stopped" => 2,
            "finished" => 3,
            _ => 4,
        };
        (state, std::cmp::Reverse(self.ended))
    }
}
