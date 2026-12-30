# Kampr for agents: an MCP server

**Status: built.** Phase 1 (the tools), phase 2 (modes and approvals), phase 3 (the Agents
screen and installing from the app) and phase 4 (copying files). A fifth, `kampr_agent`, was dropped (§"Phases").

Agents reach other machines over `ssh host 'cmd'` today. Each call is cheap enough. What it costs
is everything around the call:

- `nohup` and polling for anything long
- output that is gone when the connection drops
- re-running a command just to see its output again
- no signal for "finished" or "it is asking something"
- none of it visible to the operator

Kampr already has the other half of this. A native session survives a dropped connection
(docs/17). A fleet run knows from the kernel when its job is waiting on input, and what shape the
question has (docs/13). Agent status gives a real `done` (docs/14). History is kept on the node and
searchable with `find` (docs/04). `kampr-client` speaks the wire protocol headlessly. An MCP server
puts those behind a handful of tools, and every session an agent starts also shows up in the herd
on the phone.

## Goals

1. **An agent runs things on any node in the mesh without ssh.** It can start something, wait for
   it, read the output, grep the history and answer a prompt.
2. **The operator chooses how much the agent may do, anywhere from yolo to strict.** The same grant
   can be widened or narrowed later without restarting anything.
3. **Approvals arrive as Kampr notifications and cards, not files.** That covers what an agent asks
   to do and the setup and linking of the agent itself. Nobody edits a config file to say yes.
4. **Every agent action is visible and attributable.** You can see which agent did it, on which
   node, and when, and you can stop it from the phone.

## Shape

`kampr mcp` is a new CLI subcommand: a stdio MCP server built on `kampr-client`. It dials **the
hub**, by the same resolution `kampr` already uses (`kampr-client/src/resolve.rs`): the hub's herd
contains every peer's, and a peer never forwards a client's request to another peer. On a machine
with no hub it falls back to the local node, which reaches only its own panes.

```
Claude Code ──stdio── kampr mcp ──ws── hub ──mesh── node .208
                                        │
                                        └── grant, approval card, audit
```

**The policy is enforced on the hub, never in `kampr mcp`.** User auth lives only on the hub: the
hub is a full-rights client of each peer (ADR 0007), so a peer never learns which device asked and
cannot enforce anything per grant. `kampr mcp` carries a token, and the hub decides what that token
may do.

**What a grant is worth.** An agent that runs as the node's Unix user can already do everything that
user can: `kampr` mints itself a `full` device from the node's state directory, and the hub
profile's token is in the same user's config. So a grant is never containment, and nothing here
pretends otherwise. It is the same deal as Claude Code's own permissions on the local machine:
guard rails for an agent that is cooperating, with the operator and the agent settling the task in
conversation. What a grant does add is attribution, visibility in the herd and a revoke from the
phone. Containing an agent that is not cooperating takes a different Unix user or a different
machine.

## Tools

The output an agent gets back is capped (a tail, a count of hits), because its context is
expensive. The full history stays on the node, where `kampr_grep` and `kampr_output` can reach it.

| Tool | Does | Built on |
|---|---|---|
| `kampr_nodes` | Machines in the herd, and whether each can be reached | herd listing |
| `kampr_run` | Start a command on a node in a cwd, with optional `tags`, and wait (30 s by default, 600 at most) for it to finish or ask something. Returns state, exit code and a tail. `shell: true` runs it in a new shell that stays open; `in` types it into such a shell (§"Shells") | `fleet.run`, `input` |
| `kampr_wait` | Wait on a session until it exits or is waiting; one already in history answers at once | pane state, then `history.list` |
| `kampr_output` | The last lines of a session, scrollback included, live or in history | `watch` with scrollback |
| `kampr_grep` | Search one session's output, or every session the agent started, live and in history | `find` |
| `kampr_send` | Type into a session, Enter after it unless told not to | `input` |
| `kampr_ls` | The agent's sessions and their states: the live ones, and its 20 newest in history, with when they ended | herd listing, `history.list {grant}` |
| `kampr_copy` | Copy a file or a directory between machines: `from` and `to`, either as `machine:path` (§"Copying files") | `file.copy`, `/api/copy` |
| `kampr_stop` | Stop if running, then forget (into the history, docs/30), one of its sessions; one already in history is left there | `fleet.stop` / `fleet.forget` |

**An agent's session is a fleet run carrying its grant** (`fleet.grant`, docs/04). A fleet run
already had what an agent needs: the kernel's waiting check with the question's shape (docs/13), a
shell that is never interactive, so the termios bits are honest, and a finished run that stays in
the herd `[history] linger_secs` (120) after it exits, so a `kampr_run` still waiting reads its end,
and is then archived on disk with its output, still greppable under the same pane id (docs/30). Moving the ladder into
every native session, as this doc first planned, would have bought nothing for the agent.

What the grant changes is where it is listed. A client files an agent's run in the machine's
background area under one folded row per agent, **<grant> · <session label>** (the label of the
socket that started it, `FleetEntry.label`), with how many of its runs are still going; never on
the Fleet board and never on the desk. Clicking a run opens its terminal. A live one is sized to
the view like any session and a person can type into it and take it over; a finished one is read
as it ended. The node sizes a live agent run by `pane.size` as it sizes a native session, and a
release gives back the size it started at; a board's run keeps its geometry. The tool descriptions
and the server's instructions ask the agent to batch related steps into one command
(`cd x && make && ./test`), so the folded row holds few runs.

### Shells

A one-off is the default, and most of what an agent runs needs nothing more. When later commands
need what earlier ones left (a directory, an activated venv, exported variables), `kampr_run` with
`shell: true` starts a **shell**: a fleet run whose job is `bash --noprofile --norc --noediting -i`,
left at its prompt, and types the command into it. Later calls pass its session as `in`, and each
is typed at the prompt in turn. `cwd` and `tags` belong to the shell and are refused with `in`.

**How the node knows a command finished.** The shell's `PROMPT_COMMAND` prints `OSC 133 ; D ;
$?` before every prompt. No terminal draws it, so the operator watching sees an ordinary prompt,
and the fleet ladder reads it from the run's log as it reads everything else: `fleet.shell.prompts`
counts the prompts and `exit_code` is the latest status (docs/04). A command is done when the count
moves, and its output is the lines between the one it was typed on and the next prompt. `state` is
`idle` while nothing but the prompt has been written since the latest report; anything entered puts
the shell back on the ladder, so a command in it that asks something is `waiting` like any run,
with its question.

Why bash and no rc file: the prompt is the protocol, so it has to be one Kampr sets, whatever the
operator's own shell is; and an interactive shell with readline or ble.sh on the tty turns ECHO off
at idle (#333), which would blind the ladder's termios rung. `--noediting` keeps the line
discipline as honest as on a `-c` run. Aliases and functions are missing, as they are from a
one-off. `HISTFILE` is empty, so an agent's commands stay out of the operator's history.

`in` is refused, with nothing typed, on a session that is not one of this agent's own shells, on a
one-off, on one that has ended, and on a shell that is not `idle`, so two commands never interleave.
A shell does not exit when a command does, so it stays in the herd until `kampr_stop` or an
`exit` typed into it, and lingers like any run only after that.

### Copying files

`kampr_copy` takes `from` and `to`, written as `scp` writes them: `machine:path`, or a plain path
for the machine the agent runs on. One string rather than a node field beside each path, because
agents already know the form and a field is easy to leave out, which would quietly mean the wrong
machine. A name before the first `:` that is not a machine in the herd is an error that lists the
machines, never a local file; `./a:b` is a local file called `a:b`.

- **`~` is that machine's home.** A relative path is from the home of the machine it names, or
  from the directory `kampr mcp` runs in.
- **`to` is the whole path the copy will have.** Ending it with `/` puts the copy in that
  directory under its own name. Missing directories are made.
- **Nothing is replaced without `overwrite: true`**, and the refusal says what is in the way. A
  directory is then merged into the one there. A file never replaces a directory, nor a directory
  a file.
- **It lands whole or not at all.** The bytes go into a hidden directory beside the target and are
  renamed into place once a SHA-256 taken by the machine that read them agrees. A merge is one
  rename per file, so a failure in the middle of it can leave some files replaced. The executable
  bit is kept; owner, times, setuid and write access for others are not.
- **A link in a copied directory is kept only if it stays inside the copy.** Others are left out
  and named in the result, as are sockets, pipes and devices. A link already at the destination is
  never written through.

The bytes cross as a tar with its hash after it, over HTTP to the hub and in the `att.*` and
`up.*` lanes to a peer, each of which holds a few chunks. A copy between two peers passes through
the hub. A machine whose Kampr is too old is named, by `file.copy` missing from its `ops`.

A `secret`-shaped question (a sudo password, say) is never answered by the agent. The hub refuses
an agent device's `input`, `paste` and `answer` on such a pane, and the tools tell the agent to
ask the operator, who types it on the phone or opens the pane.

## Who the agent is

A **grant** is a device with role `agent`, alongside `full` and `readonly` in `kampr-auth`. It
writes to terminals as `full` does and is refused the device inventory, pairing, passkeys and the
mesh (docs/08 §3.8). Phase 1 grants are **one per machine**, named "<agent> on <host>" ("Claude on
dev"). Each `kampr mcp` names its socket's session by the directory its agent runs in
(`--session` or `KAMPR_SESSION` to name it yourself), so an approval reads "Claude on dev ·
~/dev/kampr" and two Claudes on one machine ask apart. Revoking one ends its sockets within 2 s, as revoking any device already does, and the next
`kampr mcp` on that machine asks again.

The grant card is routed the way hooks are: `kampr mcp` sends `KamprGrant` up the node's hooks
socket, and the node finds the pane by the process tree of its pid. So the card lands on the
terminal the asking Claude runs in, and says which machine and directory it is in. Phase 2 uses
the same routing to say *which* Claude is asking to run what.

**Every session an agent starts is labelled with its grant.** The hub sets `grant` on `fleet.run`
from the device it authenticated, and a peer takes the label only from its hub. An agent always
has full control of its own sessions. Sessions it didn't start, whether a person's herdr pane or
another agent's run, are governed by the policy. Nothing here ever claims or resizes a pane: ADR
0015 holds unchanged.

## Policy: yolo to strict

A grant's policy is a mode plus rules (`kampr-auth/src/grants.rs`, migration `0011_grants`). The
hub reads it for every write the agent device makes, so a mode changed from the phone holds from
the next request. A grant with no policy row is yolo.

| Mode | Unmatched write |
|---|---|
| **yolo** ("Allow everything") | Allowed. Still audited, still visible in the herd, still revocable from the phone |
| **ask new** ("Ask for new places") | Asks; an Allow writes a rule, so the same node and directory are not asked again |
| **ask each** ("Ask every time") | Asks for every start, every input to a session it didn't start, and every other change |
| **read only** ("Look only") | Refused without asking, its own runs included. Reads go through |

What is judged (`kampr-node/src/session/agents.rs`) is one of five actions:

- **start:** `fleet.run`, on a node in a directory.
- **input:** typing, pasting, answering or steering a pane the agent didn't start.
- **manage:** any other change: closing, splitting or creating something that is not a run, or writing to a
  repository (docs/33). The approval for a `git.*` op names the repository and what it would do there.
- **read:** copying a file or directory off a node.
- **write:** copying one onto a node.

A copy is judged at every end that is a node; the agent's own machine is its own business. Read
only refuses it in both directions before either path is looked at, so nothing is learned from the
answer. One between two nodes is one approval about both, with the reading end as `also`. The card
names both machines and paths, and the size. `read` and `write` are actions of their own rather
than `manage`, whose rules cover a whole node: one written for a closed pane would have let every
file on that node be copied.

The hub resolves the path first, links followed, and that is what the card shows, what a rule is
held against, and what the copy is checked against again when it starts. A path that leads
somewhere else by then is refused. That a file is missing, in the way or too big is said without
asking the operator, so a grant that asks can learn whether a path exists.

No other read is judged: what a pane shows was put there to be seen. An agent's own runs
(`fleet.grant` is its name) are never judged either, short of read only. A `secret` question is
refused in every mode, before the policy is read.

A rule allows one action on one node, optionally under a directory root (`~` stands for the
node's home, where a start that names no directory runs), optionally until an expiry. A start's
rule covers its directory by whole path components, so `~/dev/kob` does not cover
`~/dev/kobweb`, and a `git.*` op's covers its repository. A copy's rule covers the path it was
about and, for a directory, what is under it. A write rule covers replacing too. A path with a `..`
in it is covered by no directory's rule. A manage rule covers the directory the change named, if it
named one; a rule about a pane covers its node, because a pane does not outlive the run that made it.
Rules are coarse on purpose. A command-pattern allowlist looks precise and
holds nothing: `bash -c`, a script file or `make` gets around it.

An approval's **Always** writes a rule back into the grant. In ask new, a plain **Allow** does too.
The operator turns the mode up or down from the Agents screen at any time. That is the override.
Yolo is just a mode, chosen per grant, with nothing nagging about it.

## Approvals come to the phone

An approval is not a pane's card. There is no pane to pin it to: the agent's run does not exist
until it is allowed. Approvals live on the hub, in memory (`kampr-node/src/approvals.rs`), because
they matter only while the agent that asked is still waiting, and a restart drops its socket too.

1. The agent's write is refused with `approval_required`, whose `error` (and `managed` ack)
   names the approval. Asking again for the same write waits on the same approval.
2. The hub lists it in an `approvals` frame: every approval to a person's device, its own to an
   agent. It pushes an `approval` notification to every full device, with Allow and Deny on it.
   The built-in rule `An agent asks permission` decides whether it does (docs/38 §5); the list is
   the same either way.
3. A person answers with `approve` (allow, always or deny) from the herd's needs-you list, the
   Agents screen or the notification. Only a full device may.
4. `kampr mcp` sees its approval settle and sends the write again. An allow permits that exact
   write once; an Always or ask-new allow writes the rule first, and leaves no permit behind it to
   outlive the rule. A deny refuses the retry.
5. Nobody answering for 10 minutes lapses it, and the tool tells the agent "not approved: the
   operator has not answered, so nothing was done" rather than hanging.

**A notification button opens the app, which answers over its own socket.** The service worker
sends GETs only and never answers an approval (docs/08 §3.8). The button saves the operator finding
the card, not the app opening.

## Setup and linking without files

1. **Install.** `claude mcp add --scope user kampr -- kampr mcp` on the machine Claude runs on.
   Or **Install Kampr MCP into Claude** from a node's menu in the app or the terminal client: the
   `mcp.install` op runs that line on the node, as the node's user, with Claude found on the login
   shell's PATH. `--agent Codex` names another harness on the card.
2. **First use.** `kampr mcp` starts, reaches the hub with this machine's own credential (the
   same resolution a bare `kampr` uses) and sends `KamprGrant`. The node puts a card on the pane
   the agent runs in: "Claude in ~/dev/kampr on dev wants to reach your herd". Its options are the
   four modes and Deny, so choosing how much to allow is the same press as allowing it. It is
   Kampr's card, not Claude's, so it stays until somebody answers it: Claude's dialogs and turns
   do not release it, and it usually goes up while the operator is typing their first prompt. A
   tool call waits up to 10 minutes for it, as long as an approval waits, then tells the agent the
   operator has not answered yet. An ask that came to nothing (denied, or the node restarting) is
   asked again by the agent's next tool call, not kept for the life of `kampr mcp`.

   **The agent's own terminal asks too.** The card is drawn only by the app's conversation view,
   the needs-you list and the phone; a terminal, the app's terminal view included, shows Claude's
   screen, and nothing on it said why the call was waiting. So while the grant is pending, a call
   from a client that can show forms (MCP `2026-07-28` with elicitation, as Claude Code is) comes
   back "input required" with a form offering the same four modes. Claude draws it in place of its
   prompt and sends the call again with the answer (probed with Claude Code 2.1.332): Accept grants
   that mode, Decline denies, and Esc comes back as `cancel`, which leaves the card to decide.
   Whichever is answered first wins. The terminal's answer closes the card's connection, which takes
   the card down; an answer on the card leaves the form standing until Esc, after which the call
   goes on with the grant. Claude reports the form to the node through its `Elicitation` hook like
   any other, and the node does not show it as a second card while the grant card is up. The person
   at that terminal can answer it, and that is no new exposure: they can already run anything this
   machine's Kampr can.
3. **Allowed.** `kampr mcp` mints an `agent` pairing with the operator's credential, redeems it
   as "Claude on dev", sets the chosen mode, and keeps the token in `client.toml` beside the machine's other device
   tokens. The agent can read that file, and that is no new exposure: it could already read the
   operator's own token there (§"What a grant is worth").
4. **Managing it.** The **Agents** screen (Settings) lists each grant with its mode, its rules
   (each deletable), its pending approvals and what it has done recently. It reads
   `/api/grants` and `/api/audit`, full devices only. A grant is still a device, so it is revoked
   from there or from Devices. The terminal client has the same in its settings (`prefix s`,
   docs/27).

## Threat model changes (docs/08)

- A grant in any mode is a shell on every node in the mesh as the node's user, for whatever drives
  the agent, because the agent can mint itself a `full` device locally (§"What a grant is worth").
  That includes text the agent reads: output from a remote command can carry a prompt injection.
  The stricter modes narrow what a cooperating agent does by mistake; they do not stop a subverted
  one.
- A copy's mode, like everything else's, is the hub's to hold. A grant that is revoked or turned
  down to look only while a copy runs has the copy ended within about 2 s.
- **An agent's token is refused the file routes** in every mode. `/api/attachment` and `/api/stream`
  for a path, and `/api/upload` (docs/04), judge nothing; a copy is judged.
- Grants are devices, so revocation, expiry and the audit log already apply. Each MCP op is audited
  with its grant id and tool name.
- Notification buttons open the app, which answers; the service worker never answers (§3.8).
- A `secret` question is never answered by an agent, in any mode.

## `waiting` on macOS

The waiting check reads `/proc/<pid>/syscall`, `wchan` and `fd/0` (`kampr-keep/src/procs.rs`), and
macOS has no `/proc`. Measured on the work Mac (macOS 27.2.1):

- **The wait message is gone** (#721). `ps -o wchan` and `kinfo_proc` carry nothing, and thread
  state reads the same for a tty read and a sleep.
- **`/usr/bin/sample` names the blocking call** (#722), as the job's own user and on system
  binaries: `read` for a job waiting on its tty, `__semwait_signal` under `nanosleep` for a
  sleep. It does not say which fd, and it takes about a second.

**Built** (`kampr-fleet/src/sampled.rs`): once a run on a Mac has been silent for a second, the
ladder samples each process in it whose fd 0 is the run's own pty (libproc's answer for fd 0, the
same pipeline guard as Linux's), once per silence. A thread parked in the read family is
`waiting`; anything sampled and not reading is busy; nothing sampled leaves the old rungs, the
screen's inference and `quiet`. A root job refuses `sample` as it refuses `/proc` on Linux.
Ruled out: `DYLD_INSERT_LIBRARIES` (SIP strips it from system binaries, `sudo` among them),
DTrace and Endpoint Security (root, SIP or an entitlement).

## Phases

1. **Built.** `kampr mcp` with its first eight tools, and shells (`kampr_run`'s `shell` and `in`) since; role `agent`; the grant card on first use; runs
   labelled with their grant and listed under Agents in both clients; the secret refusal; the
   macOS waiting rung. The live test is `kampr-node/tests/it/mcp.rs`: an agent device on a hub
   runs, answers, waits on, greps and stops a job on the peer behind it, over MCP itself.
2. **Built.** Modes and rules, approvals on the hub with Allow / Always / Deny, `kampr mcp`
   waiting and retrying, the 10 minute lapse, push with buttons. Tests:
   `kampr-node/tests/it/approvals.rs` (through a hub, every mode), `mcp.rs` (a tool call held for
   the operator, allowed and denied), `push.rs` (who an approval reaches).
3. **Built.** The Agents screen, `/api/grants` and `/api/audit`, approvals in the herd's
   needs-you list in both clients, and `mcp.install` from a node's menu.
4. **Built.** `kampr_copy`. Tests: `kampr-copy/tests/it` (the format, and hostile archives and
   trees) and `kampr-node/tests/it/copies.rs` (through a hub and its peers, over MCP: every mode,
   both directions and between two peers, a link lost half way, an old node).
5. **Dropped: `kampr_agent`** (start a harness with a brief and wait for its `done`). An agent
   with `kampr_run` and `kampr_send` already drives a Claude on another node: it starts one,
   types into it and reads its output, and its `waiting` state says when it wants something. A
   dedicated tool would add a second way to do the same thing.

**Not in it:** a push notification for the grant card on first use (it shows on the pane and in
the app); a grant per Claude session rather than per machine (a session label on each socket
says which agent asked instead).

## Open questions

- **Is a grant per Claude session or per machine?** Per machine, with each socket's session label
  on its approvals and audit lines. A grant per session would let modes differ between two
  Claudes, at the cost of a card for every new Claude.
- **Typing into a person's herdr pane.** It is allowed under ADR 0015, since input isn't a claim,
  but it is the most surprising thing an agent can do. Yolo allows it; every other mode asks.
