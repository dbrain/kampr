use super::pr;
use super::write::{PR, Repo, done, git};
use crate::manage::{ManageError, ManageOp};
use serde_json::{Value, json};

impl Repo<'_> {
    pub fn remote(&self, op: &ManageOp) -> Result<Value, ManageError> {
        match op.op.as_str() {
            "git.fetch" => self.reach(&["fetch", "-q"]).map(|_| json!({})),
            "git.pull" => self.pull(),
            "git.push" => self.push(),
            PR => {
                pr::checked(op)?;
                self.push()?;
                pr::create(self, op)
            }
            other => Err(ManageError::Unsupported(other.to_string())),
        }
    }

    fn reach(&self, args: &[&str]) -> Result<String, ManageError> {
        done(self.tools.reaching(self.root, args))
    }

    /// The fetch is what takes time, so the repository is held only for the merge.
    fn pull(&self) -> Result<Value, ManageError> {
        let branch = self.branch()?;
        if self
            .said(&["rev-parse", "-q", "--verify", "@{upstream}"])
            .is_none()
        {
            return Err(git(&format!("{branch} follows no branch to pull from")));
        }
        self.reach(&["fetch", "-q"])?;
        let turn = self.tools.turn(self.root);
        let _turn = turn.lock().unwrap_or_else(|held| held.into_inner());
        self.reach(&["merge", "-q", "--ff-only", "@{upstream}"])
            .map(|_| json!({}))
    }

    /// One branch by name: `push.default` and a remote's own refspecs can send more than that, or
    /// force it.
    fn push(&self) -> Result<Value, ManageError> {
        let branch = self.branch()?;
        let config = |key: &str| self.said(&["config", key]);
        let follows = config(&format!("branch.{branch}.merge"));
        let its = config(&format!("branch.{branch}.remote")).filter(|r| r != ".");
        let remotes = self.said(&["remote"]).unwrap_or_default();
        let only = match remotes.lines().collect::<Vec<_>>().as_slice() {
            [] => return Err(git("this repository has no remote to push to")),
            [one] => one.to_string(),
            _ => "origin".to_string(),
        };
        let remote = config(&format!("branch.{branch}.pushRemote"))
            .or_else(|| config("remote.pushDefault"))
            .or(its.clone())
            .unwrap_or(only);
        let upstream = matches!(config("push.default").as_deref(), Some("upstream" | "tracking"));
        let to = follows
            .clone()
            .filter(|_| upstream && its.as_ref() == Some(&remote))
            .unwrap_or_else(|| format!("refs/heads/{branch}"));
        let refs = format!("refs/heads/{branch}:{to}");
        let mut args = vec!["push", "-q"];
        if follows.is_none() || its.is_none() {
            args.push("-u");
        }
        args.extend(["--", &remote, &refs]);
        self.reach(&args)?;
        self.tools.seen.forget(self.root);
        Ok(json!({}))
    }

    pub(super) fn branch(&self) -> Result<String, ManageError> {
        self.said(&["symbolic-ref", "-q", "--short", "HEAD"])
            .ok_or_else(|| git("no branch is checked out here"))
    }
}
