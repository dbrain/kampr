//! Where a repository stands beyond its changes: its branches, a remote, a merge half done.

use super::{address, run_text};
use serde::Serialize;
use std::path::Path;

const MOST_BRANCHES: &str = "--count=200";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Branch {
    pub name: String,
    pub upstream: Option<String>,
    pub current: bool,
}

pub(super) fn branches(root: &Path) -> Vec<Branch> {
    let format = "--format=%(refname:lstrip=2)%1f%(upstream:short)%1f%(HEAD)";
    let args = [
        "for-each-ref",
        "--sort=-committerdate",
        MOST_BRANCHES,
        format,
        "refs/heads",
    ];
    let listed = run_text(root, args).unwrap_or_default();
    listed
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\u{1f}');
            Some(Branch {
                name: fields.next()?.to_string(),
                upstream: fields.next().filter(|u| !u.is_empty()).map(str::to_string),
                current: fields.next() == Some("*"),
            })
        })
        .collect()
}

/// One line git answers with, or nothing.
type Said<'a> = &'a dyn Fn(&[&str]) -> Option<String>;

fn said(root: &Path) -> impl Fn(&[&str]) -> Option<String> {
    move |args| {
        let said = run_text(root, args).ok()?;
        Some(said.trim().to_string()).filter(|s| !s.is_empty())
    }
}

fn follows(said: Said, branch: Option<&str>) -> Option<String> {
    said(&["config", &format!("branch.{}.remote", branch?)])
}

/// The remote to go by: the one that is followed, then `origin`, then the first there is.
fn remote_of(said: Said, follows: Option<&str>) -> Option<String> {
    let remotes = said(&["remote"])?;
    let named = |name: &str| remotes.lines().find(|known| *known == name);
    let remote = follows.and_then(named).or_else(|| named("origin"));
    remote.or(remotes.lines().next()).map(str::to_string)
}

/// The repository the branch's remote is, as `github.com/owner/name`.
pub(super) fn repo(said: Said, branch: Option<&str>) -> Option<String> {
    let follows = follows(said, branch);
    // `gh pr checkout` of a fork's branch has it follow an address, with no remote made for it.
    follows.as_deref().and_then(address::repository).or_else(|| {
        let remote = remote_of(said, follows.as_deref())?;
        address::repository(&said(&["remote", "get-url", &remote])?)
    })
}

pub(super) fn summed(root: &Path, branch: Option<&str>) -> Option<String> {
    repo(&said(root), branch)
}

/// The default branch of the remote this one follows, or of the only one there is: `origin/main`.
/// A clone is told which that is; anywhere else it is `main` or `master`, whichever there is. With
/// no remote it is the local one, for any branch but itself.
pub(super) fn base(root: &Path) -> Option<String> {
    let said = said(root);
    let branch = said(&["symbolic-ref", "-q", "--short", "HEAD"]);
    let remote = remote_of(&said, follows(&said, branch.as_deref()).as_deref());
    let there = |name: &String| {
        let full = match remote {
            Some(_) => format!("refs/remotes/{name}"),
            None => format!("refs/heads/{name}"),
        };
        said(&["rev-parse", "-q", "--verify", &full]).is_some()
    };
    let usual = ["main", "master"];
    match &remote {
        Some(remote) => said(&[
            "symbolic-ref",
            "-q",
            "--short",
            &format!("refs/remotes/{remote}/HEAD"),
        ])
        .into_iter()
        .chain(usual.map(|name| format!("{remote}/{name}")))
        .find(there),
        None => usual
            .map(str::to_string)
            .into_iter()
            .filter(|name| branch.as_ref() != Some(name))
            .find(there),
    }
}

pub(super) fn remote(root: &Path) -> bool {
    run_text(root, ["remote"]).is_ok_and(|said| !said.trim().is_empty())
}

/// A rebase picks commits as it goes, so it is asked about first.
pub(super) fn doing(root: &Path) -> Option<&'static str> {
    let dir = run_text(root, ["rev-parse", "--absolute-git-dir"]).ok()?;
    let dir = Path::new(dir.trim_end_matches('\n'));
    [
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ]
    .into_iter()
    .find(|(mark, _)| dir.join(mark).exists())
    .map(|(_, doing)| doing)
}
