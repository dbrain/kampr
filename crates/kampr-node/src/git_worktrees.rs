//! What git says of a repository's worktrees, and the one way Kampr takes one away. The branch is
//! never touched, and neither is a path git does not list.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub main: bool,
}

impl Tree {
    /// Git goes on listing a worktree whose directory somebody deleted.
    pub(crate) fn gone(&self) -> bool {
        !self.path.exists()
    }
}

/// What a worktree holds that its branch, or any other ref, does not.
#[derive(Debug, Default)]
pub(crate) struct Held {
    pub files: usize,
    pub commits: usize,
    /// As git collapses them: a directory that matches a pattern is named and not what is in it.
    pub ignored: Vec<String>,
}

impl Held {
    /// Ignored files are named and do not block: nearly every checkout has some.
    pub(crate) fn at_stake(&self) -> bool {
        self.files > 0 || self.commits > 0
    }

    pub(crate) fn ignored_list(&self) -> Option<String> {
        const NAMED: usize = 8;
        let named = self.ignored.iter().take(NAMED).cloned().collect::<Vec<_>>();
        match self.ignored.len().saturating_sub(NAMED) {
            _ if named.is_empty() => None,
            0 => Some(named.join(", ")),
            more => Some(format!("{} and {more} more", named.join(", "))),
        }
    }

    /// Why a removal that was not forced is refused.
    pub(crate) fn refusal(&self) -> String {
        let counted = |n: usize, one: &str, many: &str| {
            (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
        };
        let lost = [
            counted(self.files, "changed file", "changed files"),
            counted(self.commits, "commit on no branch", "commits on no branch"),
        ];
        let lost = lost.into_iter().flatten().collect::<Vec<_>>().join(" and ");
        let mut why = format!("this worktree has {lost}, which removing it would lose");
        if let Some(ignored) = self.ignored_list() {
            why.push_str(&format!("; it also deletes ignored files: {ignored}"));
        }
        why
    }
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = std::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Git lists the main worktree first, whichever it was asked from.
pub(crate) fn list(dir: &Path) -> Result<Vec<Tree>> {
    let out = git(dir, &["worktree", "list", "--porcelain", "-z"])?;
    let mut trees: Vec<Tree> = Vec::new();
    for line in out.split('\0') {
        if let Some(path) = line.strip_prefix("worktree ") {
            trees.push(Tree {
                path: path.into(),
                branch: None,
                head: None,
                main: trees.is_empty(),
            });
        } else if let Some(tree) = trees.last_mut() {
            if let Some(branch) = line.strip_prefix("branch ") {
                tree.branch = Some(branch.strip_prefix("refs/heads/").unwrap_or(branch).to_string());
            } else if let Some(head) = line.strip_prefix("HEAD ") {
                tree.head = Some(head.to_string());
            }
        }
    }
    Ok(trees)
}

/// What removing `tree` would lose, asked from its repository's main worktree.
pub(crate) fn held(main: &Path, tree: &Tree) -> Result<Held> {
    let mut held = Held::default();
    if !tree.gone() {
        let args = [
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignored=matching",
        ];
        for entry in git(&tree.path, &args)?.split('\0').filter(|e| !e.is_empty()) {
            match entry.strip_prefix("!! ") {
                Some(ignored) => held.ignored.push(ignored.to_string()),
                None => held.files += 1,
            }
        }
    }
    if tree.branch.is_none()
        && !tree.main
        && let Some(head) = &tree.head
    {
        // `--all` takes in every worktree's HEAD, this one's included, without `--single-worktree`.
        let args = ["rev-list", "--count", "--single-worktree", head, "--not", "--all"];
        held.commits = git(main, &args)?.parse()?;
    }
    Ok(held)
}

/// The directory may be gone and what it stood in may still be a link to where git has it.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => canonical(parent).join(name),
            _ => path.to_path_buf(),
        })
}

/// The linked worktree `path` is, as git has it: not its main one, and not a directory in one.
/// `repo` is where to ask when `path` is no longer there to be asked in.
pub(crate) fn linked(path: &Path, repo: Option<&Path>) -> Result<(PathBuf, Tree)> {
    let wanted = canonical(path);
    let from = match (path.exists(), repo) {
        (true, _) => path,
        (false, Some(repo)) => repo,
        (false, None) => bail!(
            "{} is no longer there; `cwd` has to name its repository",
            path.display()
        ),
    };
    let trees = list(from).with_context(|| format!("{} is not in a git repository", from.display()))?;
    let main = trees.first().context("git lists no worktree here")?.path.clone();
    let tree = trees
        .into_iter()
        .find(|t| canonical(&t.path) == wanted)
        .with_context(|| format!("{} is not a worktree git lists", path.display()))?;
    if tree.main {
        bail!(
            "{} is the repository itself, not a worktree of it",
            path.display()
        );
    }
    Ok((main, tree))
}

pub(crate) fn remove(main: &Path, tree: &Tree, force: bool) -> Result<()> {
    let path = tree.path.display().to_string();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&path);
    git(main, &args).map(drop)
}
