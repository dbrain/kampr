# Kampr for agents: an MCP server

**Status: plan.** Nothing here is built yet.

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

`kampr mcp` is a new CLI subcommand: a stdio MCP server built on `kampr-client`, which talks to the
local node. The local node reaches the rest of the mesh the way any client does, through the hub
(ADR 0007). The agent never holds credentials for other machines.

```
Claude Code ──stdio── kampr mcp ──ws── local node ──hub── node .208
                                            │
                                            └── policy check, approval card, audit
```

**The policy is enforced on the node, never in `kampr mcp`.** The agent can edit anything on its
own side: the MCP config, its env, its flags, even the binary. A limit the MCP process enforces only
stops an agent that agrees to be stopped. `kampr mcp` carries a token, and the node decides what
that token may do.

## Tools

The output an agent gets back is capped (a tail, a count of hits), because its context is
expensive. The full history stays on the node, where `kampr_grep` and `kampr_output` can reach it.

| Tool | Does | Built on |
|---|---|---|
| `kampr_nodes` | Machines in the mesh, whether each is online, and what each can run | herd listing |
| `kampr_run` | Start a command on a node in a cwd and, by default, wait for it to finish or ask something (up to a timeout). Returns state, exit code and a tail | `native.create`, with the fleet keeper's waiting check |
| `kampr_wait` | Wait on a session until it exits, is waiting, or goes quiet | pane state |
| `kampr_output` | A range or the tail of a session's history | `watch` ring |
| `kampr_grep` | Search one session's history, or every session the agent started | `find` |
| `kampr_send` | Type into a session, or answer its waiting question | `input` / `answer` |
| `kampr_ls` | The agent's sessions and their states | herd listing |
| `kampr_stop` | Stop, then forget, one of its sessions | `native.close` / `native.forget` |

**An agent's session is an ordinary native session, not a fleet run.** It is a pane like any
other. In the herd it sits in the node's background area beside muffit sessions, under an
**Agents** header that names the grant. Clicking it opens its terminal, live or finished, exactly
as clicking a muffit session opens its conversation. You can type into it and take it over.

It borrows one thing from fleet runs: the keeper's waiting check. A fleet keeper reads `read(2)`
on fd 0, so "it is asking for something" comes from the kernel rather than a guess (docs/13), and
that is exactly the signal an agent needs to stop waiting. Phase 1 moves that check from the fleet
path into the native keeper, so any native session can report `waiting` with the question's
shape. The Fleet screen stays for fleet runs a person starts. A `fleet.run` tool for the agent,
across a cohort, is a later addition rather than the base.

A `secret`-shaped question (a sudo password, say) is never answered by the agent. The tool returns
"waiting for a secret" and a card goes to the operator, who types it on the phone or opens the pane.

A later phase adds `kampr_agent`: start a Claude or Codex on a node with a brief, then wait for
its `done` through the conversation feed (docs/20, docs/24).

## Who the agent is

A **grant** is a new kind of device: role `agent`, alongside `full` and `readonly` in
`kampr-auth`. It carries a name ("Claude on dev, ~/dev/kampr"), a policy and an optional expiry.
Revoking it ends its sockets within 2 s, as revoking any device already does.

The node routes a request to a specific agent the way it routes hooks: by the process tree of the
pane the MCP runs in. That lets a card say *which* Claude is asking ("Claude in kampr · ~/dev/kampr
wants to run `make deploy` on .208"), and lets the herd group what each agent started.

**Every session an agent starts is labelled with its grant.** An agent always has full control of
its own sessions. Sessions it didn't start, whether a person's herdr pane or another agent's run,
are governed by the policy. Nothing here ever claims or resizes a pane: ADR 0015 holds unchanged.

## Policy: yolo to strict

A grant's policy is a mode plus rules. The mode decides what happens when no rule matches.

| Mode | Unmatched request |
|---|---|
| **yolo** | Allowed. Still audited, still visible in the herd, still revocable from the phone |
| **ask new** | Allowed if it matches a node and cwd it has already been allowed; asks otherwise |
| **ask each** | Asks for every start and every input to a session it didn't start; reads go through |
| **read only** | Reads only: `ls`, `output`, `grep`. Everything else is refused without asking |

Rules are coarse on purpose. A command-pattern allowlist looks precise and holds nothing:
`bash -c`, a script file or `make` gets around it. The limits that do hold are:

- **nodes:** all, or a list
- **action:** read, start, input to own sessions, input to others' sessions, stop
- **cwd roots** a start may use
- **what it may start:** any command, or only named harnesses
- **expiry:** a rule or the whole grant can lapse ("anything on .208 for 2 h")

An approval's **Always** writes a rule back into the grant: "always allow starts on .208 under
~/dev/kob". The operator can also turn the mode up or down from the app at any time. That is the
override. Yolo is just a mode, chosen per grant, with nothing nagging about it.

## Approvals come to the phone

An approval is a new card kind, published and answered through the same machinery as a Claude
permission card (`hooks.rs`, docs/04): a `pending` card with an id, Allow / Always… / Deny, and
`answer` routed back over the hub. The MCP tool call holds until the card is answered, the same way
a held hook does. If the card isn't answered within a timeout (default 10 min), the call returns
"not approved yet: the operator has not answered" so the agent can carry on with something else,
not hang.

Notifications need one new thing. **Today a push notification has no actions** (`sw.js` handles
only `notificationclick`), so an approval would be a tap through to the card. Phase 2 adds action
buttons: Allow and Deny on the notification itself, through Web Push `actions` in the browser and
native actions in the Android app. A button answers by posting to the node with the device's
token, so the service worker needs the token where it can read it. That is a threat-model
decision for docs/08.

## Setup and linking without files

1. **Install.** The node page in the app gets "Add Kampr to Claude Code here", which runs
   `claude mcp add --scope user kampr -- kampr mcp` on that node. This is the same offer-and-install
   pattern as the Claude hooks. Doing it by hand is the same one line.
2. **First use.** `kampr mcp` starts without a grant and asks the local node for one. The node
   pushes a card: "Claude in ~/dev/kampr on dev wants to reach your herd", offering yolo / ask new /
   ask each / read only, and Deny. The MCP's first tool call holds until it is answered (or
   returns "waiting for the operator to approve this agent").
3. **Approved.** The node mints the grant and hands its token to that `kampr mcp` over its local
   socket. The token is stored in Kampr's own state, keyed by the grant, and is never written
   anywhere the agent is told to read.
4. **Managing it.** An **Agents** screen in the app lists grants, their mode, their rules and what
   each has done recently (read from the audit log, which has no read API yet). That is where you
   change a mode, delete a rule or revoke a grant.

## Threat model changes (docs/08)

- A grant in yolo is a shell on every node in the mesh for whatever drives the agent. That includes
  text the agent reads: output from a remote command can carry a prompt injection. Yolo accepts
  that risk knowingly. The stricter modes exist to limit how far it reaches.
- Grants are devices, so revocation, expiry and the audit log already apply. Each MCP op is audited
  with its grant id and tool name.
- Answering from a notification button means the service worker holds a token. That needs a
  decision in docs/08.
- A `secret` question is never answered by an agent, in any mode.

## Phases

1. **`kampr mcp` in yolo.** `kampr_nodes`, `run`, `wait`, `output`, `grep`, `ls`, `send`,
   `stop`. Grant role `agent`, approved by a card on first use. The waiting check moved into the
   native keeper. Sessions labelled with their grant and listed under an Agents header in the herd. Live test: an agent on one node runs, waits on and greps a job on another through a hub.
2. **Policy and approvals.** Modes, rules, the approval card, Always writing rules back, the
   timeout. Notification actions.
3. **The Agents screen and installing from the app.** The audit read API and per-grant activity.
4. **`kampr_agent`.** Start a harness with a brief and wait for its `done`.

## Open questions

- **How long agent history lasts.** A native session that exits 0 leaves the herd, and native history is
  tmpfs (32 MiB per session) that a reboot clears. Agent runs probably need to stay greppable for
  hours after they exit: a retention window per grant, or a run kept until the agent forgets it.
- **Is a grant per Claude session or per machine?** Per session gives the best attribution, but
  then each new Claude asks again. Per machine plus a per-session label is probably the default.
- **Typing into a person's herdr pane.** It is allowed under ADR 0015, since input isn't a claim,
  but it is the most surprising thing an agent can do. Should even yolo ask for it?
