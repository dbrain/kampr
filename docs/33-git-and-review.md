# Git, and reviewing an agent's work

**Status: built on the node, in the app and in the terminal client (docs/27).** A job an agent did can be read, corrected, committed, pushed and opened as a pull request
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
- The summary's `repo` is the repository its remote is, as `github.com/owner/name`: the remote the branch follows, else `origin`,
  else the first. The host is lower case and there is never a login in it. It is absent where the address is not a host and a path of two
  parts, and is what a branch's pull request is asked for by (docs/37 §8).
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
- `added` and `removed` are the lines of `changes`, summed as the diffs a client opens them as: the staged and the
  unstaged diff of each file, a conflict against this branch's side, and every line of an untracked text file. So a file
  staged and edited again counts in both, and a renamed one is all new. A binary file counts nothing, nor does an
  untracked one past the first 64 MiB of them. Absent from an older node and where git would not count. Two `git diff
  --numstat`, which on a checkout of 90,000 files and 500 changes add about 25 ms to the 60 of the `status` before them.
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

## In the app

The phone, the web and the desktop app draw one screen (`client/conversation/.../git/`), reached from a folder's
branch strip. With room for both, the files stand beside their diffs; without, a file opens the diffs as a place of
their own.

- **Whitespace** is a third field on the `staged` and `unstaged` ids, `w`. A node that predates it refuses the id,
  and the app asks for the plain one and says whitespace is shown. Nothing is staged in part from a diff that left
  some of it out.
- **The lines between hunks** come from the file itself: the worktree's for what is unstaged, `HEAD`'s for what is
  staged. No node has to be asked for more context.
- **A file in conflict** is shown against this branch's side, and staging it is marking it resolved.
- **Lines are picked** by their numbers: a press picks one, a press on another reaches to it, and a drag picks what
  it crosses, at once for a pointer and after a hold for a finger, whose drag is otherwise the scroll.
- **Committed work is reviewed the same way**: a commit from the log, or everything on the branch since the summary's
  `base`, which is offered only where a summary has one. A comment is drawn on the diff it was made on and nowhere
  else, since the same number is another line in another diff. All of a branch's comments are one review and one
  message, and the message does not say which diff each came from.
- **The quick way in** is "Review changes" in a pane's actions, where its folder is in a repository. The herd does not
  say which panes are in one, so the node is asked with the folder's listing.
- **The counts in a pane's title bar** (`+2,233 −354`) open the same screen. They are there where the bar has room left
  for them after everything else it says, on a phone only held sideways, and not with nothing uncommitted or a node that
  sends no `added`. Only the pane on screen is asked about: on arrival, when its agent's status moves, when somebody
  comes back to it, and every 10 s while the agent works, or ten times what the last answer took if that is longer. One
  is asked at a time, and none while the app is hidden or something covers the pane.
- **A comment on both sides of a change** is about the new lines. One on removed lines says so.
- **A review with no connection is kept** rather than left in the pane as an unsent reply, and one cannot be sent to
  an agent that is waiting on an answer, which would take it as the answer.
