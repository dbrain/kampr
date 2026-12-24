//! A branch's pull request, through GitHub's own `gh`.

use super::child;
use super::tools::Tools;
use super::write::{Repo, done, git};
use crate::manage::{ManageError, ManageOp};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long a summary waits for GitHub. A slower answer is in the next one.
const QUICK: Duration = Duration::from_millis(1500);
const SLOWEST: Duration = Duration::from_secs(20);
const FRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    pub state: String,
    pub draft: bool,
}

struct Known {
    at: Instant,
    pr: Option<Pr>,
}

/// What `gh` last said of each branch. A summary is read every time a screen is opened.
#[derive(Default)]
pub(super) struct Seen {
    known: Mutex<HashMap<(PathBuf, String), Known>>,
    /// When each was asked: an answer whose question is no longer here is out of date.
    asking: Mutex<HashMap<(PathBuf, String), Instant>>,
}

impl Seen {
    /// What is known goes, and so does whatever `gh` is still being asked.
    pub fn forget(&self, root: &Path) {
        let mut asking = self.asking.lock().expect("pull requests");
        asking.retain(|(at, _), _| at != root);
        let mut known = self.known.lock().expect("pull requests");
        known.retain(|(at, _), _| at != root);
    }

    fn opened(&self, root: &Path, branch: String, pr: Pr) {
        self.forget(root);
        let at = Instant::now();
        let mut known = self.known.lock().expect("pull requests");
        known.insert((root.to_path_buf(), branch), Known { at, pr: Some(pr) });
    }
}

impl Tools {
    /// The pull request of `branch`, which is the one checked out in `root`.
    pub fn pr(self: &Arc<Self>, root: &str, branch: &str) -> Option<Pr> {
        let gh = self.gh()?;
        let root = Path::new(root).canonicalize().ok()?;
        let key = (root.clone(), branch.to_string());
        let stale = {
            let known = self.seen.known.lock().expect("pull requests");
            match known.get(&key) {
                Some(known) if known.at.elapsed() < FRESH => return known.pr.clone(),
                stale => stale.and_then(|k| k.pr.clone()),
            }
        };
        let asked = Instant::now();
        {
            let mut asking = self.seen.asking.lock().expect("pull requests");
            if asking.contains_key(&key) {
                return stale;
            }
            asking.insert(key.clone(), asked);
        }
        let (tell, told) = mpsc::channel();
        let tools = self.clone();
        std::thread::spawn(move || {
            let mut command = tools.command(gh, &root);
            command.args(["pr", "view", "--json", "number,url,state,isDraft"]);
            let ran = child::run(command, None, SLOWEST);
            let pr = ran.ok.then(|| read(&ran.out)).flatten();
            let mut asking = tools.seen.asking.lock().expect("pull requests");
            if asking.get(&key) != Some(&asked) {
                return;
            }
            asking.remove(&key);
            let at = Instant::now();
            let mut known = tools.seen.known.lock().expect("pull requests");
            known.insert(key, Known { at, pr: pr.clone() });
            let _ = tell.send(pr);
        });
        told.recv_timeout(QUICK).unwrap_or(stale)
    }
}

fn read(out: &str) -> Option<Pr> {
    let said: Value = serde_json::from_str(out).ok()?;
    Some(Pr {
        number: said["number"].as_u64()?,
        url: said["url"].as_str()?.to_string(),
        state: said["state"].as_str()?.to_lowercase(),
        draft: said["isDraft"].as_bool().unwrap_or_default(),
    })
}

/// Before the push, so a form with no title sends nothing.
pub(super) fn checked(op: &ManageOp) -> Result<(), ManageError> {
    match op.title.as_deref().unwrap_or_default().trim().is_empty() {
        true => Err(ManageError::BadRequest("a pull request needs a `title`".into())),
        false => Ok(()),
    }
}

pub(super) fn create(repo: &Repo, op: &ManageOp) -> Result<Value, ManageError> {
    let gh = repo
        .tools
        .gh()
        .ok_or_else(|| ManageError::Unsupported(format!("{}: this machine has no gh", op.op)))?;
    let mut command = repo.tools.command(gh, repo.root);
    command.args(["pr", "create", "--body-file", "-"]).arg(format!(
        "--title={}",
        op.title.as_deref().unwrap_or_default().trim()
    ));
    if op.draft == Some(true) {
        command.arg("--draft");
    }
    if let Some(base) = op.base.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        command.arg(format!("--base={base}"));
    }
    let body = op.body.as_deref().unwrap_or_default();
    let branch = repo.branch()?;
    let out = done(repo.tools.run(command, Some(body.as_bytes())))?;
    let url = out
        .split_whitespace()
        .rfind(|w| w.starts_with("https://"))
        .ok_or_else(|| git("gh gave no address for the pull request"))?;
    match url.rsplit('/').next().and_then(|n| n.parse().ok()) {
        Some(number) => repo.tools.seen.opened(
            repo.root,
            branch,
            Pr {
                number,
                url: url.to_string(),
                state: "open".into(),
                draft: op.draft == Some(true),
            },
        ),
        None => repo.tools.seen.forget(repo.root),
    }
    Ok(json!({ "url": url }))
}
