# Git, and reviewing an agent's work

**Status: being built; the node's half and the terminal client's (docs/27) are.** A job an agent did can be read, corrected, committed, pushed and opened as a pull request
from any client. The reads are the ones there were (`crates/kampr-node/src/git.rs`: the repository summary, a
diff, a commit, a file at a revision); this adds the writes and the review.

## Writes

Each is a `manage` op a hub relays to `node`, for a full device only. `root` is the repository's top directory
as the summary gave it, `paths` are relative to it. `NodeEntry.ops` names each op a node takes, and a client
offers nothing it does not name. `git.pr` is named only where `gh` is installed.

| Op | Fields | Answer | Does |
|---|---|---|---|
| `git.stage` | `root, paths` | | `git add -A -- <paths>` |
| `git.unstage` | `root, paths` | | the index back to `HEAD` for them; works before a first commit |
| `git.discard` | `root, paths` | | the worktree back to the index; an untracked file is deleted. Clients ask first |
| `git.apply` | `root, patch, to: "index" \| "worktree", reverse?` | | a hunk, or some lines of one. To the index stages, reversed there unstages, reversed to the worktree discards |
| `git.commit` | `root, message, amend?` | `sha` | commits the index, hooks and signing as the machine has them |
| `git.switch` | `root, branch, create?` | | switches, or makes the branch from here |
| `git.fetch`, `git.pull` | `root` | | pull is `--ff-only` |
| `git.push` | `root` | | the current branch, with its upstream set where it has none. Never forced |
| `git.pr` | `root, title, body, draft?, base?` | `url` | `gh pr create`, the branch pushed first |

A refusal is `ok: false` with git's own words in `message`. Codes a client acts on: `git_nothing_staged`,
`git_conflict` (the patch no longer applies: read it again), `git_identity` (no name or email set),
`git_auth` (the remote wants a login only a terminal can give), `git_rejected` (the remote has moved on),
`git_hook` (a hook refused; `message` is what it said) and `git` for the rest. A path that is absolute, has a `..` or is
empty, and a `root` that is not a repository's top, are `bad_request`.

Paths are names, never patterns. A renamed file is unstaged and discarded with the name it had. One op at a time runs
in a repository, and one client's run in the order it sent them, except that `git.fetch`, `git.pull`, `git.push` and
`git.pr` have a lane of their own: wait for the answer to a commit before pushing it. A patch is as `git diff` writes
it; the counts in its `@@` lines are worked out again, so a client that drops lines need not. One read ignoring
whitespace does not apply.

Nothing git runs may wait on a terminal: `GIT_TERMINAL_PROMPT=0`, ssh in batch mode, no editor, no pager. The ops
that reach a remote or run hooks take as long as they take, off the lane other ops wait on.

## Reads, added to

- The summary gains `branches` (local, newest first: `name`, `upstream`, `current`), `remote` (whether there is
  one), `doing` (`merge`, `rebase`, `cherry-pick`, `revert` or absent) and `pr` (`number, url, state, draft`,
  the state `open`, `closed` or `merged`) where `gh` is installed and quick to say. `remote` is a boolean. A slow `gh` is
  left out and is there on the next read.
- A change in conflict has `conflict: true`.
- A diff may be asked for ignoring whitespace, and with more context, so a client can open the lines between hunks: a
  third field in the `diff`, `staged` and `unstaged` ids (docs/04), `w`, `u<lines>` or `w,u<lines>`. `u25` is 25 lines of
  context, up to 100000. A node that names no `git.*` op refuses such an id. With `w`, a file whose only changes are
  whitespace is an empty answer rather than a `404`.
- A commit's id takes that third field after its sha (`commit␟<root>␟<sha>␟w`).
- `branch␟<root>`, with the same optional field (`branch␟<root>␟w`), is everything committed on the branch since it left
  its base, as one patch answered as a commit's is: agents commit as they go, so the uncommitted changes are often not
  the work. It is measured from the merge-base, so what the base gained since is not in it, and nor is what is not
  committed. Nothing committed since, or no base, is a `404`.
- The summary's `base` names what the branch is measured from (`origin/main`): the default branch of the remote it
  follows, or of `origin`, or of the only remote; `main` or `master` where the clone was not told which that is; the local
  one where there is no remote. It is absent where there is none, and on that branch itself with no remote.
- All of it is additive: an older client reads what it always did.

## Review

Comments are the client's until they are sent: kept on the device by node, root and branch, so a review survives a
restart. A comment holds the path, the side (`old` or `new`), the first and last line and the text of those lines.
A comment whose lines have since changed is kept and marked as moved.

Sending writes one message to the agent, by the reply path its pane already has, and then clears them. The agent
offered first is the one working in that repository; any other can be picked. The message is the same from every
client:

````
Review of <branch>, <n> comments:

1. src/main.rs:42-44
```rs
the lines
```
What the comment says.

2. src/lib.rs:7 (removed line)
```rs
the line
```
What the comment says.

An overall note, where one was written.
````

One comment is `1 comment`. The fence's tag is the file's extension, and the fence is longer than any run of
backticks inside it.
