use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `[history]`: what is kept of a Kampr session once it has ended (docs/30).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// `false` deletes an ended session, as `native.forget` did before there was an archive.
    pub keep: bool,
    /// Empty is `<state dir>/history`: the session root is tmpfs, and a boot would take it.
    pub dir: String,
    pub max_size_mb: u64,
    pub max_age_days: u64,
    /// How long a finished agent run stays in the herd, so a `kampr_run` still waiting reads its end.
    pub linger_secs: u64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            keep: true,
            dir: String::new(),
            max_size_mb: 2048,
            max_age_days: 3,
            linger_secs: 120,
        }
    }
}

impl History {
    pub fn dir_in(&self, state_dir: &Path) -> PathBuf {
        match self.dir.trim() {
            "" => state_dir.join("history"),
            dir => PathBuf::from(dir),
        }
    }

    pub fn linger(&self) -> Duration {
        Duration::from_secs(self.linger_secs)
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_size_mb.saturating_mul(1 << 20)
    }

    pub fn max_age(&self) -> Duration {
        Duration::from_secs(self.max_age_days.saturating_mul(86_400))
    }
}

/// `[search]`: what Kampr sessions printed (docs/30 §3), and what was said in conversations and is in
/// the files of the repositories panes are in (docs/30 §5).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Search {
    pub output: bool,
    pub include_ended: bool,
    pub max_scan_mb: u64,
    pub timeout_ms: u64,
    pub max_hits: usize,
    /// `search.convos`, which keeps what was said under `<state dir>/search`.
    pub conversations: bool,
    /// `search.files`.
    pub files: bool,
    pub files_timeout_ms: u64,
    /// Reserved for a trigram index; `"off"` is the only value understood.
    pub index: String,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            output: true,
            include_ended: true,
            max_scan_mb: 256,
            timeout_ms: 1500,
            max_hits: 50,
            conversations: true,
            files: true,
            files_timeout_ms: 3000,
            index: "off".into(),
        }
    }
}
