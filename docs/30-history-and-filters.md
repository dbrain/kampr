# Session history and filters

**Status: built 2026-12-09, not yet released.** Comes out of three reports: agent runs from `kampr_run` stay
in the list forever, a shell left with ctrl+d stays as `exited 1` or `exited 127`, and there is no
way to look at one machine without the rest of the herd around it.

## What was wrong

A Kampr session that ended was either forgotten, which deleted its output, or kept in the list so its
output could still be read (docs/17 §4, docs/28). Neither was right:

- A shell's exit code on ctrl+d is its *last command's*, so `exited 127` only means the last thing
  typed was not found. The "a failure stays" rule kept ordinary logouts.
- An agent's run was kept until the agent called `kampr_stop`, so its output stayed greppable.
  Agents don't call it, so runs piled up.
- Session logs live on tmpfs, so a reboot lost the history that keeping them was meant to save.

## 1. History: an ended session leaves the list and keeps its output

Whenever the node would delete a Kampr session's directory (a native session that ended, for any
reason or with any code; one closed on purpose; a `native.forget` or `fleet.forget`), it first
copies the session into the archive at `<history dir>/<session id>/`. The copy holds what replaying
it needs (the log segments, `sizes.jsonl`, screen checkpoints, `spec.json`, the exit record) plus
`record.json`:

```json
{
  "id": "n:01J…",            // the local pane id it had while live: n:<sid> or fleet:<sid>
  "session": "01J…",
  "kind": "native",          // or "fleet"
  "label": "build",          // optional
  "command": "cargo test",   // the fleet command, or argv joined; see below
  "cwd": "/home/me/dev/x",   // optional
  "cohort": "…", "grant": "…", // fleet runs only, optional
  "container": "db",         // a shell into a Docker container, optional
  "tags": ["deploy"],
  "started_unix": 1765260000,
  "ended_unix": 1765260042,
  "exit": { "code": 1 },     // or { "signal": 9 }, or {} when unknown
  "bytes": 123456
}
```

- **The id does not change.** A session keeps its global pane id (`<node>/n:<sid>` or
  `<node>/fleet:<sid>`) in the archive, so `watch`, `find` and scrollback reads of an id that left
  the herd are served from the archive, read-only. An input to one is refused as ended.
- **A native session leaves at once.** It leaves the herd the moment it ends, like a session closed
  on purpose. Its exit status moves to the history entry.
- **An agent's run lingers.** A fleet run with a grant stays in the herd for `linger_secs` after it
  exits (default 120), so a `kampr_run` still waiting sees the exit and reads its tail. Then it is
  archived and leaves.
- **A Fleet board run stays** until it is forgotten, as before, because the board is where its
  result is read. Forgetting it archives it.
- **A resumed session is not archived** where the new one starts with its screen or draws its
  conversation again (docs/25). A lost one is archived with the last of its offers.
- **Retention.** Archiving and node start both prune the archive, oldest `ended_unix` first, until
  it is under `max_size_mb` and nothing is older than `max_age_days`.
- **A native session's command stays off the wire** unless `[naming] send_argv` is on, as on its
  live pane, because a command line can carry a password. `history.list` leaves it out, and
  neither `query` nor `history.search` titles match on it. A fleet run's command is always sent.
- **A session a signal killed** leaves the herd but keeps its resume offer (docs/25), which is only
  ever offered. `resume = "auto"` skips archived sessions.
- herdr panes are out of scope: herdr owns their output (probe #686).

## 2. Filters

A filter is a set of terms, each one an include or (with `-`) an exclude:

| Term | Matches |
|---|---|
| `@name` | panes and containers on the machine whose name starts with `name` (case-insensitive) |
| `is:terminal` | panes with a terminal that are not agent runs |
| `is:docker` | containers |
| `is:agent` | MCP agent runs (a fleet run with a grant) |
| `is:waiting`, `is:working` | panes in that agent status |
| `is:ended` | history entries, which are otherwise not shown |
| `#tag` | panes and history entries carrying the tag |
| `agent:<grant>` | an agent's runs, by grant name |

Includes of the same kind are alternatives (`@a @b` is either machine) and different kinds must all
hold. An exclude removes whatever it matches.

- **The tabs stay.** A host still has Terminals, Docker and Background. A filter narrows every tab
  and every host at once.
- **Two lifetimes.** A *standing* filter is stored per device (for example `-is:agent`, never show
  MCP agents). A *focus* holds until it is cleared (for example `@dev`, just this machine).
  Clearing the focus leaves standing filters alone.
- **History is a filter.** `is:ended` lists the archive, from `history.list` on each machine
  shown, in the same list, newest first. Opening an entry opens its pane, read-only.

### Where it is set and shown

- **Ctrl+K / Cmd+K shows everything.** A match that a filter hides is still listed, marked hidden.
  A query made only of filter terms offers them: `@dev` offers "Focus on dev", `@dev @box` offers
  "Focus on dev or box", and an all-exclude query such as `-is:agent` offers "Always hide agent runs"
  (standing) as well as the focus. A new focus replaces the focus terms of the same kinds.
- **The session list** has one line above it while anything is in force: a chip per term with its
  own ×, standing filters dimmed, and *Clear* for the focus. Nothing is shown when no filter is in
  force.
- **A machine's header** has "Focus on this machine" in its … menu (`f` on a heading in the
  terminal client). A second machine focus replaces the first.
- **Where they are kept.** Per device, both of them, so a focus survives a reload. The terminal client keeps them in
  `tui.toml`: standing filters as `filters = [...]`, the focus of each herd under `[focus]` by the
  herd's origin, plus `output_search = false` to turn In output off.
- **The terminal client** takes the same terms in its goto and shows the same line above its
  sidebar.

## 3. Searching what sessions printed

Below the instant name matches, Ctrl+K has an **In output** section that fills in a moment later
with lines from Kampr session logs, live and archived. Picking one opens the session with the
in-pane search started on the query.

- **`history.search`** searches every Kampr session log on one node, live and archived. The client
  sends it to each machine that offers it, once typing pauses, ignores answers to a query that has
  been replaced, and says when a machine stopped early.
- **Plain text, not embeddings.** What gets typed here is literal: a host, `cargo`, an error string.
  A line matches when it holds every word of the query, case-insensitive, with colour and cursor
  codes stripped. Embeddings would need a model on every node and re-indexing logs that change all
  the time.
- **A scan first.** Logs are read newest session first, at most 3 hits per session. `index` is
  reserved for a trigram index if scanning gets too slow; `"off"` is the only value today.

§5 widens the same box to conversations and files.

## 4. Tags

A tag is a short word on a pane: lowercase letters, digits, `-`, `_` and `.`, at most 32
characters, at most 16 on a pane.

- The node keeps them in `<state dir>/tags.json`, by global pane id (a node serving several herdr
  sessions has a `w1:p1` in each), for every kind of pane, herdr's included. Tags of a pane not seen for 7 days are dropped. Archiving copies a session's tags into
  its record.
- `pane.tags {at, tags}` replaces a pane's tags. `fleet.run` takes `tags` too, and `kampr_run` has
  a `tags` argument.
- The operator edits them from the pane's menu.

**A machine has tags too.** They are the hub's, like the machines' order (`herd.tags {node, tags}`,
kept in its database), and set from the machine's … menu. `#work` matches every session and
container on a machine tagged `work`, as well as sessions tagged `work` anywhere, and `-#work`
takes a work machine away whole, heading included. The terminal client filters by them the same
way, and edits them from a host's menu or its settings.

## 5. Searching everywhere

The box can also look through every conversation, live and past, and the files of the repositories
your panes are in, on every machine. **It is off until asked for**: *Names / Everywhere* under the
field in the app, or Ctrl+F (⌘F on a Mac) in either client, widens the search being typed and that
one only. Appearance → Search → "Always search everywhere", or `search_everywhere = true` in
`tui.toml`, opens the box that way.

What is found is listed under the names a kind at a time, with how many each kind matched:
conversations, then files, then output. A conversation opens at the turn, with its own search
standing on it. A file opens at the line. A machine that stopped early, or is still reading, says
so.

### Conversations

`search.convos` searches what was *said*: prompts, replies, plans, a conversation's title, and the
one-line heading of each tool call (its name and its command or path). **What tools printed, diffs
and code dumps are left out.** On the machine this was measured on that is 25 MB of 4 GB, and the
rest is what makes grepping transcripts both slow and useless.

- **Every harness that keeps transcripts**: Claude, Codex, agy, omp and pi, through the parsers the
  conversation view uses, so a hit names a turn that view can open. A conversation one of them
  launched (a subagent's) is not searched on its own. Muffit's stored sessions are found only where
  the harness it drove left a transcript in the usual place.
- **An index, built on first use.** The first search reads every transcript on up to four threads
  (a quarter of the cores), newest first, and answers with what it has after 0.6 s:
  `stopped = "unread"` and how many are left. The clients ask again every 2 s until nothing is.
  After that only a transcript that moved is read again, at most every 10 s, so a turn written just
  now can be missing for that long.
- **Kept in `<state dir>/search`**, one file per conversation, readable by the node's user alone,
  and deleted when its transcript is. Memory is let go after 10 minutes without a search.
- **Past conversations open read-only.** One no pane is on gets the pane id
  `<node>/past:<handle>`. It can be watched, paged and searched like any pane, through a hub too,
  and takes no input. The handle names a transcript, and one the harness does not list is refused.
  A conversation still in a pane is named by that pane.

### Files

`search.files` runs `git grep` in the repositories the machine's panes are in, up to 24 of them,
and matches file names. Untracked files are included and ignored ones are not. A line has to hold
every word. Two worktrees of a repository holding the same line list it once. It reads paths, so it
is refused to a read-only device as the file browser is, and an agent needs a grant for it.

### Order

Recent first, then how well it matches: hits are grouped by last day, week, month and older, and
inside a group the exact phrase beats its words apart, words beat tool headings, and a prompt beats
a reply. A summary a harness wrote of its own conversation ranks with the tool headings, because it
says again everything that was asked. A file's name comes before its lines. No conversation or file gives more than 3 hits.
Across machines, each one's best comes before any one's second.

Matching is literal and ignores case, as in §3.

### Cancelling

Each search carries `ask`, an id for the box it was typed in. A node stops a search when a newer
one of the same kind arrives with the same `ask`, and an empty `query` only stops it.

### Measured

A 16-core desktop with other builds on it (load 36 to 55), 382 transcripts of 4 GB, and six
repositories; an optimised build, read only (`probe_search` in `search/mod.rs`).

| | |
|---|---|
| First search ever: what it answers with | 0.65 s, with the 4 to 8 newest conversations read |
| Reading all of them, once | 15 s, and 42 s at the highest load |
| Kept on disk | 46 MB |
| First search after 10 idle minutes, from disk | 0.25 to 0.6 s |
| A conversation search after that | 70 to 140 ms, and 0.2 s more while a transcript is being written |
| A file search over the six | 0.12 to 0.55 s |
| The same with nothing in the page cache | past its 3 s limit, on the one run that began cold |

A cold file search answers with the lines it reached and says it stopped early; the next one finds
the files cached. Common words are the weak spot: `the` matches 20,000 turns, and recency is all
that orders them.

## Configuration

```toml
[history]
keep = true          # false: an ended session is deleted, as forget did before
dir = ""             # default: <state dir>/history
max_size_mb = 2048
max_age_days = 3     # the archive is everything a session printed, on disk
linger_secs = 120    # how long a finished agent run stays in the herd

[search]
output = true        # false: the node refuses history.search and does not offer it
include_ended = true # search the archive as well as live sessions
max_scan_mb = 256    # per query; past it the answer says stopped = "bytes"
timeout_ms = 1500    # per query; past it the answer says stopped = "timeout"
max_hits = 50
index = "off"
conversations = true    # search.convos
files = true            # search.files
files_timeout_ms = 3000 # search.files; the conversations' limit is timeout_ms
```

The client's own settings, under Appearance → Search: output search on or off, the pause before
asking (300 ms), the shortest query sent (3 characters), and whether the box opens searching
everywhere (off).

## Wire (additive)

| Message | Shape |
|---|---|
| `manage {op: "history.list", node, query?, grant?, ids?, before?, limit?}` | `managed` with `history: [entry]`, `more`. An entry is `record.json` with `id` made global and `node_id` added. `query` matches label, command, cwd and tags; `ids` fetches named entries; `before` is an `ended_unix` cursor; `limit` defaults to 100 |
| `manage {op: "history.search", node, query, include_ended?, limit?}` | `managed` with `hits: [{pane, line, ended, title}]`, `total`, `scanned_bytes`, `stopped` (`"bytes"`, `"timeout"` or absent). `pane` is global |
| `manage {op: "search.convos", node, query, ask?, limit?}` | `managed` with `hits: [{pane, turn?, role?, agent, cwd?, at, line, title, ended}]`, `total`, `stopped` (`"unread"`, `"timeout"`, `"replaced"` or absent) and `unread`. A title that matched is one hit, on the turn it was taken from; `turn` is absent where no turn said it; `at` is unix seconds |
| `manage {op: "search.files", node, query, ask?, cwd?, limit?}` | `managed` with `hits: [{path, row?, at, line, title}]`, `total`, `stopped` (`"timeout"`, `"matches"`, `"repos"`, `"replaced"` or absent). `title` is the path in its repository; `row` is absent where the name is what matched; `cwd` puts one repository first |
| `manage {op: "pane.tags", at, tags}` | `managed` ok |
| `manage {op: "fleet.run", …, tags?}` | as before |
| `PaneEntry.tags` | absent when empty |
| `manage {op: "herd.tags", node, tags}` | `managed` ok; the hub's, never routed |
| `NodeEntry.tags` | the machine's, stamped by the hub; absent when empty |
| `NodeEntry.ops` | names `history.list` and `pane.tags` on a node that has them, and `history.search` where output search is on. A machine's own entry also names `search.convos` and `search.files` |

The history ops and `search.convos` are reads: a read-only device and an agent's grant may send them.
`search.files` is not. A hub relays
them to the node they name, as it does `worktree.list`.

## Open questions

- Should a live run, which the agent has stopped waiting on, count as `is:agent` or as an ordinary
  terminal once a person takes it over?
- Should standing filters sync across a person's devices, or stay per device like the other prefs?
