use std::fmt::Debug;
use std::sync::Arc;

/// Where a child's command runs, which decides how its identity is handed over: a local command's
/// environment reaches it, another machine's does not.
#[derive(Debug, Clone)]
pub enum Reach {
    Here,
    Far {
        via: &'static str,
        explain: Arc<dyn Explain>,
    },
}

impl Reach {
    pub fn via(&self) -> Option<&'static str> {
        match self {
            Self::Here => None,
            Self::Far { via, .. } => Some(via),
        }
    }
}

/// What a command that did not become a link left behind.
#[derive(Debug, Default)]
pub struct Ended {
    pub code: Option<i32>,
    pub stderr: Vec<String>,
    pub error: String,
}

pub trait Explain: Debug + Send + Sync {
    fn explain(&self, ended: &Ended) -> Option<Refusal>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{why}")]
pub struct Refusal {
    pub why: String,
    /// Only a person can lift it, so trying again soon says nothing new.
    pub settled: bool,
}
