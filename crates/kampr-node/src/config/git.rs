use serde::{Deserialize, Serialize};

/// `[git]`: staging, committing, pushing and pull requests from a client (docs/33).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Git {
    /// GitHub's `gh`: empty looks for it as the operator's shell would, a path is that one, and
    /// `"off"` offers no pull requests.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gh: String,
    /// What git and `gh` run with in place of the operator's login environment.
    #[serde(skip)]
    pub env: Option<Vec<(String, String)>>,
}
