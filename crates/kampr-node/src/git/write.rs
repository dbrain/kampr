//! The writes of docs/33. Blocking: each runs git, and waits its turn in the repository.

use super::child::Ran;
use super::tools::Tools;
use crate::manage::{ManageError, ManageOp};
use kampr_core::wire::ErrorCode;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub const PR: &str = "git.pr";
pub const OPS: [&str; 9] = [
    "git.apply",
    "git.commit",
    "git.discard",
    "git.fetch",
    "git.pull",
    "git.push",
    "git.stage",
    "git.switch",
    "git.unstage",
];

/// How many paths one command line is given.
const AT_ONCE: usize = 500;
/// The end of what git or a hook said: a test run's failure is at the bottom of it.
const SAID: usize = 8000;

pub fn is_git_op(op: &str) -> bool {
    op.starts_with("git.") && op != super::WHERE
}

/// The ops that reach a remote, which nothing else waits behind.
pub fn is_remote(op: &str) -> bool {
    matches!(op, "git.fetch" | "git.pull" | "git.push" | PR)
}

pub(crate) async fn run(tools: Arc<Tools>, op: &ManageOp) -> Result<Value, ManageError> {
    let op = op.clone();
    tokio::task::spawn_blocking(move || write(&tools, &op))
        .await
        .map_err(|e| ManageError::BadRequest(e.to_string()))?
}

fn write(tools: &Tools, op: &ManageOp) -> Result<Value, ManageError> {
    let root = root(tools, op.root.as_deref().unwrap_or_default())?;
    let repo = Repo { tools, root: &root };
    if is_remote(&op.op) {
        return repo.remote(op);
    }
    let turn = tools.turn(&root);
    let _turn = turn.lock().unwrap_or_else(|held| held.into_inner());
    match op.op.as_str() {
        "git.stage" => repo.each(&["add", "-A", "--"], &paths(op)?),
        "git.unstage" => repo.unstage(paths(op)?),
        "git.discard" => repo.discard(paths(op)?),
        "git.apply" => repo.apply(op),
        "git.commit" => repo.commit(op),
        "git.switch" => repo.switch(op),
        other => Err(ManageError::Unsupported(other.to_string())),
    }
}

/// A repository's own top and nothing under it: `paths` are relative to it, and what a client may
/// do in one it was shown is not what it may do in whichever holds some directory.
fn root(tools: &Tools, given: &str) -> Result<PathBuf, ManageError> {
    let no = || ManageError::BadRequest(format!("{given:?} is not the top of a git repository"));
    let path = Path::new(given);
    if !path.is_absolute() || !path.is_dir() {
        return Err(no());
    }
    let top = tools
        .said(path, &["rev-parse", "--show-toplevel"])
        .ok_or_else(no)?;
    match (path.canonicalize(), Path::new(&top).canonicalize()) {
        (Ok(path), Ok(top)) if path == top => Ok(top),
        _ => Err(no()),
    }
}

fn paths(op: &ManageOp) -> Result<Vec<String>, ManageError> {
    let paths = op.paths.clone().unwrap_or_default();
    if paths.is_empty() {
        return Err(ManageError::BadRequest(format!("{} needs `paths`", op.op)));
    }
    match paths.iter().find(|p| !inside(p)) {
        Some(out) => Err(ManageError::BadRequest(format!(
            "{out:?} is not a path in the repository"
        ))),
        None => Ok(paths),
    }
}

fn inside(path: &str) -> bool {
    !path.contains('\0')
        && Path::new(path).components().next().is_some()
        && Path::new(path).components().all(|part| match part {
            Component::Normal(name) => !name.eq_ignore_ascii_case(".git"),
            _ => false,
        })
}

pub(super) struct Repo<'a> {
    pub tools: &'a Tools,
    pub root: &'a Path,
}

impl Repo<'_> {
    fn git(&self, args: &[&str]) -> Ran {
        self.tools.git(self.root, args, None)
    }

    pub fn said(&self, args: &[&str]) -> Option<String> {
        self.tools.said(self.root, args)
    }

    fn each(&self, args: &[&str], paths: &[String]) -> Result<Value, ManageError> {
        for some in paths.chunks(AT_ONCE) {
            done(self.git(&with(args, some)))?;
        }
        Ok(json!({}))
    }

    /// What `ls-files` lists of `paths`.
    fn listed(&self, how: &[&str], paths: &[String]) -> Result<Vec<String>, ManageError> {
        let mut found = Vec::new();
        for some in paths.chunks(AT_ONCE) {
            let args: Vec<&str> = ["ls-files", "-z"]
                .into_iter()
                .chain(how.iter().copied())
                .collect();
            let ran = self.git(&with(&[args.as_slice(), &["--"]].concat(), some));
            let out = ran.out.clone();
            done(ran)?;
            found.extend(out.split('\0').filter(|p| !p.is_empty()).map(str::to_string));
        }
        Ok(found)
    }

    /// The name a renamed file had, on the side of the index `moved` reads, so both halves go
    /// back together.
    fn with_old_names(&self, mut paths: Vec<String>, moved: fn(&super::Change) -> char) -> Vec<String> {
        let changes = super::status(self.root, true).map_or_else(|_| Vec::new(), |s| s.changes);
        let old = changes
            .into_iter()
            .filter(|c| moved(c) == 'R' && paths.contains(&c.path))
            .filter_map(|c| c.orig);
        let old: Vec<String> = old.collect();
        paths.extend(old);
        paths
    }

    fn unstage(&self, paths: Vec<String>) -> Result<Value, ManageError> {
        let paths = self.with_old_names(paths, |c| c.staged);
        match self.said(&["rev-parse", "-q", "--verify", "HEAD"]) {
            Some(_) => self.each(&["reset", "-q", "HEAD", "--"], &paths),
            None => self.each(&["rm", "-r", "-q", "-f", "--cached", "--"], &paths),
        }
    }

    fn discard(&self, paths: Vec<String>) -> Result<Value, ManageError> {
        let paths = self.with_old_names(paths, |c| c.unstaged);
        let holds = |listed: &[String], path: &String| {
            let below = format!("{}/", path.trim_end_matches('/'));
            listed.iter().any(|l| l == path || l.starts_with(&below))
        };
        let known = self.listed(&[], &paths)?;
        let loose = self.listed(&["--others", "--exclude-standard"], &paths)?;
        let of = |listed: &[String]| -> Vec<String> {
            paths.iter().filter(|p| holds(listed, p)).cloned().collect()
        };
        let (known, loose) = (of(&known), of(&loose));
        if known.is_empty() && loose.is_empty() {
            return Err(git("there is nothing of those to discard"));
        }
        self.each(&["checkout", "-q", "--"], &known)?;
        self.each(&["clean", "-f", "-d", "-q", "--"], &loose)
    }

    fn apply(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let mut patch = op.patch.clone().unwrap_or_default();
        if patch.trim().is_empty() {
            return Err(ManageError::BadRequest("git.apply needs a `patch`".into()));
        }
        if !patch.ends_with('\n') {
            patch.push('\n');
        }
        let mut args = vec!["apply", "--recount", "--whitespace=nowarn"];
        match op.to.as_deref() {
            Some("index") => args.push("--cached"),
            Some("worktree") => {}
            _ => {
                return Err(ManageError::BadRequest(
                    "git.apply goes `to` the \"index\" or the \"worktree\"".into(),
                ));
            }
        }
        if op.reverse == Some(true) {
            args.push("--reverse");
        }
        let ran = self.tools.git(self.root, &args, Some(patch.as_bytes()));
        let stale = [
            "patch does not apply",
            "does not exist in index",
            "does not match index",
            "already exists in",
            "No such file or directory",
        ];
        match !ran.ok && stale.iter().any(|s| ran.err.contains(s)) {
            true => Err(ManageError::Git(ErrorCode::GitConflict, words(&ran))),
            false => done(ran).map(|_| json!({})),
        }
    }

    fn commit(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let message = op.message.as_deref().unwrap_or_default();
        let amend = op.amend == Some(true);
        if message.trim().is_empty() && !amend {
            return Err(ManageError::BadRequest("a commit needs a `message`".into()));
        }
        let staged = self.git(&["diff", "--cached", "--quiet"]).code == Some(1);
        if !staged && !amend && super::standing::doing(self.root).is_none() {
            return Err(ManageError::Git(
                ErrorCode::GitNothingStaged,
                "nothing is staged".into(),
            ));
        }
        let mut args = vec!["commit", "-q"];
        if amend {
            args.push("--amend");
        }
        let ran = match message.trim().is_empty() {
            true => {
                args.push("--no-edit");
                self.git(&args)
            }
            false => {
                args.extend(["-F", "-"]);
                self.tools.git(self.root, &args, Some(message.as_bytes()))
            }
        };
        done(ran)?;
        Ok(json!({ "sha": self.said(&["rev-parse", "HEAD"]) }))
    }

    fn switch(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let branch = op.branch.as_deref().unwrap_or_default().trim();
        if branch.is_empty() || branch.starts_with('-') {
            return Err(ManageError::BadRequest(format!("{branch:?} is not a branch")));
        }
        let mut args = vec!["switch", "-q"];
        if op.create == Some(true) {
            args.push("-c");
        }
        args.push(branch);
        done(self.git(&args)).map(|_| json!({}))
    }
}

fn with<'a>(args: &[&'a str], paths: &'a [String]) -> Vec<&'a str> {
    let literal = std::iter::once("--literal-pathspecs");
    literal
        .chain(args.iter().copied())
        .chain(paths.iter().map(String::as_str))
        .collect()
}

pub(super) fn git(why: &str) -> ManageError {
    ManageError::Git(ErrorCode::Git, why.to_string())
}

/// What a run came to, with the code a client acts on.
pub(super) fn done(ran: Ran) -> Result<String, ManageError> {
    if ran.ok {
        return Ok(ran.out);
    }
    const TOLD: [(ErrorCode, &[&str]); 3] = [
        (
            ErrorCode::GitIdentity,
            &[
                "Please tell me who you are",
                "empty ident name",
                "auto-detect email address",
                "no email was given",
                "no name was given",
            ],
        ),
        (
            ErrorCode::GitAuth,
            &[
                "Authentication failed",
                "could not read Username",
                "could not read Password",
                "terminal prompts disabled",
                "Permission denied (",
                "Host key verification failed",
                "gh auth login",
            ],
        ),
        (
            ErrorCode::GitRejected,
            &[
                "(fetch first)",
                "(non-fast-forward)",
                "Not possible to fast-forward",
            ],
        ),
    ];
    let code = match ran.hook {
        Some(_) => ErrorCode::GitHook,
        None => TOLD
            .iter()
            .find(|(_, says)| says.iter().any(|s| ran.err.contains(s)))
            .map_or(ErrorCode::Git, |(code, _)| *code),
    };
    Err(ManageError::Git(code, words(&ran)))
}

/// Git's own words, less its advice about commands nobody here is typing.
fn words(ran: &Ran) -> String {
    let all = match ran.err.trim().is_empty() {
        true => &ran.out,
        false => &ran.err,
    };
    let said: Vec<String> = plain(all)
        .lines()
        .filter(|line| !line.starts_with("hint:"))
        .map(|line| line.trim_end().to_string())
        .collect();
    let said = said.join("\n").trim().to_string();
    match (said.is_empty(), &ran.hook) {
        (true, Some(hook)) => format!("the {hook} hook refused and said nothing"),
        (true, None) => "git refused and said nothing".into(),
        _ if said.len() <= SAID => said,
        _ => {
            let from = (said.len() - SAID..).find(|at| said.is_char_boundary(*at));
            format!("…{}", &said[from.unwrap_or_default()..])
        }
    }
}

/// Without the colours a hook prints whether or not it was asked not to.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                if chars.next() == Some('[') {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                }
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// An op as a person is asked to allow it (docs/28). A retry is told from another write by these
/// words, so two that differ must not read the same.
pub fn said(op: &ManageOp) -> String {
    let root = op.root.as_deref().unwrap_or_default();
    let about = match op.op.as_str() {
        "git.apply" => {
            let patch = op.patch.as_deref().unwrap_or_default();
            let files = patched(patch).join(", ");
            let digest = <sha2::Sha256 as sha2::Digest>::digest(patch);
            let mark: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
            let back = if op.reverse == Some(true) { "undo " } else { "" };
            let to = op.to.as_deref().unwrap_or_default();
            format!("{back}part of {files} in the {to} (patch {mark})")
        }
        "git.commit" => {
            let amend = if op.amend == Some(true) { "amend " } else { "" };
            format!("{amend}{:?}", op.message.as_deref().unwrap_or_default())
        }
        "git.switch" => {
            let new = if op.create == Some(true) { "new " } else { "" };
            format!("{new}{}", op.branch.as_deref().unwrap_or_default())
        }
        PR => format!(
            "{}{:?} into {} {:?}",
            if op.draft == Some(true) { "draft " } else { "" },
            op.title.as_deref().unwrap_or_default(),
            op.base.as_deref().unwrap_or("the default branch"),
            op.body.as_deref().unwrap_or_default()
        ),
        _ => op.paths.clone().unwrap_or_default().join(", "),
    };
    format!("{} {about} · in {root}", op.op).replace("  ", " ")
}

/// The files a patch names, for a person and the audit log.
pub fn patched(patch: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for line in patch.lines() {
        let named = line.strip_prefix("+++ ").or_else(|| line.strip_prefix("--- "));
        let Some(name) = named.filter(|n| *n != "/dev/null") else {
            continue;
        };
        let name = name.trim_end_matches('\t');
        let name = name
            .strip_prefix("a/")
            .or_else(|| name.strip_prefix("b/"))
            .unwrap_or(name)
            .to_string();
        if !files.contains(&name) {
            files.push(name);
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_writes_that_differ_are_asked_about_in_different_words() {
        let op = |fields: Value| -> ManageOp {
            let mut fields = fields;
            fields["root"] = json!("/r");
            serde_json::from_value(fields).expect("an op")
        };
        let patch = |line: &str| format!("--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+{line}\n");
        let asked: Vec<String> = [
            json!({ "op": "git.push" }),
            json!({ "op": "git.stage", "paths": ["a"] }),
            json!({ "op": "git.stage", "paths": ["a", "b"] }),
            json!({ "op": "git.discard", "paths": ["a"] }),
            json!({ "op": "git.apply", "to": "index", "patch": patch("b") }),
            json!({ "op": "git.apply", "to": "index", "patch": patch("c") }),
            json!({ "op": "git.apply", "to": "worktree", "patch": patch("b") }),
            json!({ "op": "git.apply", "to": "worktree", "patch": patch("b"), "reverse": true }),
            json!({ "op": "git.commit", "message": "m" }),
            json!({ "op": "git.commit", "message": "m", "amend": true }),
            json!({ "op": "git.switch", "branch": "b" }),
            json!({ "op": "git.switch", "branch": "b", "create": true }),
            json!({ "op": "git.pr", "title": "t", "body": "b" }),
            json!({ "op": "git.pr", "title": "t", "body": "c" }),
            json!({ "op": "git.pr", "title": "t", "body": "b", "draft": true }),
        ]
        .map(|fields| said(&op(fields)))
        .into();
        assert_eq!(asked[0], "git.push · in /r");
        assert!(
            asked[4].starts_with("git.apply part of x.rs in the index (patch "),
            "{asked:?}"
        );
        let apart: std::collections::HashSet<&String> = asked.iter().collect();
        assert_eq!(apart.len(), asked.len(), "{asked:#?}");
    }
}
