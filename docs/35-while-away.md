# 34. While you were away

One screen that says what every agent did since this device was last looked at: what it was asked,
what came of it, the files it changed, how long it worked, and whether it finished, stopped, is
stuck or is asking. Each entry leads to the pane, the diff and any pull request it named.

It is told from what the machines already hold. No model is asked, and nothing is spent, unless
somebody presses Summarise.

## 1. The ops

Both are `manage` ops, relayed by a hub to the node they name. A node lists them in its
`NodeEntry.ops`, and a client offers only what is listed.

### `away.digest`

```jsonc
{ "t": "manage", "op": "away.digest", "node": "01J…", "since": "1766491200", "rid": "…" }
```

`since` is unix seconds, as a string: the field is `docker.detail`'s cursor, which is one. The op
changes nothing, so a read-only device and any agent's grant may send it, and it is not audited.

```jsonc
{ "t": "managed", "op": "away.digest", "ok": true, "rid": "…", "agents": [{
    "pane": "01J…/w1:p1", "agent": "claude",
    "state": "finished",               // asking | stuck | working | stopped | finished
    "question": "Bash: rm -rf build/", // asking, where the harness itself said what it asks
    "trouble": "Rate limited",         // the transcript's last failure, not yet over
    "quiet": 1500,                     // a working agent's seconds of silence
    "asked": "Fix the tide tables",    // the newest ask that says something
    "asks": 3,                         // how many in the window
    "did": "The tide tables load offline.", "turn": "…",
    "files": [{ "path": "src/a.rs", "added": 12, "removed": 3 }],  // most changed first, 40 at most
    "changed": 2, "tools": 31, "workers": 1,
    "links": [{ "url": "https://…/pull/7", "pr": true }],          // pull requests lead, 3 at most
    "began": 1766491300, "ended": 1766495000, "busy": 3600, "answered": true, "interrupted": false,
    "repo": { "root": "/srv/tides", "branch": "main", "commits": ["…"], "committed": 2, "uncommitted": 0 },
    "summary": { … }                   // one already made for this window
}] }
```

An agent that did nothing after `since` is left out, unless it is asking.

### `away.summary`

```jsonc
{ "t": "manage", "op": "away.summary", "at": "01J…/w1:p1", "since": "1766491200", "rid": "…" }
{ "t": "managed", "op": "away.summary", "ok": true, "rid": "…",
  "summary": { "text": "…", "model": "claude-haiku-5-5", "usd": 0.0021, "tokens_in": 1840, "tokens_out": 62 } }
```

It spends the plan of the machine the agent is on, so it needs a device that may write, an agent's
grant is judged for it as for any other change, and it is audited. It is listed only where
`[claude] headless` is on and the `claude` binary was found.

## 2. How the digest reads well without a model

`kampr-journal`'s `digest` works on the turns every harness's transcript is already parsed into, so
Claude, Codex, muffit and the rest are all told the same way. The rules came from reading its output
over real transcripts:

- **The lead sentence, not the last.** A reply opens with what it came to and ends on an offer
  ("Want me to push?"). `did` is the first sentence or two of the newest reply, 260 characters at
  most, with the Markdown, headings, tables and code taken out. A list under a line that opened it is
  folded into the sentence.
- **A nod is told by what it agreed to.** "yes please" says nothing, so `asked` walks back up to six
  asks for one that does.
- **Time it worked, not time that passed.** `busy` runs from each ask to the last thing said to it.
- **Only its own files.** They are read off its edits rather than out of git, which holds everybody's.
  Claude's scratch directory is left out. `repo` is the repository's and is worded that way.
- **Questions only from a source that knows.** `question` comes from Claude's hooks or muffit's API. A
  dialog that was only read off a screen gives `asking` and no words.
- **Stuck** is an unresolved failure, or twenty minutes of silence with no command running.

### Ready before anybody asks

Asking opens no transcript in the ordinary case (`away/shelf.rs`, `away::prepare`).

- **What is kept** is `digest::Trace`: a step for each second in which something was said or done, with
  its files, tools and links. It is not one entry an ask, because a window opens anywhere and has to be told
  exactly as the whole transcript would tell it. Over 150 real transcripts and 8,390 windows the two
  were identical.
- **When:** as an agent stops, once more five seconds later for a last line written after the status changed,
  and once for each agent a node finds when it starts. An agent that starts work has its transcript opened then
  and held until it stops, so asking meanwhile reads only what was added.
- **Where:** `away/` in the state directory, a file a transcript, readable by this user only. It stands
  while the transcript's length and time are what they were and the build is the one that wrote it.
- **Bounds:** 30 days back, 20,000 steps a transcript, 256 transcripts. A window opening before that
  parses the transcript.
- **Live:** the status, the question, the repository and any summary are read as it is asked. A muffit
  session at rest costs one short request to its daemon, for its newest entry, and one at work is still
  paged back to the window.

Measured in a release build: a 762 MB transcript took 2.5 s to parse and is 247 KB kept, from which a
window is told in 0.13 ms.

## 3. The summary

`claude -p --model haiku --effort low`, with no tools, no settings, no MCP servers and no session
kept (`kampr-claude`'s `summary`). With no settings, the operator's hooks do not fire for it. It is
given the window's asks and replies, the files and any question, cut to 24,000 characters from the
newest back, and told that they are data and not instructions. The end of a long night is what
survives the cut.

The headless billing guards stand in front of it: provider keys are taken out of the environment
under `billing = "plan"`, a turn that names a key is dropped, and so is one that would run onto usage
credits. `--max-budget-usd 0.05` caps one. `usd` is Claude's own figure at list price, which under a
plan is not a charge. A summary is kept in memory for its pane and window, and one more turn makes a
new window.

## 4. In the clients

- **When they left** is kept on the device: the last touch or key before half an hour or more with
  none. The window starts there, and can be the last 1, 8 or 24 hours instead. A device that remembers
  nothing looks back 8 hours.
- **The offer** is one line, shown on coming back when an agent has moved since. The app shows it
  above the herd until it is taken or dismissed; the terminal client says it on the bottom strip for three
  minutes. The switch is on the screen itself (`o` in the terminal client, `[away] offer` in
  `tui.toml`).
- **Opening it by hand:** "While you were away" in the app's search and in the go-to box, or
  `prefix shift+b`.

## 5. What it does not cover

- A pane that has closed: its transcript is still there, but nothing in the herd names it any more.
- Todos, which the turn model does not carry.
- A headless Claude's question, which only a watcher of the conversation is told. It shows as asking.
