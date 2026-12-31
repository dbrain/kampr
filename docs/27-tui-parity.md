# kampr-tui parity with the wire

The terminal client (`crates/kampr-tui`) against everything the wire carries, generated from
`kampr-core/src/wire.rs`, `kampr-core/tests/fixtures/wire-shapes.txt` and the node's manage ops
(2026-11-27). "Web" is the Compose client; "TUI before" is this crate before this pass. Decoding is
`kampr-client/src/convo.rs`; drawing is `kampr-tui/src/convo/declared.rs` (rows above the reply
box), `convo/sheet.rs` (session and tasks sheets), `headless.rs`, `resume.rs`, `program.rs`.
Tests: `kampr-tui/tests/conversation/{declared,headless,programs,reading,workers}.rs`, `tests/it/pointer.rs`.

## Server frames

| Frame / field | Web | TUI before | TUI now |
|---|---|---|---|
| `hello`, `role`, `herd`, `herd.patch`, `styles`, `grid.*`, `scrollback`, `find`, `error`, `pong` | yes | yes | unchanged |
| pane `modes` (docs/26) | wheel, click | wheel | wheel and click: an armed pane hears a click only under an SGR mouse mode, or with no modes reported. muffit is named by the `cmd` stem when herdr gives no `agent` (#699) |
| pane `program_error`, `program_msg` (docs/24) | Failed mark | no | `✗` on the sidebar row; "✗ failed: msg" after the pane's name in its title |
| pane `program_progress` | hairline | no | `NN%` after the name, row and title |
| pane `program[]` | Programs, in the pane actions | no | "N programs" after the name; the pane menu's `programs` (`g`) lists them under their parents |
| `convo`, `convo.turn` (with `sub`), `convo.find`, `convo.facets`, `claude.hooks` | yes | yes | unchanged |
| `convo.composer` `text`, `clear` | yes | yes | unchanged |
| `convo.composer` `caret`, `keys` | mirror box | no | not built: the TUI's box is its own, never mirrored |
| `convo.heard` | ack a send | decoded, unused | drops this client's matching queued send |
| `pending` (every field, `kind`, `fields`) | card; a form's `1` opens its fields | strip; a form's `1` fills its fields in the box one at a time | both send `reply.form.values`; a form's fields are its context line. See [asks](#asks-and-the-node) |
| `pasted` | yes | no | a picture in a conversation is handed over with `typed: false` and stands in the reply box as a label until the reply goes; a refusal takes the label out and says why. The terminal view still sends typed pastes |
| `clipboard` (docs/34) | written to the device, or offered as one tap | no | `OSC 52` to the terminal it runs in, "copied from devbox"; `clipboard = false` in `tui.toml` turns it off |
| `fleet.book` | Saved and recent commands | no | listed under the runs on the fleet board |
| `convo.abilities` | gates pieces | no | gates every piece below |
| `convo.live` | live turn | no | the last turn of the transcript, `still writing`; empty withdraws it |
| `think` blocks, `convo.thought` | thinking row, its words when opened | no | `thought ~N` row, opened by a click or `enter` while reading; asked for again at each `convo.abilities`, and at each `fresh` page of a launched conversation |
| `convo.sub.live` | live turn of the open launched conversation | no | the same, drawn as that transcript's last turn |
| `convo.tasks`, `convo.task` | activity bar, task sheet | no | `◐ N running` row; tasks sheet, output via `convo.follow`, asked again at each `convo.abilities`; an error answering it is said in the sheet, as on the web |
| `convo.state` | gates stop and queue | no | same gates |
| `convo.trouble` | banner | no | `⚠` row with retry and hold; `null` clears |
| `convo.session`, `.limits`, `.context` | facts line, session sheet | no | `≡` facts row where `account`/`billing`/`limits`/`context` is declared; the session sheet |
| `convo.controls`, `convo.actions` | session sheet | no | session sheet, the `confirm` sentence first |
| `convo.suggested` | chips | no | `tab` row for the current `/` or `@` word |
| `convo.acted` | sheet line | no | sheet line and status note |
| `convo.said` | ack a send to a worker | no | a refusal says why and puts the words back in that worker's box; a taken message waits as `queued` at the foot of the worker's transcript until a user turn there holds it |
| `convo.input` | says where a send stands, and gives its words back | no | gives a withdrawn or refused send's words back; says why one was kept, or why a terminal's Enter was refused |
| `approvals` (docs/28) | approval cards | no | pending ones not past `expires_at` head the herd board (`prefix H`): grant, summary, node name, directory |

## Client verbs

| Verb | Web | TUI before | TUI now |
|---|---|---|---|
| `watch`, `unwatch`, `find`, `done.read`, `resync`, `ping`, `paste` | yes | yes | unchanged; a file goes up as `paste.open` and chunks where the node takes them, as it does from the web client |
| `input` | text | text then `\r` | to a source declaring `queuenext`, `sendnow` or `unqueue`: one `input` with a minted `id`, `when: next` while a turn runs, `now` for send-now; otherwise text then `\r`, the `\r` under a minted `id` where the pane has a terminal |
| `input.unqueue` | no | no | `alt+u`: the newest send the harness has not heard, its words back in the box once `convo.input` says it is withdrawn |
| `answer`, `answer.submit` | yes, `reply` allow/deny only | yes, no `reply` | unchanged (the node maps 1/2/3 itself) |
| `convo.load`, `convo.sub`, `convo.find` | yes | yes | `convo.sub` also from the tasks sheet |
| `convo.steer` | interrupt only | no | `alt+k` interrupt; every other declared steer from the session sheet (`rename`, `aside` ask for words); `stoptask` from the tasks sheet |
| `convo.set`, `convo.act` | yes | no | session sheet |
| `convo.follow` | yes | no | tasks sheet; `↑`/`↓` and `pgup`/`pgdn` scroll the output |
| `convo.whole` | yes | no | the patch of an edit when its row is opened, a part at a time while it stays open; `show more` under any other block that was cut |
| `convo.think` | yes | no | a thought opened or shut; leaving a launched conversation shuts its live one |
| `convo.say` | yes | no | the reply box while a launched conversation is open, under `workers`; see [workers](#talking-to-a-worker) |
| `convo.suggest` | yes | no | as the box changes: `/` with `slash`, `@` with `mention` |
| `approve` | allow, always, deny | no | on an approval on the herd board, `1` allow, `2` always, `3` deny, the digits a permission question answers with; a full device only, a read-only one sees them unanswerable |

## Manage ops

| Op | Web | TUI before | TUI now |
|---|---|---|---|
| structure (`close` is also what ends a native or muffit session), `focus`, `pane.*`, `layout.*`, `session.*`, `native.create/desk/forget`, `docker.*`, `fleet.run`, `claude.hooks.*` | yes | yes | unchanged |
| `claude.resumable`, `claude.create`, `claude.resume` | New sheet | no | host menu `c` on a node with `claude` |
| `claude.to_terminal`, `claude.end`, `claude.from_terminal` | pane actions; `busy` then confirm then `interrupt` | no | pane menu (right-click: `t`, `e`, `h`; the manage menu without keys), same `busy` flow; a made pane is opened on its ack |
| `native.resumable`, `native.resume`, `native.resume.dismiss` | Resume after reboot group | no | asked of each serving node with `native`, once per socket and again when it rejoins or its `resumes` mark moves; a command as it would run, a shell by name, workspace, directory and age; listed under the node on the herd screen (the first three) and in its host menu (`enter` resume, `R` twice all, `x` dismiss, `X` twice all, `r` fold); folded per device |
| `muffit.create` | New sheet | no | host menu `u` and the New menu, on a node with `muffit`; a made pane is opened on its ack |
| `native.create` with nothing filled in | `+` beside a machine | no | `+` beside a machine or `n` on it in the navigator; `…` or `N` lists everything that machine makes. What a create makes is opened on its ack |
| `worktree.list`, `worktree.remove`, `pane.clear`, `native.move`, `native.swap` | New sheet, pane actions (no swap) | no | the New menu's `worktree`, then `list`, with the commits and ignored files a removal would take and a worktree whose directory is gone; a removal under way stays on the notice line; the rest are rows of the pane and New menus. Each only where the node's `ops` names it |
| `herd.order` | Move up / Move down in a machine's menu | no | `shift+k` / `shift+j` on a machine in the navigator, offered under `herd.order`; the selection follows it. Both clients sort the machines the same way |
| `pane.tags` | pane actions | no | pane menu `#` (right-click a pane) where the node's `ops` names it: the prompt names its tags, words split by spaces replace them, nothing typed takes them off; `#tag` beside the pane in the sidebar |
| `search.convos`, `search.files` (docs/30 §5) | Ctrl+K → Everywhere | no | `ctrl+f` in the go-to box, or `search_everywhere = true` in `tui.toml`: conversations, files and output on every node naming the op, counted by kind under the list. A turn opens its conversation with the transcript search standing on it, paging back to it; a past one is read-only; a file opens at its line |
| `history.list`, `history.search` (docs/30 §1, §3) | `is:ended`, In output | no | `is:ended` in force asks `history.list` of each node naming it and lists what the filter admits under the live list, newest first. The go-to box asks `history.search` of each node naming it once a query of 3 or more characters has held still for 300 ms, lists the lines under the name matches, drops answers to a query since replaced and says when a node stopped early; `output_search = false` in `tui.toml` turns it off. A hit opens its pane with the in-pane find started; an ended hit or entry opens read-only, and typing into it is refused here |
| `away.digest`, `away.summary` ([docs/35](./35-while-away.md)) | What happened | no | `prefix shift+b` (`away`), the line at the foot of the sidebar, or "What happened" in the go-to box: approvals and questions first, answered there by the key each names, then every agent that moved since this device was last touched, with `enter` to open one and a summary only when asked for. The last answer is kept in `away.json` and drawn at once |
| `herd.visit`, `visits`, `rests`, `created_unix` ([docs/36](./36-sections.md)) | Sessions | no | the sidebar's `sessions` list, sent on opening a session, on leaving it and on detaching; kept in `tui.toml` where the hub keeps none. `o` in the navigator, or a click, switches to `machines` |
| `mcp.install` | Agents screen | no | host menu `i` "Install Kampr MCP into Claude", full devices only; says installed, already installed or the refusal |
| `fleet.stop/forget/save/drop` | board and run sheet | no | fleet board: `x` stops a live run (after asking), forgets a finished one or drops a remembered command; `s` keeps one, by `entry` where the book has it; `enter` or a click runs one again on every reachable node, after asking; `n` runs a new one |
| `auto.*` ([docs/38](./38-automations.md)) | Automations | no | `prefix ctrl+w`, and "Automate" where a thing's own keys are, see below; full devices only, but for `auto.list` |
| `herd.tags` | a machine's menu | no | host menu `t`, or `t` on a machine in settings, under the hub's `herd.tags`: words split by spaces replace them, nothing typed clears them |

## Settings

`prefix s` (`settings`) opens one panel over the panes, its sections on `1`–`6`, `h`/`l` or a click. `j`/`k`
pick a row, the line at the foot names what its keys do, `enter` does it where there is only one, `r` asks the
node again. What takes access away, or gives an agent or a device all of it, is asked about first and done on
`y`. The code is `src/admin/`, over `kampr-client/src/admin.rs`; tests are `tests/it/admin.rs`.

| Section | Web | TUI |
|---|---|---|
| This node | Setup | address, build, herdr, an update and the command for it, plain HTTP and what a certificate turns on; `x` signs this device out and forgets a saved herd |
| Devices | Devices | live, expired and revoked, this one marked; `o` full or read-only (the web has no role change), `n` renew, `x` revoke |
| Agents | Agents | asks (`a` allow, `A` always, `d` deny), each grant's mode (`f` new places, `e` every time, `v` look only, `w` everything), `x` revoke; its rules, `x` removes one; its last five acts, `m` for fifty |
| Pair | Setup | `prefix shift+a` opens it with a full code; `f` full, `o` read-only, `y` copies the code, `c` the command, `v` the QR alone for a small window. The QR carries the unlock link behind a gate |
| Machines | Setup lists them | every machine with its build, update and tags, `x` revokes a peer, `i` a join command on a hub (the web has neither) |
| Alerts | Notifications | mute or snooze every agent or one. The rules are this device's, and its toasts keep to them. Where `caps.notices` is true a toast is raised only for what the node sends under `notices.watch` ([docs/16](./16-notifications.md)): the blocked and finished sets, adoptions, approvals and rules, those with something to answer naming the key of the screen that answers it, since a toast here has no buttons. An older node sends none, and the herd's own changes are toasted. The code is `src/alert/rules.rs`; tests are `tests/it/rule_toasts.rs` |

A read-only device sees its node, the machines and its own alerts, and is told the rest needs a full one.

Not here, because they are a phone's or a browser's: push subscriptions, passkeys, installing to a home
screen, and the check for destructive commands, which guards a thumb on glass (`guard/Destructive.kt`).

## On this desk

| Web | TUI |
|---|---|
| theme and light/dark in Settings | `prefix t` (`theme`): the app's four themes, dark and light, and `terminal`, the emulator's own sixteen colours. Moving shows one, `enter` or a second click keeps it, `esc` puts back what was there. `s` gives a pane's own sixteen slots the theme's skin (`KAMPR_TUI_SKIN=1` does it for one run). Kept as `theme` and `skin` in `tui.toml` |
| the arrangement kept per device, one of them | the mosaic a herd was left with, its panes, arrangement and sizes, is back on the next open, and `prefix shift+l` (`layouts`) keeps any number by name: `s` save, `enter` open, `r` rename, `x` twice delete. Kept under `[mosaic]` and `[layouts]` by the herd's origin; there is no op for either, and nothing is shared with the web |
| Command deck "Needs you", and stepping through machines | `prefix a` (`needs-you`), and the first row of an empty go-to box, so `alt+g` `enter`: blocked panes newest first, then finished ones not yet read, around the end, never the pane in hand. `prefix shift+k` / `shift+j` (`previous-machine` / `next-machine`) open a machine at the pane last looked at there |
| Pull requests (docs/37) | `prefix ctrl+p` (`pull-requests`), or its name in the go-to box, only where `caps["prs.list"]` is true. `↑`/`↓` move, `enter` or a second click opens one in the browser and marks it seen, or folds a heading, `g` goes to the session with its branch checked out, or to one chosen of several, `s` sets how much its repository or organisation may say, `r` asks GitHub again. With no `gh` logged in anywhere, or an organisation behind SSO, it says what to run and where. "What you have set", at the foot, changes one whose rows are hidden. The last answer is kept by herd in `pulls.json` beside `tui.toml`. A read-only device lists and opens, and sends neither `prs.seen` nor `prs.notify` |
| Automations (docs/38) | `prefix ctrl+w` (`automations`), or its name in the go-to box, only where `caps["autos"]` is true. What waits comes first (`enter` run, `x` not now), then what is coming up by itself and why it has not gone (`enter` run now, `x` drop it), then the rules as sentences (`enter` edit, `space` on or off, `x` twice delete, a built-in one only switched or narrowed), then the log, where `enter` goes to the session or opens the page. `n` new, from nothing or from one of the hub's `starters`, which are on the page itself until there is a rule of one's own; one with no machine or agent yet is not kept until one is chosen. `p` pause all, `r` ask again; it is asked again every 20 s while open. In a rule `↑`/`↓` move, `enter` adds or changes a row, `x` removes it, `ctrl+t` tries it on what happened lately, `ctrl+s` saves. How long it waits for quiet and how many go at once are rows of their own. Everything offered there is what `auto.list` announces; a command is split into words here and shown split, and no shell reads it. "Automate" about one thing is `a` on a pull request, in a session's menu and in a host's menu, and `A` in a container's panel: the rules it can start (`enter` edit, `g` run now), a new one narrowed to it, and for a pull request a prompt to an open agent now or once it has new commits. A read-only device sees the list and the log. How many wait is at the foot of the sidebar where `caps.notices` is true too, asked for once a connection and again whenever a rule says something; a click opens the page |
| filters and focus | both kept, see below |

A pane that closed leaves the mosaic; one whose machine is offline keeps its box, which says so. A saved
layout keeps all its panes whatever closed, lists how many are gone, and names them when it is opened.
A pane outside the mosaic that is gone to is shown in its own tab, and the mosaic is there again from any of its
panes. A mosaic holds four panes at most.

## Ports

docs/31, over `POST /api/forward` (`kampr-client/src/forward.rs`, `src/app/ports.rs`).

| Web | TUI |
|---|---|
| a chip on the pane | `:5173` after the pane's name on the top row, clicked; `open :5173` in the pane's menu |
| Ports in a machine's menu | `prefix i` (`ports`), this pane's first; `p` in a host's menu. `enter` opens one, or copies an address |
| printed localhost and LAN links | the same, in a pane (`prefix o`) and in a conversation |

A port on the machine this client runs on is opened as `http://localhost:<port>/`, with no forward. Over ssh, or
with nothing to open a browser with, any link goes to the clipboard instead.

## Files, git and diffs

`crates/kampr-tui/src/files/` over `/api/attachment/{node}/_/{id}` and `/api/upload/{node}/_`, for a device that may
type, as the web has it. It stands where the panes do; `diff/` and `syntax/` are its viewers, on their own.

| Web | TUI |
|---|---|
| Files on a pane or a machine | `prefix f` (`files`), the pane menu's `b`, a host menu's `b`; a path in a conversation, clicked or by `enter` while reading, opens the file at its line |
| Changes | `prefix d` (`changes`), the pane menu's `v`, `c` in a folder |
| folder: git marks, sizes, times, hidden, parent, home | the same, with `s` for largest or newest first; `/` filters as it is typed and lists the names below |
| text a slice at a time, encodings, find, wrap | the same, with `:` to a line or a path; `d` past 32 MB |
| rendered Markdown, CSV table, laid-out JSON | `t` |
| pictures | where the terminal draws them; else `d` saves it |
| an archive's list | the same |
| save, a folder as zip, send | `d` into the downloads directory, numbered past a name already there; `u`, or a file dropped on the terminal, sends |
| repository, staged and not, log, commit | the same; a section's heading or `a` reads all its files in one scroll |
| unified and side by side | `s`, side by side by default from 90 columns, kept as `files.diff` in `tui.toml`; the words that changed are marked, `n`/`p` hunk, `]`/`[` file, `z`/`Z` fold |
| video and audio played, picture zoom | no: `d` saves the file |

The node refuses a diff of a file that is gone, so the TUI draws one from `show` at `HEAD`.

### Git writes and reviews (docs/33)

Each is offered only where the node's `ops` names it, and only one runs at a time: its answer is waited for, then the
place on screen and the ones under it are read again. `files/git.rs` sends them, `diff/partial.rs` makes the patch of a
part, `review.rs` holds the comments and writes the message.

| On | Keys |
|---|---|
| what has changed | `s` stage, `u` unstage, `x` discard, for a file or all under a heading; `c` commit, `b` branches, `P` push, `p` pull, `F` fetch, `O` a pull request or the one that is open |
| a diff | `S`, `U`, `X` the same for the hunk the page is at, the file from its heading, or the lines picked; the footer says which. `e` more lines around each change, then whole files; `W` ignores whitespace, and no part of a file can be staged while it does; `t` ticks a file as read until it changes |
| what is committed | a commit, or `B` everything the branch has since its base as one diff, where the summary names a `base`. Read, ticked and commented on as the changes are, into the same review; nothing in it is staged |
| lines | a click or `v` picks one, a drag or `v` again a range, within one hunk; `h`/`l` one side of a page side by side; `esc` lets go |
| a review | `m` on lines writes a comment, drawn under them; `M` lists them: `s` sends, `a` picks the agent, `m` a note on it all, `enter` goes to the lines, `e` and `x` edit and delete |
| its pull request (docs/37 §8) | a row over the changes, and `R`, where the summary names a `repo` and `caps["prs.one"]` is true: failing checks with their notes, unresolved threads and reviews, what is resolved folded. `space` or a click picks, `enter` goes to the lines, the review or the check, `m` adds a word, `a` picks the agent; `s` shows the whole message and only `enter` there sends it. `O` opens it on GitHub |
| a box | `enter` is done, `alt+enter` (or `ctrl+j`) a new line, `alt+a` amends, `alt+d` a draft |

- A discard asks first. From "all changes" only staging is offered for part of a file: `a` goes to what is staged or
  not, where the patch is against the side it is applied to.
- A file that is not all UTF-8 goes whole, since its bytes did not survive being read as text.
- Comments, the note and ticks are in `reviews.json` beside `tui.toml`, by node, root and branch. A comment follows its
  lines by what they say, and is marked as moved.
- The pull request is asked for as the changes open, after a push and every minute while they or its page are up; `r` asks past what the hub
  holds. What is picked is kept until the browser closes. Characters nobody can see are dropped from everything GitHub gives before it is drawn or sent.
  `files/pull.rs`, `pull_page.rs` and `pull_message.rs`; tests are `tests/it/branch_pull.rs`.
- An agent that is asking something is sent nothing, because the first line of the review would answer it.

## Asks and the node

`pending.kind` says what answering means (`permission`, `question`, `plan`, `form`) and a form
carries `fields`. A key press is the node's to read against the ask it holds: a headless Claude
pane takes it as `Command::Press` (a question's key chooses or ticks, its last option takes words,
a plan's last option revises with the words) and `answer.submit` as `Command::Submit`; a hooked Claude
and muffit read keys the same way. Only a form needs a `reply`: its `1` is sent with
`reply.form.values`. The TUI fills the fields in the box, one per Enter, typed as each field says
(`integer`, `number`, `boolean` as y/n, a `choices` field one of them; an empty optional field is
left out). A hooked form has no `fields` and stays the terminal's (docs/12).

| Ask | Headless Claude | Hooked Claude | muffit |
|---|---|---|---|
| question: option, ticks + submit, words | yes | yes | option and words; no multi |
| plan: approve, revise with words | yes | yes | none asked |
| form with values | yes | at the terminal | none asked |

## Talking to a worker

Where `convo.abilities.input` declares `workers`, opening a launched conversation (`prefix shift+o`, or
`enter` on it in the tasks sheet) makes the reply box that worker's: its name is the box's hint and
stands before the draft. Each worker and the pane keep their own draft. While one is open nothing
typed or pasted reaches the pane: the pending question's keys, `alt+n`, `alt+u`, `tab` and the terminal's
keys are off, and a picture is refused. A question's chips can still be clicked, and the box is the
pane's until that answer is sent. A worker the tasks list as ended, or do not list, has finished: the box
says so, `enter` sends nothing and the words stay.

A sent message is drawn as `queued` until a user turn recorded after it holds it, alone or with others.
On a dropped socket the messages `convo.said` had accepted keep waiting, the rest go back to their box,
and the same words go out again under the same id. A new socket asks for the open worker again.
Without `workers` the box stays the pane's with a launched conversation open.

## Reading a conversation

A transcript is laid out as the web client's is (`convo/parts.rs`, `lay.rs`): what was asked, then the whole
reply to it with its steps and calls counted; a call by its verb with its lines and `+N −M`; three or more
calls in a row as one line that still says what failed. Each folds, with its default the web's: calls, runs,
thoughts and compaction summaries shut, the rest open. The header of whatever fills the view is pinned to
the first row. A search opens what holds its words and lights them.

Everything that opens is a click, or a stop for the reading keys: `alt+r` or `prefix [`.

| Reading key | Does |
|---|---|
| `j`/`k`, `tab`, arrows · `ctrl+d`/`u`, `pgup`/`pgdn` · `g`/`G` | the next stop · by page · either end |
| `enter`, `space`, `o` | fold or open it; open a link, a file or a picture; play a recording; copy a code block |
| `y` · `Y` | copy what is there, as it was written · the question with all that was said to it |
| `z` · `w` · `h`/`l` | fold every message · wrap long code lines or not · move unwrapped code sideways |
| `i` · `s` · `/` | the pictures, one at a time · save an attachment or a file · search |
| `p` · `<`/`>` · `x` | pause · seek 5 s · stop the recording |

Out of that mode: `prefix shift+y` copies the last reply, `ctrl+y` the exchange, `shift+z` folds, `\`
wraps, `shift+i` pictures, `shift+u` usage, `;` `.` pause and stop, `<` `>` seek 15 s. While stepping a search, `l`
lists the hits.

Links open in the desktop's browser, `http` and `https` only. A path is fetched from the pane's machine under
the pane's directory, up to 8 MiB, and only for a device that may write: a recording is played, a picture shown,
anything else saved to the downloads directory.

**Sound** (`sound.rs`) is played by the first of `mpv`, `ffplay`, `afplay`, `pw-play` and `paplay` there is; only
the first two seek. The player is given a private file whose bytes begin as a recording's do, with playlists,
scripts and network off. Over ssh, with no player, or for bytes that are no recording, the attachment is saved
instead and the note says why.

In the reply box a new line (`alt+enter`) goes on with a list, a task list or a quote, and an empty item ends it.

## Keys

The prefix, the prefix keymap, navigate mode, `alt+g` (`direct-go-to`) and `alt+v` (`direct-toggle-view`)
move in `[keys]` of `tui.toml`; the rest of the table below is fixed. `prefix :`, or `>` in the go-to box,
lists commands by their `[keys]` names with their keys and runs them, as the web's palette does. Help,
footers and hints name the keys bound, and a hint names none for an action on none. What `[keys]` gets wrong
is said in the startup note and ignored. So is any other value that cannot be read, and it alone is lost.
Only the running TUI writes `tui.toml`, when it remembers something, and only the fields that moved, so two
open at once keep each other's: whole, through a symlink, and leaving
`[keys]`, `[toast]`, comments, tables not its own and whatever it could not read as they are. A file that is
not TOML is said at startup and not written that run.

In a conversation view. Each is answered only where its gate holds; otherwise the key is the box's.

| Key | Does | Gate |
|---|---|---|
| `alt+g` | the switcher, in any view (the web's `ctrl+k`); `KAMPR_TUI_GOTO` moves it | |
| `ctrl+v`, or dropped files | holds each picture in the box for the next reply; backspace takes one out | the source takes `images` or `files`, or declares no input |
| `alt+r` | read by key, see [reading](#reading-a-conversation) | |
| `alt+v` | terminal ⇄ conversation, also a click on the top row; the pane's own key elsewhere | a terminal with an adapter |
| `enter` | send; queues behind a running turn; to the worker on screen | queues under `queuenext`; the worker under `workers` |
| `alt+n` | send now | a turn runs and `sendnow` |
| `alt+u` | take back the newest unheard send | `unqueue` |
| `alt+k` | stop the turn | a turn runs and `interrupt` |
| `alt+s` | session sheet: facts, controls, actions, steers | any of those declared |
| `alt+t` | tasks sheet; `enter` opens output or a subagent, `x` stops one | tasks listed; `x` needs `stoptask` |
| `tab` | take the first suggestion | suggestions for the current `/` or `@` word |

The session sheet's `/` narrows what it lists.

In a sheet: `↑`/`↓` move, `enter` changes or runs, `esc` backs out or closes, `y`/`n` answer a
confirm sentence. Host menu (navigate mode `.`): `c` Claude without a terminal (directory,
`enter`, then a first prompt and `enter`, or `↓` to a stored conversation and `enter`), `↑`/`↓`
over the records to resume (three at a time, the picked one's command in full under them), `enter`
resume, `R` twice resume all, `x` dismiss, `X` twice dismiss all, `r` fold the list, which this device remembers.

Filters (docs/30 §2) are typed in the go-to box. A query made only of terms lists what they pick out
under its offers: `Focus on …`, held until cleared, across restarts too, and for terms that only hide, `Always hide …` or
`Stop always hiding …`, kept as `filters` in `tui.toml`. Any other query lists what a filter hides too,
marked `hidden`. While anything is in force, one line above the sidebar has a chip per term, standing
ones dimmed, each with a `×` a click takes off, and `clear` for the focus. `prefix u` (`clear-focus`,
also `u` in navigate mode) clears the focus; `f` in navigate mode (`focus-machine`) or in a host menu
focuses on that machine.

A key never runs a row that is out of sight. In a menu, a host menu or the go-to box taller than the
screen, a letter or digit whose row is scrolled away brings it into view and marks it, and the same key
again runs it. No key runs a row before the menu has been drawn. A question's options take a second
line where they do not fit on one, and a key answers only an option, a submit or a hooks choice that
is on screen.
