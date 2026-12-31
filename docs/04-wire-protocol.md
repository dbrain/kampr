# Kampr wire protocol v1

The contract between a Kampr node and a client. **Write code against this, not against Herdr** —
Herdr's frame format stops at the node and never reaches a client.

One WebSocket per client at `/ws`, JSON text frames, every message a tagged object with `t`.
Unknown `t` values and unknown fields are **ignored, not errors** — that is how v1 clients survive
v1.1 nodes.

**Every socket speaks permessage-deflate (RFC 7692) when its client offers it**, `/ws` and `/mesh`
alike, with one deflate context for the life of the connection. Browsers and OkHttp offer it
unasked, so the client code does nothing; a client that offers nothing is answered in plain text.
The context is the point: consecutive frames repeat each other, and a busy pane's `grid.patch`
stream measured 183 KB as JSON, 133 KB deflated a message at a time and 7 KB through one context.
A binary encoding of the same model came to the same 102 KB once deflated, which is why the frames
stay JSON. Message ceilings apply to what a message inflates to.

## Why cells, not ANSI

The node runs one VT emulator per pane (`kampr-term`, `alacritty`-free, built on `vte`) and ships
clients a cell grid. Clients parse no escape sequences. Consequences that are load-bearing:

- One emulator per pane, shared by every viewer, not one per viewer.
- OSC 8 hyperlinks are a node feature over the cell model rather than a client reimplementation,
  and they survive here where `pane.read` drops them (probe #36/#37).
- **Find is a node feature, but not over the cell model** — it is `find`/`find` below, and the node
  answers it by asking herdr's `pane.copy_search`. The node's own ring is a window on the pane's
  history (`pane.read recent` caps at 1000 rows with no offset, #51), so searching what is held
  would answer a smaller question than the one asked (#511).
- **Selection is still implemented in each client**, over the styled grid it already holds. 0.9's
  `pane.selection.read` is not a substitute: it returns plain text with no SGR and no OSC 8 (#510).
- Zoom and pan are pure rendering and reshape nothing (probe #17). The one op that reshapes a pane
  is `pane.size`, which an operator asks for by name — see [ADR 0012](adr/0012-one-deliberate-resize-behind-a-panel.md).

## Ids

`node_id` is a stable ULID chosen at `kampr init`. A pane's global id is `"<node_id>/<pane_id>"`,
where `pane_id` is Herdr's own (`w3:p2`). Clients treat it as opaque.

One host can run several Herdr servers — a named session is a whole separate server — and each is
its own node. The configured session keeps the bare ULID; the others are `"<ULID>.<session>"`, so
`"01J.../w3:p2"` and `"01J....agents/w3:p2"` are two different panes. **Match a node id exactly,
never by prefix**, and split a global pane id on the first `/`.

## Server → client

### `hello` — first message on every connection

**Clients decide what to show from `security`, never by guessing from the URL.** A passkey button
that cannot work must be absent, not present-and-failing — and `unlocks` is the copy for what a
hostname would buy (findings §3.7).
```jsonc
{ "t": "hello", "protocol": 1, "node_id": "01J...", "node_name": "comingclean",
  "build": "0.1.21", "role": "full",          // "full" | "readonly" | "agent" (docs/28)
  "caps": { "push": true, "scrollback": true, "conversation": true, "manage": true,
            "mesh": true,     // this node accepts peer links; see "The mesh"
            "find": true,     // this node answers `find`; absent means it does not — see below
            "convo.find": true,    // and the transcript search beside it, promised separately
            "pane.grow": true,     // `pane.size` takes `grow`; a client sends none to a node without it
            "paste.chunk": true,   // a `paste` may come as `paste.open` and chunks
            "herd.order": true,    // it takes the `herd.order` op; a client offers no move without it
            "herd.tags": true,     // it takes the `herd.tags` op; a client offers no machine tags without it
            "prs.list": true,      // it lists the herd's pull requests (docs/37); a client shows no screen for them without it
            "prs.watch": true,     // and pushes that list after one `prs.watch`, as `prs` frames, until `prs.unwatch`
            "prs.one": true,       // and answers for one branch's own pull request, with its threads and failing checks
            "autos": true,         // it keeps automations (docs/38); a client shows no screen for them without it
            "herd.visits": true,   // it keeps visits; `false` to an agent, and a client without it keeps its own
            "reflow": true,        // a hub may relay a reflowed watch as a view; see "Relay, and backpressure per hop"
            "docker": true },      // ABSENT without a docker source; see "Docker containers"
  "device": { "id": "01J...", "name": "pixel", "expires_at": 1788000000 },
                                     // expires_at is epoch seconds, or null for a device that does not expire
  "security": {
    "tier": 0,                       // 0 = passkeys impossible here, 1 = passkeys possible
    "origin": "http://192.168.1.24:8790",   // the canonical origin the tier was decided from
    "encrypted": false,              // is this a secure context?
    "unencrypted_banner": true,      // show the persistent Tier-0 warning
    "passkeys": false,               // WebAuthn possible here? an IP is never a registrable domain
    "push": false,                   // needs a secure context
    "installable": false,            // PWA install / Add to Home Screen
    "unlocks": ["passkeys", "push", "installable"]   // what a hostname would buy
  },
  "push": { "key": "BMd9…" } }   // present only when caps.push; the VAPID applicationServerKey
```

**`caps.push` and `security.push` are different questions and a client needs both.**
`security.push` says whether the *origin* permits push at all — a secure context, which plain HTTP
on a LAN IP is not. `caps.push` says whether this *node* can actually send one: secure context
**and** a VAPID key **and** `push.enabled` in its config. Hide the affordance on either, and use
`security.unlocks` for the copy that says what a hostname would buy.

`push.key` is the application server key a browser needs before it may call
`pushManager.subscribe`. It is public, and it rides on `hello` to save a round trip on the one
path most likely to be interrupted. `GET /api/push` carries the same value for clients that want
it without a socket.

**The greeting opens with four frames, in this order: `hello`, `herd`, `prefs`, `fleet.book`.** The last
two are pushed unasked so a client can restore per-pane zoom and view before it paints, and offer
the commands this node remembers without asking for them — see `prefs` and `fleet.book` below. A
client that has never heard of `fleet.book` ignores it, as it ignores any unknown `t`. `approvals` and
`visits` follow them.

### The machines' order

The machines are listed in one order on every client of a hub: by `order`, the ones with none last,
then `kind: "local"` first, then by name without regard to case, then by id. The node sends `nodes`
sorted that way; a client sorts again, because a patch appends. A node adopted into a container has
no place of its own and hangs under its `parent`.

```jsonc
{ "t":"manage", "op":"herd.order", "nodes":["01JB…","01JA…","01JC…"] }   // every top-level machine, first to last
```

The order belongs to the hub the client dialled, like the fleet book: it is in that node's database,
the op is never relayed whatever `node` it carries, and a peer's own `order` is cleared as it arrives.
It takes 1 to 256 ids and answers `bad_request` otherwise; the role gate and the audit line are the
ones every manage op gets. A machine left out keeps its place after the one it followed, since the
sender may never have seen it: a link that has not been up since the hub started is in no herd. The
change reaches every client as a `herd.patch` of the nodes that moved. A client dialling a peer
directly sees that peer's order.

**Machine tags** ([docs/30](./30-history-and-filters.md) §4) are the hub's in the same way:

```jsonc
{ "t":"manage", "op":"herd.tags", "node":"01JB…", "tags":["work","gpu"] }   // replaces; [] clears
```

`node` names the machine tagged and is never routed to. Tags follow `pane.tags`' grammar; a
missing `node` or a bad tag is `bad_request`. The hub stamps them on `NodeEntry.tags` and clears
whatever a peer claimed for itself.

### When a session was made

`created_unix` is what a client lists sessions by, oldest first and then by id, so none moves for what it is
doing. A Kampr session, a fleet run and a headless Claude carry the time they were started. Herdr and muffit
say none, so the node gives the time it first saw the pane, or the pane's `updated_at` then if that was
earlier, and keeps it in `created.json` over a restart. A hub does the same for a peer too old to send one.
A client given none at all lists the pane last.

### `visits`: when each session was last looked at

[docs/36](./36-sections.md) §3. Kept by the hub the client dialled, so every device agrees.

```jsonc
{ "t":"manage", "op":"herd.visit", "at":"01J…/w1:p1" }   // client → hub: somebody is looking at this one
{ "t":"visits", "at": { "01J…/w1:p1": 1788000000 },      // hub → client, in unix seconds
  "rests": [[1787960000, 1787995000]] }                  // ABSENT unless it grew, or in the greeting
```

- The first `visits` follows `approvals` in the greeting and holds every one, `{}` included. Each later one
  holds only what changed, and a client merges it into what that greeting gave it.
- `rests` is every stretch of more than four hours between one visit and the next, from and to, oldest first
  and the newest 60. It is the whole list whenever it is sent. Time inside one does not count when a client
  works out how long ago a session was looked at ([docs/36](./36-sections.md) §2).
- The hub stamps the time. The op is never relayed, whichever machine the session is on, and is not audited.
- It is refused `not_writer` to a read-only device and to an agent, on the ack alone with no `error` beside
  it. One naming a pane the herd does not have is `ok` and keeps nothing: it closed under its reader.
- A visit is forgotten once its session has been missing for an hour from a machine that is there to list
  it. A machine that is away, or a herdr that is down, says nothing about its sessions. 2048 are kept.
- Neither a hub's own link nor an agent is sent `visits`.

### `role` — this device's role changed mid-connection

```jsonc
{ "t": "role", "role": "readonly" }        // "full" | "readonly" | "agent", as `hello` uses
```

The node re-reads the device behind every live socket, so a demotion or a promotion — from
`kampr setup`, from `POST /api/devices/{id}/role`, or from any other process holding the same
store — lands on the connection that is already open. **This frame is how the client is told.**
Without it a demoted device keeps every write affordance drawn — the key row, the New sheet, the
manage actions — and discovers the truth by pressing something and getting `error{not_writer}`;
a promoted one waits for a reconnect it has no reason to make.

- **It is not a second `hello`.** `hello` is the *first* message on a connection and stays that
  way. Nothing else in the greeting has changed, and a client that re-ran everything a greeting
  means would throw away its herd and its preferences over a permission change.
- **It carries only the role.** The device's id, name and expiry are as `hello` gave them; a
  change to those closes the socket instead (see `revoked`, below).
- **Sent on the change, not on a timer**, and only when the effective role actually moved. A
  client that never sees one is a client whose role never changed.
- **A client that does not know this `t` ignores it** and behaves exactly as it does today, which
  is the same forward-compatibility rule the whole protocol runs on.

Effective immediately in both directions: the node is already enforcing the new role by the time
this arrives, so a client must gate on it rather than on the role it was greeted with.

### `herd` — the whole model; sent after `hello` and on any reconnect
```jsonc
{ "t": "herd",
  "nodes": [ { "id": "01J...", "name": "comingclean", "kind": "local",   // "local"|"peer"
               "online": true,             // this node's *herdr* answers — see below
               "reachable": true,          // its kampr answers; ABSENT from an older node
               "native": true,             // it keeps native sessions; ABSENT when it does not
               "muffit": true,             // it lists its muffit daemon's sessions; ABSENT when it does not
               "claude": true,             // it starts Claude with no terminal (docs/21); ABSENT when it does not
               "resume": true,             // it answers native.resumable (docs/25); ABSENT on 0.1.153, which keeps sessions and refuses it
               "resumes": 2914387001,      // moves whenever that answer would; opaque. ABSENT with nothing to resume, and from a node before 0.1.195
               "fired": [{ "id": "01J…", "name": "deploy-done", "at": 1798597119, "fields": { "env": "prod" } }],   // what `kampr fire` said here lately, for a hub's automations (docs/38). ABSENT with nothing
               "ops": ["pane.clear"],      // the manage ops since 0.1.165 it takes, by name; a client offers one only where it is listed. ABSENT from an older node
               "rtt_ms": 0.4, "herdr_version": "0.8.2",
               "build": "0.1.21",          // this node's kampr build — see "Version skew"
               "update": "0.1.2",          // ABSENT unless a newer release exists — see below
               "docker": true,             // ABSENT: no docker source; false: configured and not answering
               "containers": [ { } ],      // ABSENT when empty — see "Docker containers"
               "parent": "01J...",         // ABSENT unless a host adopted this node into a container, or runs it over ssh
               "via": "ssh",               // how that parent reaches it; ABSENT for a container
               "order": 0,                 // ABSENT until somebody placed it — see "The machines' order"
               "addrs": ["192.168.1.6"],   // ABSENT from an older node and before its first scan — see "Ports and addresses"
               "ports": [ { "port": 5173, "pid": 4242, "command": "node", "web": true } ],   // likewise; pid and command ABSENT where unreadable, web until asked
               "tags": ["work"],           // ABSENT when none — see "The machines' order"
               "detail": "…" } ],   // ABSENT when the node is up — see below
  "panes": [ { "id": "01J.../w3:p2", "node_id": "01J...",
               "workspace_id": "01J.../w3", "tab_id": "01J.../w3:t1",  // node-qualified, usable as `at`
               "workspace": "kampr", "tab": "1", "cwd": "/home/dbrain/dev/kampr",
               "label": null,
               "agent": "claude",                    // null on a shell pane — picks the default view
               "agent_status": "blocked",            // idle|working|blocked|done|unknown
               "cols": 74, "rows": 30,               // rows: the PTY's own viewport, not the rect.
                                                     // cols: ABSENT until measured — see below
               "scrollback_rows": 0,                 // 0 = no ring (alt screen) or unsafe to read
               "has_conversation": true,             // a transcript for this pane resolves on disk
               "converses": true,                    // this node has an adapter for this harness
               "watchers": 2,                        // ABSENT below 2 — see below
               "detail": "…",                        // ABSENT when it has a picture — see below
               "cmd": "cargo",                       // the foreground job's name — ABSENT far more often than not
               "argv": "cargo test",                 // its whole command line — OFF by default, see below
               "fleet": { },                          // ABSENT on every ordinary pane — see "Fleet runs"
               "provider": "native",                 // ABSENT unless Kampr keeps the session ("native") or muffit does ("muffit")
               "container": "kobbler-postgres-1",    // ABSENT unless it is a `docker.shell` into that container
               "modes": { "mouse": "press", "mouse_sgr": true, "alt_scroll": true,
                          "app_cursor": false, "alt_screen": true },   // ABSENT on herdr panes — see "`modes`"
               "program_error": true,                // ABSENT unless the OSC 7501 records fold to `error` — see "`program`"
               "program_msg": "API Error: 400",      // ABSENT unless `program_error`
               "program": [ { "id": "us-east", "state": "working", "progress": 40, "app": "deploy",
                              "title": "US East", "msg": "Pushing image" } ],   // ABSENT unless more than a root record
               "program_progress": 40,               // ABSENT unless the record the status folds to is working with a progress
               "tags": ["deploy", "db.v2"],          // ABSENT when the pane has none — see "Session history"
               "ask": { "id":"toolu_01…", "kind":"permission",   // ABSENT unless its harness told the node what it waits for (a hook, muffit, a headless Claude), never read off a screen
                        "text":"Bash: make deploy",             // cut with … past 900 bytes, and then it has no options
                        "options":[{ "key":"1","label":"Allow" }, { "key":"3","label":"Deny" }] },   // one press answers it; ABSENT when it has to be seen first. "text":true takes words
               "ports": [5173],                      // ABSENT when none of the node's ports are this pane's — see "Ports and addresses"
               "tile": { "group": "01J.../w3:t1",    // ABSENT on a pane in no tree — see "Tiles"
                         "path": [ { "split": "right", "ratio": 600, "second": true },
                                   { "split": "down",  "ratio": 300 } ] },
               "created_unix": 1787233440,           // when the session was made — see "When a session was made"
               "updated_at": "2026-08-20T13:44:02Z" } ] }   // stamped by the node; Herdr's snapshot carries no time
```

**Tiles.** `tile` places a pane in its group's split tree: herdr's tab, or native sessions split
from one another (group `<node>/k:<session>`), node-qualified either way. `path` is the splits from
the root down to the pane — `right` puts the second half beside the first, `down` below it,
`ratio` is the first half's share in thousandths, and `second` (ABSENT when false) says which half
the pane is in. Every pane carries its own path, so a client rebuilds the tree from a group's panes
and a patch that moves one divider carries only the panes it moved. herdr's tree is read off
`session.snapshot` (#616) and a divider moved at the desk is a `layout.updated`, so it arrives as a
patch. A lone native session, and a pane from an older node, carry none.

`herd.patch` carries the same shapes under `added` / `changed` / `removed_ids`, **for nodes as
well as panes**. A herd going away is a node flipping to `online: false`, so a patch that only
ever carried panes left an outage invisible.

**Ports and addresses** ([docs/31](./31-forwarded-ports.md) §5). A node scans its machine every
3 s and republishes only on a change. `ports` lists the TCP ports in `LISTEN` on a loopback or
wildcard address or one of the machine's own `addrs`, one per port, with the owning `pid` and its `command` where the node can read
them (on Linux, only its own user's processes). `addrs` lists the machine's IP addresses other than
loopback and link-local. A pane's `ports` are those whose process is in the pane's tree: the
process itself or one of its ancestors is one of the pane's. Only a node's own entries carry
them; a hub relays a peer's as the peer sent them, and every named herdr session on one machine
reports the same machine-wide lists.
Each port is asked a plain `HEAD /` once per process holding it: `web: true` answered HTTP or
TLS, `web: false` answered something else (a database, ssh) and is no pane's, and an absent `web`
has not answered yet.

**A node is a herdr server, not a machine.** Every named session on a host is a separate herdr
server with its own socket (probe #49), so each is its own node: the configured session keeps the
node's own id, and the rest take `"<node_id>.<session>"`. Pane ids stay unique by construction,
and a client can tell `default` from `agents` without being told the rule. Ids are opaque — do not
parse the suffix.

**`online: false` is a real state a client must render, not an error path.** A node serves before
it can reach its herdr and after that herdr dies, so the first `herd` on a fresh connection may
carry an offline node and no panes at all. `detail` is the operator-readable reason (an optional
string, absent when the node is up) so the UI can say *why* the herd is empty rather than showing
an empty herd. Panes are **not** dropped for an outage — a herdr restart keeps them (probe #70) —
so a client marks them stale and keeps its cached grids.

When a node comes back the node re-sends the whole `herd`, which is the same recovery the
"sent after `hello` and on any reconnect" rule already describes.

**`online` is herdr's answer and nothing else, and it keeps that meaning.** Two other facts sit
beside it. `reachable` is whether the node's own process answers: a local node always, a peer
while its link is up. `native: true` says the node keeps native sessions, which need no herdr
(see "Native sessions"). So what a pane needs is per provider: a herdr pane needs `online`, a
native pane (`"provider": "native"`) and a muffit pane (`"provider": "muffit"`) need only
`reachable`. A machine with no herdr at all is
`online: false, reachable: true, native: true` — serving, with a `detail` saying why herdr is not.
No client draws that `detail` while the node is `reachable`, except over one of herdr's own panes:
herdr is the optional extra, and a machine without it has nothing wrong with it.
`online` was not widened to "any provider serves" because every installed client reads it as
herdr's health, and a herdr outage on a machine that also keeps native sessions would then
vanish from all of them.

**`cmd` and `argv` are what a pane is *doing*, and their absence is the normal case.** `dir-name`
stops identifying anything once six panes share a directory, so the node reads herdr's
`pane.process_info` for every pane and puts the foreground job on the wire: `cmd` is the process
name (`cargo`), `argv` the whole command line with its arguments (`cargo test`), and a pipeline is
its members joined with ` | ` (`sleep 9 | cat`, probe #297). Both are omitted when there is no job,
never sent as `null` or `""`.

**`argv` is off unless an operator turns it on, and `cmd` is not.** A command line carries
`mysql -phunter2`, `curl -H "Authorization: …"`, `ssh -o ProxyCommand=…` — and every paired device
receives the herd model, **`readonly` included**, at `hello` and on every patch, with no `watch`
involved. That is not the same disclosure as the screen a readonly device can already stream: the
model arrives unasked, an alt-screen or cleared pane shows nothing while `argv` names the job for
its whole life, and what a client holds is stored state rather than pixels. A device you
half-trust with a screen is not one you meant to hand a password. So `argv` is absent unless
`[naming] send_argv` says otherwise, and `cmd` — the process name, which is all the naming problem
ever needed — is always sent.

**This costs no client release.** The shared default template's `{argv|cmd}` group falls through to
`cmd` when `argv` is absent, which is exactly what it already does under ble.sh below. A client
that reads `argv` must simply treat it as absent by default, like every other optional field.

There are two ordinary reasons for no job and neither is a fault. A pane sitting at its prompt is
running its shell, which is not an answer to "what is this pane doing". And on a machine that
sources **ble.sh** — every interactive shell on the operator's own — the job runs inside the
shell's own process group, so herdr reports the shell however busy the pane is (probe #297). **A
client must therefore treat `cmd` as legitimately missing most of the time**: render what is there
and drop the section when there is nothing, rather than drawing an empty one. `kampr (cargo test)`
becomes `kampr`, never `kampr ()`. That is what `kampr_core::naming`'s `[…]` construct exists for,
and the same engine ships in `client/shared` so the CLI, the phone and the web agree on the name —
`crates/kampr-core/tests/fixtures/naming-cases.json` is what holds the two implementations to each
other.

A name Kampr computes can also be written *into* herdr, where it draws on the pane's border at the
desk (probe #294). That is a node-side setting (`naming.report_to_herdr`), **off by default**,
because marking somebody's screen because a phone is looking at it is the side effect
[ADR 0002](./adr/0002-kampr-never-resizes-a-pane.md) exists to refuse. Nothing about it appears on
this wire.

**`modes` is what the pane's program asked of the mouse and the cursor keys**, which is what a
client chooses a wheel notch, a drag or a click by ([docs/26](./26-pane-modes.md)). `mouse` is
`none`, `press` (`?1000`), `drag` (`?1002`) or `any` (`?1003`), the widest wins; `mouse_sgr` is
`?1006`; `alt_scroll` is `?1007`; `app_cursor` is `?1`; `alt_screen` is `?1049`. It rides on the pane
entry because a pane's `cmd` and `agent` already do and change as often: a program turning a mode on or
off re-sends the entry through `herd.patch`, and the field is replaced whole.

- **Absent is not all-off, and it is permanent.** Only a node that owns the program's bytes can say:
  a native session (docs/17) reads them off its own emulator, which starts with `alt_scroll` on as
  xterm-likes do. herdr consumes the program's mode sets and re-emits none of them, on its observe
  stream or any other surface (probe #292, #293, #686), so **a herdr pane never carries `modes`**,
  and neither does a pane served by a node that predates it. A client without `modes` keeps
  choosing by `agent` and `cmd`; an older node behind a hub is the ordinary case.
- **Only while a job is running.** A program that dies with mouse tracking on leaves it set, and the
  prompt it left behind has asked for nothing, so a native pane whose foreground job the node cannot
  name has no `modes` (probe #688).
- **`alt_screen` is `?1049` alone**: a native session's emulator does not track `?47` or `?1047`
  (probe #687).
- **What a client does with it.** A mouse mode with SGR encoding is a wheel report a notch (and a
  button-1 report for a click); the alternate screen with `alt_scroll` is cursor keys; anything else is
  nothing, whatever the agent. A mouse mode without SGR is sent nothing: the legacy form stops at
  column 223 and no program measured needs it. `app_cursor` is carried and not yet followed, because
  the application form moved `less` where the normal one moved nothing (probe #390). The agent
  only sets how many rows a report moves: Claude ramps, muffit moves three, anything else one.

**`program` is what the pane's programs reported over `OSC 7501`** ([docs/24](./24-program-status.md)),
on a native session only: herdr answers no `OSC 7501;?` (probe #611). `agent_status` is still the
one word a client draws, folded from the records: `blocked` anywhere, else `working` anywhere, else
the root's own `done`/`idle`. It has no `error` word, because an older client draws an unknown status
blank, so a session whose records fold to `error` is `idle` there and says so with `program_error:
true` and `program_msg`.

- `program` lists the records most urgent first (blocked, working, error, done, idle; newest first
  within one), at most 32 of the up to 256 the node holds, and is absent while the root record is the
  only one. Each row is `id` (the slash path; `""` for the root), `state` (`idle`, `working`,
  `blocked`, `done`, `error`), and, each absent when unset, `kind` (`permission`, `question`,
  `auth`; only on `blocked`), `progress` (0–100; only on `working`/`blocked`), `app` (the nearest
  ancestor's, the record's own first), `title` and `msg` (decoded text with no control characters,
  untrusted: draw it as text, never markup).
- Claude Code reports each subagent as a record of its own and its permissions on the root (probe
  #690), so a running subagent keeps a session `working`.
- `program_progress` is the `progress` of the record the status folds to, while that record is
  `working`; it is the one way a root record's progress reaches a client, since `program` is absent
  while the root is all there is.
- The client marks `program_error` with the warning corner on the herd row and a "Failed" status in
  the pane header (`program_msg` on hover or a long press), draws `program_progress` as a hairline
  along the bottom of the row and the header, and lists `program` under Programs in the pane's
  actions (and on a long press of an upright phone's status mark).

### `styles` — append-only style table, per connection
```jsonc
{ "t": "styles", "from": 12,
  "styles": [ { "fg": {"k":"r","v":[255,120,0]}, "bg": {"k":"d"},
                "bold": true, "underline": true } ] }
```
`fg`/`bg` are `{"k":"d"}` default, `{"k":"i","v":n}` indexed 0–255, or `{"k":"r","v":[r,g,b]}`.
Boolean attributes are omitted when false: `bold dim italic underline blink reverse strike hidden`.
`ul` is the underline's own colour (SGR 58) in the same shape as `fg`, omitted when it is the text's.
Style `0` is always the default pen. Ids are stable for the life of the connection.

**`cols` is the pane's real PTY width, which is not always its layout rect.** In a *headless*
session — what the plugin and the systemd unit both produce — the PTY does not follow the rect: a
split halves the rect and leaves the PTY alone (probe #68), and even unsplit the rect is a column
wider (#69). The node measures the width from `pane.read` rather than trusting the rect (#84/#85),
and `grid.reset.cols` always carries that measurement.

**`herd.panes[].cols` is therefore optional and is omitted when nothing has measured it.** A width
is proved by a soft wrap, and a pane nobody is watching has produced no proof — so an unwatched
pane carries no `cols` at all rather than the rect, which is a width no row was ever wrapped at
(measured: rect 47, PTY 93). A client shows the width it is given and shows nothing when there is
none; it never derives geometry of its own and never falls back to the rect. `rows` is always
present, because herdr reports the PTY's own viewport.

**`has_conversation` is "a transcript for this pane resolves", not "this harness has an
adapter".** A `claude` started a minute ago has written nothing yet, and a pane that claimed a
conversation it could not produce opened on a blank Conversation view whose `convo.load` answered
`not_found`. It can still never outrun `hello.caps.conversation`: a node with no adapter for a
harness resolves nothing for it.

**`converses` is the other half — "this node has an adapter for what this pane is running" — and
it is what a client offers the view on.** The two are separate questions and a client needs both.
Deriving `has_conversation` from the harness promised a page that did not exist; gating the *view*
on `has_conversation` cost the opposite mistake, hiding the conversation for the whole gap between
a session opening and its first prompt landing — which is exactly the session somebody is about to
talk to. So: offer the view on `converses`, expect content on `has_conversation`, and draw an empty
transcript that says it is empty in between. Additive and defaulted `false`, so a client that has
never heard of it falls back to `has_conversation` and behaves as it did.

**`watchers` is how many viewers the node is streaming this pane to, and it is omitted at 0 and
at 1.** A phone and the person at the desk could type into the same terminal with no sign of each
other; this is the sign. The common case is one viewer and costs nothing on the wire, so a client
reads an absent field as *just me* and must not distinguish absent from `1`.

It means **open, not typing.** A viewer is somebody with the pane on screen — nothing here knows
whether anyone's hands are on the keys, and a client must not say they are.

**It is a floor, never a headcount, and it never over-counts.** Three things it does not see:

- **The operator at the desk.** These are Kampr viewers. Somebody sitting at the herdr session
  itself is not one of them and is never counted.
- **Everyone behind a hub.** A mesh-relayed pane is watched through one `watch` per pane however
  many clients sit behind the hub, so a peer's pane carries **the peer's own number** — its local
  viewers plus one for the whole hub — and the hub republishes it unchanged. Two phones on a hub
  looking at the same peer pane are one viewer in that number.
- **A client that has not watched yet.** The count is of live `watch`es, so the `herd` a client
  receives on connect reflects the world *before* its own watch. Joining a pane somebody else has
  open produces a `herd.patch` a moment later; the opening `herd` is not where the badge comes
  from.

Under-counting is deliberate. A phone that claims company when there is none has told a lie about
a terminal, and there is no reading of this field that recovers from that.

**`panes[].detail` is why this pane has no picture, and it is absent whenever it has one.** The
pane-level twin of `nodes[].detail`, in the operator's own words, for the state that is neither
"the herd is up" nor "the herd is down".

A node reaches Herdr **two** ways and can have exactly one of them working: a socket for the
model, and a spawned `herdr terminal session observe` for the screens. A node whose PATH has lost
the binary serves a correct herd, accepts input, answers every health check — and streams nothing.
Every symptom points at the half that works. What that looked like on a phone was a blank grid
with a flashing cursor, in every pane, for ever, on two of three machines for months (probe #233).

- **It is a state, not an event.** The supervisor behind it retries for ever, so the field clears
  itself the moment a pane can paint again — a `herd.patch` with the entry and no `detail`. A
  client renders it for as long as it is there and takes it down when it goes.
- **It is node-scoped even though it rides on panes.** A spawn that fails is the configured binary
  missing or not executable, which no pane can cause and no pane can fix, so every pane of that
  node carries the same reason rather than only the one somebody happened to open.
- **A pane with no `detail` is not a pane with a picture.** An empty pane is an ordinary thing — a
  brand-new workspace's really is nearly blank (probe #212) — and this field never says so.
- **Additive.** A client that has never heard of it behaves exactly as it does today, and the
  arrival is announced on the frame it already understands: `error{stream_unavailable}`.

**No `grid.reset` is sent for a pane in this state.** The geometry is a promise that rows are
coming, and it is made *after* the stream exists rather than before — a client that has been told
`74×30` has laid out a grid, drawn the caret and started waiting.

### `grid.reset` — full repaint; drop any prior state for this pane
```jsonc
{ "t": "grid.reset", "pane": "01J.../w3:p2", "cols": 74, "rows": 30,
  "rows_data": [ /* RowDiff */ ],
  "cursor": { "col": 37, "row": 9, "visible": true },
  "links": [ "https://herdr.dev" ] }
```

### `grid.patch` — only the rows that changed
```jsonc
{ "t": "grid.patch", "pane": "01J.../w3:p2",
  "rows": [ { "row": 9, "runs": [ {"s": 0, "x": "❯ 1. "}, {"s": 4, "x": "Yes"} ] } ],
  "cursor": { "col": 5, "row": 10, "visible": true },
  "links": [ "https://herdr.dev" ] }        // delta only, appended to the pane's table
```

**RowDiff** is `{ "row": <u32>, "runs": [ Run ] }`; **Run** is `{ "s": <style_id>, "x": "<text>",
"l": <link_id?>, "w": <1|2?>, "m": [ "<marks>" ]? }`. Runs are contiguous from column 0 and cover
the full row width; trailing default cells may be omitted, and the client pads with blanks.

`row` is `u32`, not `u16`: on `grid.*` it is a viewport row, but on `scrollback` it is an absolute
ring index, and a deep ring overflows 16 bits.

**`w` is columns per character in `x` — 1 or 2, omitted when 1 — and it is the only thing that
makes a row's columns countable.** A double-width glyph occupies two columns, in herdr's cell
model and therefore in the node's: herdr advances two columns for one and addresses the next glyph
at col+2 (probe #210). A row's width is `Σ codepoints(x) × w`, **not** the length of the joined
text, and the second column of a wide glyph carries the lead's style and link so a background or an
underline spans the whole glyph.

Three consequences a client has to implement, not derive:

- **Count code points, not UTF-16 units.** An astral glyph is one cell. A `CharArray` puts its two
  surrogate halves in two cells and renders neither.
- **The column after a wide glyph belongs to that glyph.** Hit testing, selection ends, the caret
  and the offset a link detector is given all resolve to the *lead* column, or they are a glyph
  out. Column and string offset are two coordinates and stop agreeing here.
- **`x` is exactly one code point per cell.** That is why the width rides on a field rather than
  on a sentinel character in the run — nothing has to remember to strip anything — and it is the
  rule `m` exists to protect. For a cell wearing nothing, which is nearly all of them, `x` is also
  exactly the text on screen.

A run breaks on a width change as it does on a style change, so `AB日本語CD` is three runs.

**`m` is what each cell of the run is wearing on top of its base, and it is why `x` can stay one
code point per cell.** A cell is a grapheme, not a code point: herdr keeps a combining mark, a ZWJ
and a variation selector on the base they belong to and addresses the next glyph at base + the
*cluster's* width (probe #223). Putting the whole cluster in `x` would break the one thing that
makes a row countable, so the marks travel beside the text instead:

```jsonc
{ "s": 0, "x": "rese", "m": ["", "\u0301", "", "\u0301"] }   // ré-su-mé, four cells, four columns
{ "s": 0, "x": "\ud83d\udc68", "w": 2, "m": ["\u200d\ud83d\udc69\u200d\ud83d\udc67"] }  // one family, two columns
```

- **One entry per cell, by position, and the list is truncated after the last marked cell.** An
  entry is `""` where a cell wears nothing, and a run with no marked cell at all omits `m`
  entirely — which is nearly every run, so the field costs nothing in the common case.
- **`m` never changes the arithmetic.** A row is still `Σ codepoints(x) × w` columns wide, a run
  still breaks only on style, link and width, and a marked cell never splits a run.
- **It is additive.** A client that has never heard of `m` renders the bases it already rendered,
  with the columns where they were — which is exactly the behaviour of every node before this
  field existed. Nothing about `x`, `w` or `s` was reinterpreted.
- **The tail column of a wide cluster carries no marks.** They belong to the lead, and a client
  that read both halves would draw them twice.
- **Copy, find and link detection read `x` *and* `m`.** `x` alone is the bases; the text on screen
  is each cell's base followed by its marks. A client that already keeps a cell buffer has both.

**What the node clusters.** A cell is a UAX #29 extended grapheme cluster, because herdr's is.
Measured against the column herdr wraps a string at on a 93-column pane: Devanagari
`\u0915\u094d\u0937` moves to the next row whole while the same shape in Tamil splits, which is
GB9c to the letter and not something a handful of hand-written rules reach (#225). So zero-width
code points join the cell to their left, and so do a spacing mark, the character after a prepend,
a skin-tone modifier, a conjoining jamo block however many lead jamo it stacks, the second of a
flag's two regional indicators, and a pictograph after a ZWJ — but **only** a pictograph:
`X\u200dY` is two cells and so is `\u65e5\u200d\u672c`, exactly as herdr leaves them. A mark
printed with no cell to its left is dropped, as herdr drops it, and so is a zero-width space,
which is not a mark and has nothing to ride on.

**The column count is herdr's, not `unicode-width`'s.** A cluster spends `min(width, 2)` columns,
and a cluster that starts with a regional indicator spends **2** whether or not it found its pair.
Both diverge from `unicode-width` 0.2.2 and both were measured (#226, #227): `\u1100\u1100` sums
to 4 columns and herdr spends 2, three prepends before a digit sum to 4 and herdr spends 2, and a
lone `\U0001f1eb` sums to 1 where herdr spends the 2 a whole flag gets. A variation selector that
widens its base to two columns takes the second column with it, the same way.

**What is still out, and why it is unreachable rather than unfixed.** Herdr discards a cluster it
cannot attach to anything — a bare jungseong or jongseong jamo, a choseong or jungseong filler,
`A\ufe0f`, `e\ufe0e`, a leading combining mark — before it ever reaches the node, so the node
keeps some of those where herdr would have dropped them. No herdr frame and no `pane.read` can
carry one, so nothing on the wire can show the difference. Two more, same reason: herdr renders a
cluster it has no glyph for as blank cells in its `observe` frames, so a live grid can show `AB  CD`
where scrollback shows the jamo — the columns agree, the content is herdr's to lose, not the
node's. And a cluster that grows into a second column while it is already sitting in the row's
last column stays one column wide instead of moving to the next row whole; herdr wraps it, but
herdr also wraps every row before the node ever parses it, so the node is never handed that shape.

**`links` may appear on `grid.patch` as well as `grid.reset`, and the two carry different things.**
A hyperlink can first be seen mid-stream, so a client that only reads `links` from `grid.reset` will
render link ids it was never given. But the two messages are not the same shape:

- **`grid.reset` carries the whole table.** Replace the pane's table with it.
- **`grid.patch` carries only the suffix** — the entries discovered since the last message. Append it.

Ids are indices into the resulting table. Treating a reset as an append is not a cosmetic bug: after
the second reset every id is off by the length of the previous table, so links silently resolve to
the **wrong URL** rather than failing visibly.

Measured compression against per-cell JSON: **61×** at 124×50 with 49 distinct pens (4,205 vs
257,985 bytes) and **44×** at 74×30 with light colour (1,769 vs 78,471). The ratio holds; the
absolute size scales with how much colour is on screen.

### `scrollback` — history above the viewport, oldest first
```jsonc
{ "t": "scrollback", "pane": "01J.../w3:p2", "from_top": 0,
  "rows": [ /* RowDiff, row = absolute index from the top of the node's ring */ ],
  "total_rows": 171, "complete": true, "capped": false, "era": 0 }
// total_rows is a DEPTH, not a highest index: the ring spans from_top .. from_top + total_rows.
// era names the run of rows this document belongs to. Additive; omitted while it is zero.
```
Only sent for panes with `scrollback_rows > 0`. Sourced from `pane.read recent format=ansi` and run
through the same emulator, so styling matches the live grid. Agent panes never have this — their
history is the conversation.

**Scrollback is delivered as one document then tails.** The first `scrollback` after a `watch` carries
what the node holds; as the ring grows under a live watcher, further `scrollback` messages carry only
rows above what was already sent, keyed on absolute row index. A client appends by index and never
assumes a message is the whole ring.

**`era` is the only thing that tells a refill from a tail, and the indices actively lie.** A ring
the node discards advances its base past every row it dropped, so what comes back lands *exactly*
on the client's own end — the shape of an ordinary tail. That is not a corner case: a harness on the
alternate screen takes herdr's ring away and gives the same rows back (#244, #438), and the node
drops them while it holds the screen, so one Claude session re-delivers the whole pre-harness shell
era twice — measured at 162 rows in and 164 out of one cycle, on one socket, in probe #498. Read as
growth it is one whole ring of rows that the pane never produced: the phone client carried a parked
reader up by every one of them, into the era it had just been handed, which the operator saw as
quitting Claude and landing in a `top` they had run before it.

So **a document whose `era` is not the era of the rows a client holds replaces them**: throw them
away, take this document as the whole ring, and do not count its rows as output that has just
scrolled off. Growth never moves it and neither does trimming — a trimmed row keeps its index —
so a client that sees the same era goes on appending by index exactly as before. Absent is era `0`,
which is what a node that predates the field and a pane whose ring has never restarted both mean.

**A backpressure purge must never drop a `scrollback` or `styles` message.** History is append-only
and nothing repairs a hole in it, and a purged style entry orphans runs that survive. Only
`grid.reset` and `grid.patch` are purgeable — the reset that follows a purge restores them both.

**There is no `scrollback.load`, deliberately.** Herdr caps a scrollback read at **1000 lines** and
`pane.read` has no offset parameter (probe #51), so a client cannot page further back and neither can
the node — asking again just returns the same newest 1000. What the node *can* do is accumulate: while
it is watching, successive reads overlap, so it stitches them into a ring that grows past the cap.
History that scrolled away before the node started watching is unreachable, and `capped: true` says
so rather than pretending the top of the ring is the top of history.

**On a gap the node refetches the missing rows, and discards only when it cannot.** If output
outruns the poll — more than 1000 rows between reads — the new read shares no rows with the ring.
The node knows *where* each read starts in herdr's own history (probe #519), so it names the missing
span by position rather than inferring it, fetches it in one call and splices it in.

Nothing about that reaches a client: `from_top`, `total_rows` and `capped` mean exactly what they
meant, and a repaired ring simply has more rows and `complete: true`. The one visible difference is
that **refilled rows carry no colour** — the only method that addresses history by row returns plain
text (probe #510) — so a repaired span renders unstyled. It is a loss of styling on rows that would
otherwise not exist at all.

**The discard is still the floor.** herdr's row numbers are positions in its current ring rather
than identities: a retention trim renumbers them wholesale and says nothing about how far (#520). So
the fetched rows are spliced only when eight of them demonstrably continue the ring's own tail, and
a refusal falls back to dropping the old rows, advancing `from_top` by their count so absolute
indices stay true, and setting `capped`.

- **The node also polls adaptively**, faster while a pane is producing output, so gaps stay rare
  rather than being routine. Refetching is the recovery; adaptive polling is what keeps it from
  being needed often.
- **No wire change was required after all.** This was reserved for a per-segment `from_top` or a gap
  sentinel row; refilling the hole means there is no hole left to describe.

A **width change** restarts the ring for a different reason: every stored row was wrapped at the old
width, so nothing older can be trusted to line up. Same restart, distinct cause, and the log says
which happened.

### `convo` / `convo.turn` — transcript-derived, agent panes only
```jsonc
{ "t": "convo", "pane": "01J.../w3:p2", "cursor": "opaque", "more": true,
  "turns": [ { "id": "t_812", "role": "assistant", "at": "2026-08-20T13:41:55Z",
               "blocks": [ { "b": "md", "text": "Six, and they are…\n\n| Key | … |" },
                           { "b": "tool", "name": "Bash", "summary": "probe key grammar",
                             "lines": 48, "state": "done" },
                           { "b": "code", "lang": "bash", "text": "herdr key list" },
                           { "b": "code", "text": "Home\nEnd\nPageUp\n…", "role": "output" } ] } ] }
```
`b` is `md` | `code` | `tool` | `diff`. Markdown is passed through verbatim — the **client** renders
it, so tables stay tables. A `diff` block carries `text` and an optional `path`. `cursor` is
**absent** when there is nothing further back to ask for, which is not the same as `more: false`.

`role` is `user` | `assistant`, and `user` means **a person typed this**. Every harness writes some
of its own text into a user record — a background agent finishing, a slash command's envelope, the
environment block codex opens a session with — and across every transcript on this machine that is
45% of what claude files under a user role ([#286](./03-probe-log.md)). A node strips those before
it serves a turn and drops a turn that was nothing else, because a client has no way to tell them
apart and two things break if it tries: the reader is told they said something they did not, and a
view that groups an exchange between one prompt and the next cuts an answer in half wherever a
notification landed in the middle of it.

`kind` is optional and absent on an ordinary turn. Its one value today is `compact`: the harness's
own summary of the conversation it then dropped, which `/compact` writes back into the transcript
as a **user** record with nothing but an `isCompactSummary` flag to separate it from a prompt
([#259](./03-probe-log.md)). It is *not* a third `role` — an installed client that has never heard
of the field must go on reading the turn exactly as it read it before, and a `role` it cannot
recognise is not something it can render. A client that does read the field names the summary as
one instead of as the operator, and draws it **shut by default** with a header that opens it: it is
worth keeping and it is not worth a screenful.

`at` is the harness's own stamp, copied through. It is optional, and where it is present it is
**RFC 3339 with an explicit zone** — every adapter in tree writes UTC and says so with a `Z`
([#285](./03-probe-log.md)), which is what lets a client draw it as a time of day in the reader's
own zone rather than as an age. A node adding an adapter must keep that: a stamp with no offset is
a floating local time, and the only honest reading of one is an elapsed time. Clients must treat
the zone as part of the value and must not assume UTC when it is absent.

#### `fresh` — this page replaces, it does not merge

A page **merges by id**: turns whose ids the client already holds are replaced in place, and each
turn it does not hold goes **where the page puts it** — after the last id the page and the client
have in common, before the next one. When they share nothing at all, the page is prepended whole.
That is what lets `convo.load` page backwards through one transcript. It is also what leaves a
conversation the pane has *left* sitting underneath the one it moved to, because the new
transcript's ids match nothing.

Unconditional prepending was the older rule, and clients that still do it are on real phones. It is
correct for `convo.load`, which pages backwards, and wrong for a transcript re-read after its pump
was restarted, which pages forwards: the turns the client is missing are then the *newest* ones and
every one of them lands at the top of a conversation that is scrolled to the bottom — never seen,
and never revisited, because the node has recorded them as delivered. **A node must therefore never
send a merging page carrying a turn newer than what the client holds.** Where the node knows the
client is already showing this transcript, the turns go out as `convo.turn`, which appends; where
the overlap is gone entirely, the page says `fresh`.

Where the node knows what a client is holding it takes the old turns off by name — a `convo.turn`
carrying their ids and no blocks, exactly as a live preview is retired. There are cases where it
cannot: a client that reconnects arrives on a socket the node has no history for, and a node that
restarted has no history for anybody. Then the page says so.

```jsonc
{ "t": "convo", "pane": "01J.../w3:p2", "fresh": true, "cursor": "opaque", "more": true, "turns": [ … ] }
```

- **`fresh: true`** — *drop every turn you hold for this pane, then apply this page.* It is the
  pane's whole conversation as far back as one page reaches; `more`/`cursor` still page further.
- **Absent or `false`** — merge, as before. Every page `convo.load` answers with is one of these:
  they are older slices of the transcript already on the screen.

A pane whose harness has written nothing since it started, whose session marker is gone because
it is closing ([#664](./03-probe-log.md)), or that runs no harness at all, is sent `fresh: true`
with `turns: []` and no `cursor` once per pump. A sticky harness between tools is the exception:
finding nothing there says nothing. Without it a client that
reconnected after an agent was quit and run again keeps the run before on screen, because there is
no first page of the new one to replace it until the first prompt is written.

**Additive.** A client that has never heard of the field merges, which is what every build did
before it — including the case this field exists for, so an older phone is no worse off than it is
today. A hub relaying a peer's pane sets it on the **first** page it hands each client for that
pane, because only that hop knows which of its clients has been sent one; a `fresh` the peer set is
never cleared.

#### `att` — an attachment's header, never its bytes

An `md` block may carry an optional `att`. It is **additive**: the `text` beside it is the marker an
installed client already renders — `[image · png]` — so a client that has never heard of the field
goes on showing exactly what it shows today.

```jsonc
{ "b": "md", "text": "[image · png]",
  "att": { "id": "opaque", "kind": "image", "mime": "image/png", "bytes": 52831, "name": "shot.png" } }
```

- **`id`** is required and opaque. It is minted by the node that served the turn and it resolves at
  the route below, on **that** node and for **that** pane. Do not parse it, do not store it as a
  permanent handle, and expect it to stop resolving: it names a record in a transcript, and a pane
  that moves to a different transcript takes every id with it. An id whose record has since been
  rewritten answers `404`, not different bytes — the size the header quoted is carried inside the
  id and checked against what comes back. A client that wants the picture *after* that has happened
  builds an id of its own from the path the tool call named; see "A second id form" below.
- **`kind`** is an **open string**. `image` and `file` are the two a node yields today. A client that
  does not recognise one must treat it as a file and offer a download — never drop the block — so a
  later `video` needs no protocol change and no client release.
- **`mime`, `bytes`, `name`** are optional and are **absent when the source did not carry them**, not
  empty. A pasted screenshot has no filename and no dimensions; the media type is all there is
  (probe #248). `bytes` is the exact decoded length, computed from the record's own base64 — Claude's
  `originalSize` beside it is the size of the *file it read*, which disagrees with what is in the
  record 300 times out of 499 (#249).

**The bytes never travel on this websocket, and that is the point.** The same socket is carrying live
terminal frames for every pane the client is watching, and the largest single attachment measured is
**2.22 MB in one record** (#247). Pushing that down the socket head-of-lines every pane on the
connection for as long as a phone link takes to drain it — for a screenshot the operator may never
open. So the header goes on the wire, the operator decides, and the bytes come over HTTP once.

#### `GET /api/attachment/{pane}/{id}` — the bytes

Authorised exactly like every other `/api/*` route: a device token in `Authorization: Bearer …`.
There is no second way in, and **a read-only device may fetch one** — looking at a screenshot
somebody pasted into an agent session is reading.

A pane id is `<node_id>/<local>` and the slash is sent **literally, not percent-encoded**, so the
path is three segments and not two:

```
GET /api/attachment/01JNODE/w3:p2/att-7f3
```

Exactly three. A path of any other shape is refused rather than guessed at, because guessing wrong
about which part is the pane anchors every check below on the wrong pane.

```
200  Content-Type: image/png
     Content-Length: 52831
     Content-Disposition: inline                       // attachment; filename="…" for anything else
     Cache-Control: no-store
404  { "error": "no such attachment" }
413  { "error": "this attachment is larger than the node will serve" }
```

- **`404` is one answer on purpose.** An id that escapes the transcript root, one for a different
  pane's transcript, one whose record has since been rewritten and one that was never valid are not
  distinguishable from outside.
- **A `200` always has a body.** An attachment with no bytes in it is a `404`; there is no such
  thing here as an empty success.
- **The recorded media type decides what the node shows, never what the node *is*.** It is a string
  an agent wrote into a file, so it is served back only from a list of types the node is willing to
  render inline; anything else — `text/html`, `image/svg+xml` — becomes `application/octet-stream`
  with an `attachment` disposition. The list is `image/png`, `image/jpeg`, `image/gif`,
  `image/webp`, `image/avif`, `image/bmp`, `image/x-icon`, `audio/wav`, `audio/mpeg`, `audio/mp4`,
  `audio/ogg`, `audio/flac`, `audio/aiff`, `video/mp4`, `video/webm` and `video/quicktime`. A media
  container is read by a media decoder and nothing else: it names no origin, carries no script and
  is never promoted to HTML. SVG is deliberately not on that list: it is a scriptable document
  wearing an image's name. A client asks the device's own decoder before it plays a type, so
  `video/quicktime` on a browser that cannot play it is a download.
- **When the record names no media type at all, `Content-Type` is answered from the bytes.** A paste
  may carry none (#248), a file on disk has only its extension, and `Content-Type` is what a client
  names a saved file from. The sniff can only ever produce a type off the same list, so it widens
  what is shown without widening what is trusted — and a media type the record *did* name is never
  second-guessed. Ogg, ISO BMFF and EBML are families, so none is typed from its container alone:
  Ogg needs a Vorbis or Opus codec name (Theora is never typed), ISO BMFF needs a major brand on an
  allowlist (`M4A ` → `audio/mp4`, `avif` → `image/avif`, `qt  ` → `video/quicktime`, and `isom`,
  `iso2`, `iso4`, `iso5`, `iso6`, `mp41`, `mp42`, `avc1`, `dash`, `M4V `, `M4VP`, `MSNV`, `f4v ` →
  `video/mp4`; HEIC, camera raws and 3GPP are none of these), and EBML needs the DocType `webm`
  (`matroska` is not typed).
- **The ceiling is 8 MiB decoded**, read off the record's base64 *before* anything is allocated, so a
  record claiming a gigabyte costs a comparison. It is between three and four times the largest
  attachment ever measured (#247).
- **A pane on another node is served from the peer that owns it, over the link that peer dialled.**
  The hub has no inbound path to a peer ([ADR 0007](./adr/0007-peers-dial-outbound-to-a-hub.md)), so
  it cannot fetch this over HTTP; it asks on the mesh link instead and streams the answer back. The
  response is the same shape a local one has, including the ceiling and the single `404`, and the
  `Content-Type` is the **hub's** decision from the same allowlist — a peer that recorded
  `text/html` gets `application/octet-stream` here too.
- **A hub advertises the attachment only while it can serve it.** It strips every `att` off the
  `convo` and `convo.turn` messages it relays for a peer's pane whenever that peer is offline,
  unknown to this hub, or running a build whose `hello` does not claim `attachments` in its
  `caps` — leaving the image marker's text and no button. A client attached to the peer directly
  always gets both.

#### A terminal picture: the `img` form

A program in a Kampr session that draws with kitty's graphics protocol leaves placeholder cells in
the grid: `x` is `U+10EEEE`, `m` holds the row and column diacritics, and the style's `fg` names
the image ([docs/32](./32-terminal-images.md)). The picture behind one is fetched here:

```
id = base64url-no-pad( "img" U+001F <image id in decimal> )
200  Content-Type: image/png
     X-Kampr-Cells: 17x8          the placement's box, columns x rows
```

- **It carries the record gate**, so a read-only device may fetch one: it is what the pane shows.
- **`404`** is a picture the program freed, one the session never had, and a pane on a node or hub
  older than this form. A client draws the cells blank and does not ask again until the pane's next
  `grid.reset`.
- **Over the mesh** the peer adds `"cells": [17, 8]` to `att.open`, and the hub answers with the same
  header.
- **`"imgsrc"`** in place of `"img"` asks for what the picture was drawn from: a paste this node
  still keeps that the picture is a thumbnail of, served as that file (any image type, no
  `X-Kampr-Cells`), or else the picture itself as above. It is what a tap on a picture opens.

#### A second id form: a path on the node's filesystem

An `att.id` minted by a node names a **record** in a transcript, and that is what stops resolving
when the transcript is rewritten under it — the picture is still on disk, and the id for it is not.
So the route also answers a second form of id, and **a client builds this one itself**: it saw a
path in a tool call and wants what is at it.

```
id = base64url-no-pad( "file" U+001F <absolute path> )
```

`U+001F` is the same unit separator the record form has always used, and `base64url-no-pad` is the
same alphabet — an id is still one path segment with nothing in it a URL minds. Nothing else is
tagged: the record form is five separator-delimited fields and has been since the first build that
minted one, so the **number of fields** is what tells them apart and every id an installed client is
holding decodes to exactly what it decoded to before. This is additive in the direction that
matters, too: a node older than this feature answers `404` for a file id, which is what a client
must already handle.

```jsonc
// "/var/lib/kampr/shot.png"
"ZmlsZR8vdmFyL2xpYi9rYW1wci9zaG90LnBuZw"
// "~/shot.png" — resolved against the serving node's home, see below
"ZmlsZR9-L3Nob3QucG5n"
```

- **Only a device that may send input may ask for one**, and a read-only device gets the ordinary
  `403 this device is read-only` with an audit line. The reasoning is the whole of the security
  argument here: a device that can type into a terminal can already `cat` any file the node's user
  can read, so a path read is no escalation *for it* — and it is a real one for a device you
  half-trust with a screen, whose whole point is that it cannot reach `~/.ssh/id_rsa`. The refusal
  is decided from the id's own shape, before anything on disk is looked at, so it says nothing
  about the path. **The record form keeps its looser gate**: a read-only device may still fetch a
  screenshot out of a transcript.
- **A leading `~/` resolves against the node's own home**, and only a leading one. Agents write
  `~/screenshot.png` and `~/dev/x/plot.png` constantly and those are the paths a person taps, so
  `~/` and a bare `~` are expanded before anything else is decided. **`~user/x` is not** — guessing
  at another account's home would hand over a different user's files under a gate that reasoned
  about this one, so it falls through as a relative path and is refused. A `~` anywhere but the
  first character is an ordinary character in a filename: `/tmp/a~b` is served as itself. The
  separators straight after `~` belong to the prefix, so `~//etc/hosts` is the home's own file and
  never `/etc/hosts`. The home is the node's configured journals home — the *operator's*, not the
  process's, on a node running as a service user — and a node with no home at all resolves `~/x`
  to nothing and refuses it.
- **Beyond that gate there is no allowlist and no confinement.** `/etc/hosts` is fine, symlinks are
  followed, and there is no working directory in the question — which is why a **relative path is
  refused** rather than resolved against whatever directory the node happens to have been started
  in. Expansion is never what makes a path absolute: `foo/bar`, `./x` and `../x` are refused
  whatever the home is. A directory, a path that is not there, a fifo, and a file this user cannot
  read are all the same `404`, so the route cannot be used to map the filesystem by response code.
- **Only the node half of the pane in the URL is read**, and it says which node serves the path.
  The local half is ignored, so a client with no pane on a node anchors the request on
  `<node>/_` — `GET /api/attachment/01JNODE/_/<id>`. An id for a node this one does not serve is
  carried over the mesh link exactly as a record id is, and the peer applies the same gate to the
  hub's own device before it reads anything.
- **`kind` and `mime` come off the extension and nowhere else.** A known image extension is
  `kind: "image"` with that type; anything else — including `.svg` and `.html` — is `kind: "file"`
  with no type, which is a download. A file with no extension has its `Content-Type` answered by
  the same sniff a record with no recorded media type gets, so a screenshot written without one
  still renders. `name` is the file's own name.
- **A file is streamed, never held.** It is read off disk a 64 KiB chunk at a time as the response
  body is polled — locally, on the peer's mesh pump as the hub grants credit, and through the hub —
  so no hop holds more than a few chunks whatever the file's size. The only ceiling is a sanity
  bound of **16 GiB** (`413` past it); the record form keeps its 8 MiB.
- **Ranges.** A `file` answer always carries `Accept-Ranges: bytes` and a `Content-Length`.
  `Range: bytes=START-END` (inclusive) or `bytes=START-` is answered `206` with
  `Content-Range: bytes START-END/TOTAL` and the slice's `Content-Length`; an end past the file is
  clamped. A start at or past the end is `416` with `Content-Range: bytes */TOTAL`. Anything else —
  a suffix range, several ranges, an end before the start — is ignored and the whole file is a
  `200`, as RFC 9110 allows. The type is still decided from the file's own head, never from the
  slice. Only `file` honours a range; every other form ignores the header.
- **Never compressed.** A response carrying `Accept-Ranges`/`Content-Range`, and a zip, is exempt
  from the node's gzip/brotli layer: compressing it would make `Content-Range` count bytes the
  client never sees and drop the `Content-Length` a download's progress is drawn from.

#### The other path forms: `diff`, `staged`, `unstaged`, `zip`, `ls`, `repo`, `show`, `commit`, `branch`, `find`, `names`

The same encoding with a different tag, and every one of them is a path form: gated as typing on
the route and on the mesh peer (one predicate, `Source::is_path_form`), routed by node id alone,
`~` expanded the same way, and every refusal — not there, not a directory, not a repository, a
rev that names nothing, an id that does not decode — is the one `404`. Past the ceiling is `413`.
`git` runs as `git -C <dir> --no-optional-locks --literal-pathspecs`, with no pager and no prompt, abandoned after
5 s, its stdout capped at 64 MiB (git's answers are held whole to be typed; a file is not).

| id fields | answer | `Content-Type` |
|---|---|---|
| `diff` ␟ path | `git diff --no-color --no-ext-diff HEAD -- <name>` in the file's directory; no change is `404` | `text/plain; charset=utf-8` |
| `staged` ␟ path | `git diff --no-color --no-ext-diff --cached -- <name>` — index against HEAD; nothing staged is `404` | `text/plain; charset=utf-8` |
| `unstaged` ␟ path | `git diff --no-color --no-ext-diff -- <name>` — worktree against the index; nothing unstaged is `404` | `text/plain; charset=utf-8` |
| any of those three ␟ `w`, `u<lines>` or `w,u<lines>` | that diff ignoring whitespace (`-w`), with that many lines of context (`-U`, up to 100000), or both. With `w` a change of whitespace alone is an empty answer. Only a node naming `git.stage` in `ops` takes it, through a hub as new | `text/plain; charset=utf-8` |
| `zip` ␟ dir | the directory as a zip, built while it is sent (below) | `application/zip`, `Content-Disposition: attachment; filename="<dir>.zip"` |
| `ls` ␟ dir | the directory listing below | `application/json` |
| `repo` ␟ path in a repo | the repository summary below | `application/json` |
| `show` ␟ path ␟ rev | `git show --no-textconv <rev>:./<name>` in the file's directory — the file as it was | an image by extension, else `text/plain; charset=utf-8` when UTF-8 with no NUL, else bytes to download |
| `commit` ␟ repo path ␟ sha | `git show --no-color --no-ext-diff --stat --patch --format=fuller <sha>^{commit}` | `text/plain; charset=utf-8` |
| `commit` ␟ repo path ␟ sha ␟ `w`, `u<lines>` or `w,u<lines>` | that patch, read as a diff is with the same field | `text/plain; charset=utf-8` |
| `branch` ␟ repo path, optionally ␟ the same field | `git diff --stat --patch <base>...HEAD`: everything committed since the branch left its base (docs/33); nothing, or no base, is `404` | `text/plain; charset=utf-8` |
| `find` ␟ base dir ␟ tail | the files below the base whose path ends in the tail (below); none is `404` | `application/json` |
| `names` ␟ base dir ␟ query | the files and directories below the base whose name is like the query (below); none is an empty answer | `application/json` |

- **`rev` is `[0-9A-Za-z_.~^/@{}-]{1,100}` not starting with `-`, `sha` is `[0-9a-f]{4,64}`**, and an
  id with anything else does not decode at all, so neither ever reaches `git`'s argv as an option, a
  pathspec or a second revision. `^{commit}` keeps a sha naming a tree or a blob a refusal.
- A diff is headed `a/` and `b/` with paths from the repository's top whatever git is configured to print, so a
  hunk of one can go back in `git.apply` (docs/33).
- `show`'s path need not exist in the worktree, only its directory: a deleted file is still there at
  `HEAD`.
- The `Content-Type`s in the `text/plain` and `application/json` rows are the node's own words for
  answers it composed. On the mesh they travel as `att.open`'s `kind: "text"` and `mime`, and the
  hub serves exactly those two types for that kind and nothing else a peer claims.

```jsonc
// ls
{ "path": "/home/u/dev/kampr",   // ~ expanded, trailing / and . dropped, not canonicalised
  "parent": "/home/u/dev",       // null at /
  "home": "/home/u",
  "entries": [
    { "name": "src", "kind": "dir", "bytes": null, "mtime": 1730000000, "git": "M" },
    { "name": "link", "kind": "link", "target_kind": "dir", "bytes": null, "mtime": 1730000000, "git": null },
    { "name": "README.md", "kind": "file", "bytes": 4123, "mtime": 1730000000, "git": null }
  ],
  "truncated": false,
  "repo": { "root": "/home/u/dev/kampr", "branch": "main", "head": "8a50ea5",
            "upstream": "origin/main", "ahead": 0, "behind": 2, "changed": 3 } }
```

- `kind` is `dir`, `file`, `link` or `other` (a fifo, a socket, a device), read with `lstat` — nothing
  listed is opened. `target_kind` is on links only: `dir`, `file`, `other`, or `null` when dangling.
- Sorted directories (and links to them) first, then by name ignoring case. Hidden entries are
  included. Past **5000** entries the first 5000 of that order are sent and `truncated` is `true`.
- `git` is one `git status --porcelain=v2 --branch -z -unormal` for the whole repository, matched
  against the listed directory. A file's letter is the worst of its two columns, in the order
  `U D A R C M ?` (a type change is `M`); a directory is `M` when anything beneath it changed, and
  every entry inside an untracked directory is `?`. Ignored files are `null`, and so is everything
  outside a repository, where `repo` is `null` too.
- `repo.changed` counts that status's entries, so an untracked directory is one. `branch` is `null`
  when detached, `head` when there are no commits, `upstream` when none is set; `ahead` and
  `behind` are then `0`.

```jsonc
// repo
{ "root": "/home/u/dev/kampr", "branch": "main", "head": "8a50ea5", "upstream": "origin/main",
  "ahead": 0, "behind": 2,
  "changes": [
    { "path": "client/x.kt", "abs": "/home/u/dev/kampr/client/x.kt", "staged": "M", "unstaged": " ", "orig": null },
    { "path": "b.rs", "abs": "/home/u/dev/kampr/b.rs", "staged": "R", "unstaged": " ", "orig": "a.rs" },
    { "path": "new.txt", "abs": "/home/u/dev/kampr/new.txt", "staged": "?", "unstaged": "?", "orig": null }
  ],
  "added": 41, "removed": 7,       // the lines of all of those, counted as their diffs show them (docs/33)
  "log": [
    { "sha": "8a50ea5…", "short": "8a50ea5", "subject": "kobup: 0.1.127", "author": "Danny", "when": 1730000000 }
  ],
  "branches": [ { "name": "main", "upstream": "origin/main", "current": true } ],   // local, newest commit first, at most 200
  "base": "origin/main",           // what the branch is measured from; absent when there is nothing to
  "remote": true,                  // whether it has one
  "repo": "github.com/dbrain/kampr",   // which repository that is (docs/33); absent where its address does not say
  "doing": "merge",                // or rebase, cherry-pick, revert; absent when none is under way
  "pr": { "number": 7, "url": "https://…", "state": "open", "draft": false } }   // the branch's, by gh; absent when there is none
```

- `added`, `removed`, `branches`, `base`, `remote`, `repo`, `doing`, `pr` and a change's `conflict: true` (absent when it is not in one) are absent
  from an older node.
- `pr` waits 1.5 s for `gh` and is left out of a summary it is too slow for. An answer is kept for a minute, or
  until a push or a pull request made here.
- `changes` is `git status -uall` (every untracked file named), paths relative to `root`, at most
  2000. `staged`/`unstaged` are porcelain v1's X and Y columns: a space for unchanged, `??` for
  untracked, `U` on both for a conflict.
- `log` is the last 50 commits, newest first; empty for a repository with none.

```jsonc
// find — base "/home/u/dev/kampr", tail "kampr-node/src/fs.rs"
{ "matches": ["/home/u/dev/kampr/crates/kampr-node/src/fs.rs"], "truncated": false }
```

- What a client asks when a relative path an agent wrote does not resolve against the pane's
  directory: the agent meant some directory below it, or one it named earlier in the reply. The
  client decides which bases to ask about and which match to open; the node only searches.
- **The tail is plain relative segments**: no leading `/` or `~`, no empty, `.` or `..` segment, no
  control character, at most 1024 bytes. Anything else does not decode. A match ends in the tail on
  **whole segments**, so `x/a.rs` matches `src/x/a.rs` and never `src/notx/a.rs`.
- The base is expanded like every other form and must be a directory. Inside a repository the
  candidates are `git ls-files -z --cached --others --exclude-standard` run in the base, so an
  ignored file is never a match. Outside one — or where that lists nothing — the base is walked
  breadth first, skipping every hidden directory, `node_modules`, `target` and `build`, following
  no link, at most 12 levels deep and 50 000 entries; a walk cut short sets `truncated`.
- Matches are absolute, sorted by **fewest segments, then by name**, and at most **20** are sent;
  `truncated` is `true` when there were more.

```jsonc
// names — base "/home/u/dev/kampr", query "fs"
{ "matches": [ { "path": "/home/u/dev/kampr/crates/kampr-node/src/fs.rs", "dir": false } ],
  "truncated": false, "indexed": 2244, "cut": false }
```

- The file browser's search. **No match is `200` with empty `matches`**, so a `404` means only that
  the base is not a directory or the node predates the form; the client says it cannot search.
- The query is 1–256 bytes with no control character and not blank; it is trimmed and matched
  ignoring case. Without a `/` it is matched against each **name**: exact, then prefix, then
  substring, then its characters in order. With a `/` it is a substring of the path relative to
  the base. Ties go to fewer segments, then the shorter path, then by path. At most **50** are
  sent; `truncated` is `true` when more matched.
- The candidates are an **index of the base**, files and directories: `git ls-files` as `find` runs
  it, with every directory above a listed file added; outside a repository a breadth-first walk
  that skips hidden directories, `node_modules`, `target` and `build` (none of them listed either)
  and follows no link. At most 16 levels and **200 000** entries; `cut` is `true` when that bound
  stopped it and `indexed` is how many it holds.
- The index is held in memory for **45 s** for the four most recent bases, so each keystroke of a
  search scans memory rather than the disk. Something written in that window may not be found yet.

```
200  Content-Type: application/zip
     Content-Disposition: attachment; filename="kampr.zip"
     Transfer-Encoding: chunked                          // no Content-Length: nobody knows it yet
```

- `zip` streams: entries are deflated and written as they are read, each followed by a data
  descriptor (`ZipWriter::new_stream`, which never seeks), so nothing is staged on disk and the
  node holds a chunk and a two-chunk read-ahead whatever the directory's size. There is no size
  cap and no `Content-Length`; a failure part way ends the body short rather than finishing it.
- Entries are named relative to the directory, depth first in name order; directories appear as
  `name/` entries, so an empty one survives. **No symlink is followed** — not out of the directory
  and not within it. Fifos, sockets, devices and anything this user cannot open are left out.
  A path that is not a directory is the one `404`.

#### `POST /api/attachment/{pane}/{id}` and `GET /api/stream/{ticket}` — a stream ticket

An `<audio>` or `<video>` element, and Android's `MediaPlayer`, fetch a URL and cannot send an
`Authorization` header. Without a way round that a client has to download a whole recording into
memory before a second of it plays. A stream ticket is that way round: a URL that stands in for one
device's token and one locator.

```
POST /api/attachment/01JNODE/w3:p2/<id>        Authorization: Bearer …
200  Cache-Control: no-store
     { "ticket": "q3L…43 characters of base64url…" }
401  { "error": "no device token" }                 // or not authorised, as every /api/* route
403  { "error": "this device is read-only" }        // a path form, from a read-only device
404  { "error": "no such attachment" }              // a locator that is not exactly three segments

GET /api/stream/<ticket>                         // no Authorization header
```

- **The `POST` takes the same locator the `GET` does** and is gated as the `GET` is, from the
  locator's shape alone: a malformed one is the `404`, and a path form from a read-only device is
  the same audited `403`. **It reads nothing.** Whether the file exists is answered by the stream
  request, so a ticket for a path that is not there is minted and then serves the one `404`. It is a
  non-`GET`, so it passes the same-origin gate.
- **`GET /api/stream/{ticket}` answers exactly what `GET /api/attachment/{locator}` would** for the
  device that minted it — the same headers, the same `Range` → `206` on a `file` form, the same
  mesh relay for a peer's pane, the same `404`. Both routes run one implementation.
- **The device's token is authenticated again on every request**, so a device revoked or expired
  mid-playback is refused (`401`) on the player's next range request. An unknown or expired ticket
  is the `404` `no such attachment`, indistinguishable from a missing file.
- A ticket is 256 bits from the system CSPRNG, base64url with no prefix (it is not a token and is
  never accepted as one). It lives **12 hours** from minting — a recording can be hours long and its
  player asks again on every seek — and only in memory: a node restart forgets every ticket, and the
  client mints another. At most 512 are live; past that the expired go first, then the oldest.
  Minting the same locator twice returns two tickets, both valid.
- **Media goes out uncompressed** on both routes, like anything that answers ranges: an `audio/*` or
  `video/*` body is already compressed, and a player reads its duration and seeks from the
  `Content-Length` a compressed response drops. The page's CSP carries `media-src 'self'`.

#### `POST /api/upload/{node}/{local}?dir=<dir>&name=<name>` — a file into a directory

```
POST /api/upload/01JNODE/_?dir=~/Downloads&name=shot.png
     Content-Length: 52831
     <the raw bytes>

201  { "path": "/home/u/Downloads/shot (1).png", "bytes": 52831 }
400  { "error": "that is not a file name" }
403  { "error": "this device is read-only" }
404  { "error": "no such directory" }
```

- **Gated as typing**, on the hub's row for the device and again on the peer's row for the hub, as
  every path form is, and refused to an agent's grant, which copies with `file.copy`; audited as
  `file.upload` with the path and size on whichever node wrote it
  (and on the hub that relayed it).
- `{local}` is ignored; `{node}` says which node writes. `dir` is absolute or `~`/`~/…` against that
  node's home. Not there, not a directory and not writable are one `404`.
- `name` is one path component: not empty, at most 255 bytes, not `.` or `..`, no `/` and no NUL —
  anything else is `400`.
- **Never over an existing file.** A taken name becomes `name (1).ext`, `name (2).ext`… (numbered
  before the last extension: `a.tar (1).gz`, `.env (1)`), and the name is claimed with `link(2)`,
  which fails rather than replaces.
- **Streamed to disk**: the body goes into a hidden temp file in the target directory and is renamed
  into place only after its last byte, so a reader never sees half a file. An upload that does not
  finish — a dropped connection, a body short of its `Content-Length`, a hub that stops — leaves
  nothing behind. A body that sends nothing for `limits.upload_idle_secs` (60) is dropped and
  answered `408`. Each open upload is recorded under `<state>/uploads/` until it ends, so a node
  killed mid-upload removes those temp files when it next starts. There is no size cap: the body is never buffered (axum's 2 MB body limit lives
  in its buffering extractors and does not apply to a raw body).
- **A refusal reads the body first**, up to 16 MiB, and then answers. Answering with the body
  still arriving closes a socket with unread bytes in it, and the reset can reach the client
  before the answer: a browser shows a network error instead of the reason. A body past that is
  cut off rather than taken whole just to be refused. A body that stopped moving is not waited for
  a second time.
- A node this one does not serve is relayed over the mesh with `up.*`, below, at the rate the peer
  writes.

### `att.*` — the mesh link only

Five messages carry an attachment from a peer to the hub relaying it. They are **not part of the
client protocol**: a browser has the route above, and the reason that route is HTTP is that a 2.22
MB record (#247) must not share a queue with terminal frames. A node answers `att.*` for a hub and
ignores it from anything else, exactly as it ignores any other unknown `t`.

```
hub  → peer  { "t":"att.fetch", "rid":7, "pane":"01JNODE/w3:p2", "id":"att-7f3", "window":4,
                                          "start":0, "end":1023 }   // start/end optional, file ids only
peer → hub   { "t":"att.open",  "rid":7, "bytes":52831, "kind":"image", "mime":"image/png",
                                          "name":"shot.png", "total":9000000 }  // total only for a range
peer → hub   { "t":"att.chunk", "rid":7, "seq":0, "b64":"…" }        // ≤ 64 KiB decoded
hub  → peer  { "t":"att.more",  "rid":7, "n":1 }
peer → hub   { "t":"att.end",   "rid":7 }
peer → hub   { "t":"att.error", "rid":7, "code":"not_found" }        // or "too_large", "busy"
peer → hub   { "t":"att.error", "rid":7, "code":"unsatisfiable", "total":9000000 }
hub  → peer  { "t":"att.stop",  "rid":7 }
```

- **`rid` correlates**, the same way `manage`/`managed` does. A frame naming an `rid` nothing is
  waiting for is dropped, not an error: an `att.stop` and the chunks it cancels cross in flight.
- **The window is the whole of the flow control.** The peer may send `window` chunks before it is
  asked for more, and the hub grants one back for each chunk it has handed downstream — so the hub
  holds the window and never the record, and it pulls at the rate the client is reading at. A peer
  that runs past its window is cut off.
- **Chunks go down a lane every other frame overtakes.** A pane on the same link repaints during a
  transfer rather than after it, and `att.end` rides that lane too or it would arrive first.
- **The ceiling is enforced on `att.open`'s claim before a chunk is asked for**, and again on the
  arithmetic as they arrive: a peer that sends more than it announced is cut off, and one that sends
  less ends the body short of its `Content-Length`. The ceiling is 8 MiB for a record id and the
  16 GiB sanity bound for a path form, which the peer streams.
- **`bytes` may be `null`**: a zip's length is not known until it ends. The hub then serves the body
  chunked with no `Content-Length`, holds the ceiling against the running count, and takes `att.end`
  as the end. A body that fails part way ends with `att.error` on the chunk lane, never `att.end`,
  so a stopped zip cannot pass for a finished one.
- **Ranges.** `start`/`end` (inclusive, as HTTP has them) are honoured for a `file` id and ignored
  for anything else. A peer that honoured them says so with `total` on `att.open`, and the hub
  answers `206` with `Content-Range: bytes start-(start+bytes-1)/total`; without `total` the hub
  serves the whole file as a `200`. A start past the end is `att.error` `unsatisfiable` with the
  file's `total`, which the hub answers `416`. The hub reads `Range` from its own request and
  forwards it; a peer types the file from its own head, never from the slice.
- **`att.error` is one answer for the same reason `404` is.** `too_large` is the hub's `413` and
  `unsatisfiable` its `416`; everything else, including a peer that is offline or never answers, is
  the hub's single `404`.
- **`caps.attachments`** on a peer's `hello` is what tells a hub this build answers `att.fetch` at
  all. Absent means no, which is what every build before this one says.
- **`id` is whatever the hub was handed**, forwarded unchanged — a record locator or any path form.
  The peer decides which it is and applies its own gate: a path form is answered only for a hub
  whose device may send input *there*, and a demoted one gets `not_found` like any other refusal.
  A path form ignores `pane` beyond routing, so `"pane": "01JNODE/_"` is fine.

### `up.*` — an upload, relayed to the peer that writes it

The `att.*` lane run backwards: the hub pushes, the peer grants credit.

```
hub  → peer  { "t":"up.open",  "rid":9, "dir":"~/Downloads", "name":"shot.png" }
peer → hub   { "t":"up.more",  "rid":9, "n":4 }        // accepted: the window it will take
hub  → peer  { "t":"up.chunk", "rid":9, "seq":0, "b64":"…" }   // ≤ 64 KiB decoded, only against credit
peer → hub   { "t":"up.more",  "rid":9, "n":1 }        // one per chunk written
hub  → peer  { "t":"up.done",  "rid":9 }
peer → hub   { "t":"up.ok",    "rid":9, "path":"/home/u/Downloads/shot.png", "bytes":52831 }
peer → hub   { "t":"up.error", "rid":9, "code":"read_only" }  // bad_name, not_found, busy, overrun, idle, failed
hub  → peer  { "t":"up.stop",  "rid":9 }               // the client went: discard what was written
```

- **The peer gates `up.open` on the hub's own device row**, re-read from the store as every writing
  verb is: a hub that may not type there gets `read_only`, which the hub answers `403`. `bad_name`
  is `400`, `busy` (more than four at once) `503`, `idle` `408`, everything else `404`.
- **What the peer holds is the window**, whatever the file's size; a hub that sends past its credit
  is cut off with `overrun`. The peer writes the same temp-then-rename file the HTTP route does, and
  `up.stop`, a closed link, nothing for its own `limits.upload_idle_secs`, or any failure removes
  it.
- **`caps.upload`** on a peer's `hello` says the build answers `up.open`. A hub never asks one that
  does not; the upload is then `404`.

`up.error` and `att.error` may carry a `message`, in words. A copy sends one; `up.more` with `n: 0`
from a peer says only that a slow disk is still working.

### Copies: `file.copy` and `/api/copy/{ticket}`

What `kampr_copy` uses (docs/28 §"Copying files"). A node that offers `file.copy` in its `ops` can
be either end.

```jsonc
{ "t":"manage", "op":"file.copy", "rid":7, "copy": {
    "from": { "node":"01JNODE", "path":"~/logs" },   // no node: the client's machine, with `found`
    "to":   { "node":"01JPEER", "path":"~/in/" },
    "overwrite": false } }
// → { "t":"managed", "op":"file.copy", "rid":7, "ok":true, "copy":{ "ticket":"…", "source":{
//     "path":"/home/u/logs", "name":"logs", "dir":true, "bytes":4200000, "files":12,
//     "left_out":["out (a link out of the directory)"], "left_out_more":0 } } }
```

- An end with no `node` is the client's own; as `from` it carries `found`, a `source` as above. At
  least one end names a node. A full device is not asked; an agent's grant is judged for each node.
- **The ticket is good once, for 60 s, and only for the device it was given to.**
- **`GET /api/copy/{ticket}`** is a copy to the client: the body is the archive, or `409` with why
  not. On a ticket whose copy has broken off it answers `409` with the reason, which a body cut
  short cannot carry.
- **`POST /api/copy/{ticket}`** is a copy onto a node. The body is the archive, or empty for a copy
  between two nodes. The answer is `200` with `{"copied":{"path":…,"files":…,"bytes":…}}` or
  `{"error":"…"}`, after any number of spaces sent to keep a proxy from giving up.
- **The archive** is a tar whose one root entry is called `root`, followed by the 32 bytes of the
  SHA-256 of all of it. It is made and checked at the two ends; nothing between them reads it. A
  receiver writes nothing into place until the hash agrees.
- Over the mesh a peer is read with `att.fetch` and an id whose form is `copy`, and written with
  `up.open` carrying `copy` (the target) in place of `dir` and `name`. Its `up.ok` adds `files`. The
  `copy` form is refused on `/api/attachment`: only a hub, which has judged it, may ask for one.
- `file.stat`, asked by a hub of a peer and refused to a client, resolves one end:
  `{"from":{"path"}}` or `{"to":{"path","name","dir","overwrite"}}` in `copy`, answered with `found` and
  the path as `shown` from `~`.
- Audited as `file.copy` on the hub, with both ends, the files and bytes or why it `failed`, and on
  the peer that wrote or served it.

### Forwarded ports: `POST /api/forward`, forward hosts and `fwd.*`

[docs/31](./31-forwarded-ports.md). A client asks the node it is connected to for a forward, and the
node answers with a URL to open in a browser:

```
POST /api/forward   Authorization: Bearer <token>
{ "node": "01JPEER", "port": 5173,         // a node or pane id from the herd
  "path": "/docs?q=1#top" }                // where to land; "/" when absent
200 { "url": "https://5173-threnody.kampr.oldug.com/_gate/<secret>/_kampr/open?t=<ticket>",
      "host": "5173-threnody.kampr.oldug.com" }
```

`403` is a device that may not write, `404` a machine the herd does not hold, `409` a node with no
forward domain, and `400` port 0 or a `path` that does not start with `/` or holds a control character. The `/_gate/<secret>` part is present only when the node keeps a
gate secret (`kampr gate`). Open the URL as it is: the ticket in it is single-use, expires in 60 s,
and opens only that host.

**`caps.forward`** on a client's `hello` says the node mints forwards. With it absent, a client
offers no ports and opens `localhost` links as they are.

A **forward host** is `<port>-<machine>.<domain>`. The node routes on `Host` before any of its own
routes, so a forward host never reaches `/ws`, `/api` or the static app:

- `GET /_kampr/open?t=<ticket>` redeems the ticket, sets `kampr_fwd` (host-only,
  `Max-Age=86400; Secure; HttpOnly; SameSite=Lax`) and answers `303` to the `path` minted with it. The value is a sealed
  `<key id>.<claims>.<HMAC>` (docs/31 §3), honoured across hub restarts.
- Any other request carrying a live `kampr_fwd` is proxied to the dev server. The device behind
  the session is re-read on every request, so after a revoke or a demotion the next one is `401`.
  A seal at least 12 h old is replaced by a `Set-Cookie` on the proxied response; none is honoured
  7 days after the ticket that opened it.
- With no session, `401`. When nothing listens on the port, `502`.

On the mesh link a forward is a byte stream, the `att.*` lane in both directions at once:

```
hub  → peer  { "t":"fwd.open", "rid":4, "node":"01JPEER", "port":5173, "window":4 }
peer → hub   { "t":"fwd.ok",   "rid":4 }                      // connected; send up to 4 chunks
peer → hub   { "t":"fwd.error","rid":4, "code":"refused" }    // read_only, busy, not_found
either       { "t":"fwd.data", "rid":4, "b64":"…" }           // ≤ 64 KiB decoded, only against credit
either       { "t":"fwd.more", "rid":4, "n":1 }               // one per chunk written on
either       { "t":"fwd.end",  "rid":4 }                      // this side sends no more (half-close)
either       { "t":"fwd.stop", "rid":4 }                      // abort
```

- **The peer gates `fwd.open` on the hub's own device row**, re-read like every writing verb.
- `node` is the machine that owns the port. A peer that is not it relays the stream to the node
  further down that is.
- **`fwd.data` and `fwd.end` ride the bulk lane, and in that order.** Terminal frames overtake
  both. An `fwd.end` sent on the ordinary lane would overtake the last chunk and cut the response
  short.
- A peer carries at most 64 streams towards its hub and answers `busy` past that. The hub queues
  its own requests at 32 per link, so a page that loads hundreds of modules waits instead of
  failing.
- **`caps.forward`** on a peer's `hello` to its hub says the build answers `fwd.open`.

A `tool` block's `state` is `running` | `done` | **`error`**. A tool turn is **revised in place** when
its result lands: match by turn id and replace, never append, or every tool renders twice.

**`lines` counts the *result*, never the `code` block beside it.** The two are different things and
reading it as the code block's length is the defect this paragraph exists to stop: a `Bash` card
reads `"lines": 48` over a one-line command, because 48 is what the command produced. It is absent
until the result lands, and absent when the result was empty — a call that produced nothing claims
nothing rather than claiming zero.

A `code` block carries an optional **`role`**. `output` is the call's own result rather than its
input. It rides in the tool's own run of blocks, after the input
and the `sub` and `diff` blocks, and before the next `tool` block — a card owns the blocks between
it and the card after it, which is what keeps one call's answer from being drawn under another's
when a harness writes two calls in one record. `role` is **absent on every other `code` block**,
so a client that has never heard of the field renders a result exactly as it renders a fenced
block today, which is strictly more than the nothing it renders now.

The other value is **`plan`**: the plan an `ExitPlanMode` call presented, in markdown (`lang`
`"markdown"`), right under its card. The card's `state` is how it was answered — `running` not yet,
`done` approved, `error` sent back — and an `output` block after it is what the operator said with
it, without the harness's own words. It is the plan as it was presented, not as the call recorded it:
Claude's own record is empty or one revision old when the plan was written in the same message
([#704](./03-probe-log.md)).

**`lines` is what says the block was cut.** A result has no bound of its own — probe #247 measured
a single 2.22 MB record — and the socket a page rides on is the one carrying terminal frames, so a
node clips the block to the head of the result. `lines` stays the true total either way, and a
client seeing a total greater than the block's own line count knows the rest is on the host and
says so rather than implying it has all of it.

**Everything else a turn carries is bounded too**, where the message is built, so the transcript the
node searches stays whole. A line of a `diff` is cut at 2 KiB and ends `… 498 KB more`; a `diff` is cut at
32 KiB and its last line is `\ 98 more lines not shown`, which a client draws as a remark; an `md` or
`code` text is cut at 256 KiB. A page stops at about 1 MiB of turns however few that is, with `more` and
`cursor` for the rest, and a larger `convo.turn` is sent as several. A turn says which of its blocks were
cut, and the rest is asked for with [`convo.whole`](#convowhole-convopiece). A mesh link reads messages up to
16 MiB and ends on a larger one, so a node drops one instead of sending it, and logs that it did.

**A node emits `output` where the result is the point, and always on an error.** Not every call: a
`Read`'s result is a file the client can fetch whole from the path on the card, and an `Edit`'s is
the `diff` block beside it, so repeating either spends a page's bytes to tell a reader what it has
already been told. An error carries its text whatever the call was, because then the text is the
whole message. Which calls those are is the node's judgement and may widen — a client renders the
block it is given and must not keep a list of its own.

**All three adapters emit one, and each names its own calls**, read off that harness's own
vocabulary and counted over the real transcripts on the machine it was measured on.

| Adapter | Carries | Does not, and why |
|---|---|---|
| Claude | `Bash`, `Glob`, `Grep` | `Read` — the client fetches the file from the path on the card; `Edit`/`Write` — the `diff` block beside it |
| Codex | `exec_command`, `write_stdin`, `exec`, `wait` | `apply_patch` — the `diff` block beside it; `view_image` — the result *is* the attachment; `update_plan` — its result is the string `Plan updated`, every time |
| `agy` | `run_command`, `grep_search`, `find_by_name`, `list_dir`, `manage_task` | `view_file` — the file, which the client fetches by path; `replace_file_content` — the `diff` block beside it |

**The result is stripped of the harness's own header before it is counted or carried.** Codex
writes `Chunk ID` / `Wall time` / `Process exited with code 0` / `Original token count` and then a
lone `Output:` above every command's bytes, and `agy` writes `The command exited with code 0.` and
its own `Output:`; the status is already the card's `state`, so carrying the header would put four
lines on a card over a one-line command — the same defect in a second dress. So `lines` counts the
output rather than the wrapper, and the block under it is that same text. A result with no header
on it — a `write_stdin` into a closed session — is carried whole.

`agy` is the one harness where "always on an error" carries nothing extra: it records no status at
all, and a failure is read out of the prose of the result — so every call whose result can say it
failed is already in the set above.

**A `diff` block is not one dialect.** Claude sends a unified diff rebuilt from `structuredPatch`;
Codex sends its `*** Begin Patch` envelope verbatim; `agy` sends the unified diff its edit tool
puts in the tool *result*, hunk headers and all but no `---`/`+++`. All three share `+`/`-` line
prefixes, so one classifier covers them, but a renderer must not assume unified-diff headers are
present.

**Turn order is the node's order.** Do not sort by `at`: a resumed session carries records whose
timestamps predate the ones above them, and sorting shuffles the conversation. Replace by id, keep
the given order.

#### Which conversation a pane has

**A working directory is not a session.** Every run of a harness in one writes its own transcript,
so "the newest transcript declaring this cwd" is somebody else's conversation as often as it is
this pane's — the run that was quit a minute ago, a `claude -p` from a shell, the pane next door.
Two field reports were the same defect wearing two faces: a pane whose agent was restarted kept
showing the session that was quit, and a pane that had just started its first agent showed
whatever had last been run in that directory.

A node resolves a pane's transcript from three handles, strongest first, and serves **nothing**
when none of them lands:

1. **`pane.agent_session`**, when herdr populates it and it agrees with the pane's own harness.
   Herdr 0.8.2 never does (probe #75), so this is a path that has to exist without ever firing.
2. **The harness process in the pane**, from herdr's `pane.process_info`. Claude 2.1.236 and later
   writes `~/.claude/sessions/<pid>.json` naming the session that pid is on, and removes it when
   the session exits, so this is exact — and it is the handle that moves the view when an agent is
   quit and a fresh one started in the same pane. `procStart` in that file is field 22 of
   `/proc/<pid>/stat` verbatim, and a node checks it, because a pid the kernel has handed on is
   not the process the file was written for. `/clear` rewrites `sessionId` in that file **in
   place**, under the same pid, so this handle follows a cleared session as well as a restarted
   one — a node re-reads it rather than trusting what it resolved at `watch`.

   `agy` 1.1.18 publishes the same map through the kernel instead of through a file: it holds an
   `flock` on `~/.gemini/antigravity-cli/presence/<conversation-id>.lock` for as long as that
   conversation is the one it is on, and `/proc/locks` names the pid holding it. The lock *files*
   are never unlinked, so the directory alone is a list of conversations that have **ended**; only
   the kernel's answer separates the live one. It needs no start-time check — a lock is released
   when its holder dies, so a pid that holds one is alive — and it moves with `/new`, which
   `~/.claude/sessions/<pid>.json` has no equivalent of. `/proc/locks` is world-readable, which
   `/proc/<pid>/fd` is not.
3. **The working directory, bounded by when that process started.** For the harnesses that
   publish no such map — Codex, and Claude before 2.1.236 — a transcript whose last record
   predates the pane's harness cannot be that harness's. It is a bound, not an identity: two runs
   in one directory at the same time are still indistinguishable this way.

   **`agy` has no third handle at all.** Its transcript declares no working directory, and the two
   caches that map one to a conversation — `cache/last_conversations.json` and
   `conversation_summaries.db` — are written on the way out, so while a conversation is live they
   name the one before it. A pane whose `agy` cannot be reached through handle 2 has no
   conversation, which is the supported state below.

**A pane whose harness the host looked for and did not find has no conversation**, rather than
falling back to the directory. Herdr detects a harness by scraping the screen, so a pane can claim
`claude` while nothing named `claude` is running in it; that is information, not the absence of
it. `has_conversation` goes `false` and the tab is hidden, which is a supported state.

**An empty conversation view is a missing feature; the wrong transcript is the tool lying about
what an agent said.** A node prefers the first.

#### The live turn — `id: "live"`

A harness writes an assistant record only when the message is **finished**, so a conversation built
from the transcript alone shows nothing until the turn ends. While a pane is `working`, the node
also reads the message off the pane's own screen and publishes it as an ordinary `convo.turn`
revision under the reserved id **`live`**.

```jsonc
{ "t": "convo.turn", "pane": "01J.../w3:p2",
  "turns": [ { "id": "live", "role": "assistant",
               "blocks": [ { "b": "md", "text": "The parser is a state machine over…" } ] } ] }

{ "t": "convo.turn", "pane": "01J.../w3:p2",
  "turns": [ { "id": "live", "role": "assistant", "blocks": [] } ] }   // withdrawn
```

Three rules, and they are the whole contract:

- **It is an approximation, and it always loses.** The screen is hard-wrapped to the viewport, has
  had its markdown rendered away, and is clipped at the top once a message outgrows the pane. The
  node withdraws it the moment the transcript carries the same message, so the authoritative record
  replaces it rather than sitting beside it. A client must never page from it, cite it, or keep it
  across a `convo` reload.
- **A turn with `blocks: []` is withdrawn, not empty.** Clients drop it from the rendered list —
  rendering it leaves a blank card where the preview was. `live` is the id it happens to most
  often, but **any** turn may be withdrawn: when a pane moves to a different transcript the node
  withdraws the previous conversation before sending the new one's first page, because a page
  *merges* by id and the ids of another session match nothing — so without the withdrawal the new
  turns arrive above the old ones and the panel reads as though it never updated.
- **It is always the newest turn**, it carries no `at`, and it is never a `cursor`. Everything else
  about it is an ordinary turn: match by id, replace, keep the given order.

Rendering it identically to a recorded turn is wrong in one specific way — the wording may still
change under the reader — so a client should mark it. Kampr's own conversation view puts a caret
and *still writing* under the text.

**A harness with no probed screen publishes no live turn**, which is the same conversation this
protocol described before live turns existed. Today that is `claude` 2.1.239 and `codex` 0.149;
every other agent kind serves its transcript and nothing more.

### `pending` — a prompt is waiting
```jsonc
{ "t": "pending", "pane": "01J.../w3:p2", "question": "Which indentation do you prefer?",
  "header": "Indentation",              // the dialog's own title, absent where it draws none
  "multi": false,                       // whether it takes several answers at once
  "options": [ { "key": "1", "label": "Tabs", "detail": "Indent with tab characters." },
               { "key": "2", "label": "Two spaces", "detail": "Indent with two spaces per level." },
               { "key": "3", "label": "Type something", "text": true } ],  // `text`: answered with words
  "source": "screen",                   // "transcript" | "screen" | "hook" | "conversation"
  "context": "echo probe > probe.txt", // what a hooked tool would act on; absent otherwise
  "id": "toolu_01ABC" }                 // which question, on a hook's only; "<id>#<n>" per question of several
```
`source` records where the question came from. Claude does **not** write a pending tool request to its
transcript before approval, so its questions come from the screen; Codex does, so an unmatched tool
call is its signal (probes #42, #43). **Clients must not care which.** `source: "conversation"` is a
conversation source's own question (headless Claude, Codex's app server, muffit): the node answers it
to the source directly and never types into a pane.

**`source: "hook"` is Claude telling the node itself**, through a `PermissionRequest` hook the
operator installed (`claude.hooks` below; [docs/12 W11](./12-harness-briefs.md)). The hook fires
before the pane reports `blocked` and carries the tool's input, so nothing is read off the screen:
a tool's card is `header` the tool, `question` its description (or `Allow <tool>?`), `context` the
command, path, URL or query it would act on (otherwise its input as compact JSON, cut at 2000
characters), and options `1` Yes, `2` "Yes, and …" naming the suggestions Claude made (only when it
made some, [#625](./03-probe-log.md)), `3` No. An `AskUserQuestion` is one question at a time,
`header` saying `· 2 of 3` where there are several. `answer` and `answer.submit` work exactly as
they do for a screen question; the node replies to the hook rather than pressing keys. While a hook
owns a pane's question the screen is never read for one; when a hook's question goes and the pane
is still blocked, the screen is read again.

Three more shapes come from hooks:

- **A plan** (`ExitPlanMode`): `header` "Plan", `question` "Approve Claude's plan?", `context` the
  plan itself (cut at 20 000 characters rather than 2000, since the plan is what is being read, and saying so
  where it is cut; sent again when it is edited at the desk).
  Its options are what Claude's own dialog offers that session ([#708](./03-probe-log.md)) and last
  "No, tell Claude what to change" with `text: true`; the words are what Claude revises the plan
  from, and a press of it without any declines it plainly ([#635](./03-probe-log.md)). A Claude with no hooks asks on its
  screen, and that frame is `source: "screen"` with the same `kind` and `header`, Claude's own
  question and answers, the last of them `text: true`. Its `context` is the plan file the dialog
  names, or, where that is not this machine's to read, a fenced copy of what the screen shows
  ([#705](./03-probe-log.md)). Its words are typed into the dialog a step at a time, each taken once
  the screen shows the last ([#706](./03-probe-log.md)). Its `id` is the plan's own: an `answer`
  naming another is refused, so a late press cannot approve the plan Claude wrote since. A last
  option, where the dialog has it, approves with words ([#709](./03-probe-log.md)).
- **A subagent's request**: `header` gains `· <agent type> subagent` (`Bash · general-purpose
  subagent`). Claude draws no dialog for it on the main screen ([#636](./03-probe-log.md)), so it is
  not let go when the pane stops being `blocked`.
- **An MCP server's form** (elicitation): `header` `<server> · MCP`, `question` the server's
  message, `context` its fields one per line (`Colour (colour) · string · required`), and **no
  options**. A `pending` with a question and empty `options` means *answer at the terminal*: Claude
  draws no form until the hook returns ([#637](./03-probe-log.md)), so the node never holds it, and
  any `answer` on it is refused. It clears when the form is answered or dismissed at the desk.

**`text: true` on an option means it is answered with words**, sent as `answer.text`. Every
`AskUserQuestion` ends with one, `Type something` ([#639](./03-probe-log.md)): on a single-answer
question the words are the answer, on a multiple-answer one they are committed after the ticked
labels, joined with `", "` ([#634](./03-probe-log.md)), and a press with none is refused. Words sent
on an option without `text` are refused (`bad_request`, "this answer takes no words") rather than
dropped, so a client that got this wrong finds out.

**Requests queue per pane.** Claude can hold several permission requests at once; the oldest is the
one published, and the next is published when it is answered or let go. `id` is the request's
`tool_use_id` (with `#<n>` for each question of a multi-question `AskUserQuestion`), and a client
that sends it back on `answer` / `answer.submit` cannot have a late press land on the next request.

**`kind` says what answering means, where the node knows**: `permission` (allowed or denied),
`question` (chosen, ticked, or answered in words), `plan` (approved, or revised with the words of its
`text` option) or `form`. Absent on a dialog read off a screen; an unknown word is answered by its
keys. **A key is the node's to read against the ask it holds**, on every source: a client sends the
key it was offered (and words for a `text` option), never a guessed `reply`. A `reply` the shape of a
permission's (`allow` with no input, `deny` with no message) beside a key is read as that key, which
is what installed clients send.

**`fields` are a form's inputs**, in the order the server asked for them: `name`, `title`, `detail`,
`type` (`string`, `number`, `integer`, `boolean`), `required` and `choices` (the values a string is
limited to). A form with `fields` is answered from the client: its `1` carries
`reply: {"form": {"values": {<name>: <value typed as its field>}}}`, a field left empty is left out,
and `3` declines. A hooked form publishes `kind: "form"` and no `fields` or options: it is the
terminal's.

**A prompt is cleared by the same message with `question: null, options: []`.** There is no separate
"resolved" message — a client should treat null as "no prompt outstanding" and hide the strip.

`detail` is what the dialog says an option **means**, and it is the half a label cannot carry: a
harness writes a description against every option of a structured question and draws it under the
name. Kampr published the names alone for a year, so answering from a phone meant choosing between
four words with nothing to choose on. Absent on a dialog that draws none, which is every permission
prompt. `header` is the same shape: two words saying what the question is *about*.

**`multi` changes what a press means, which is why it is on the wire rather than left to look the
same.** On a single-answer question a bare digit answers and the dialog closes ([#413](./03-probe-log.md));
on a multiple-answer one the identical digit **ticks a checkbox** and the dialog stays up
([#421](./03-probe-log.md)). `chosen` on each option is which are currently ticked, re-read off the
screen on every poll, and is always false on a single-answer question. A client that ignores `multi`
offers a press that looks like an answer and silently is not.

### `answer.submit`
```jsonc
client -> node  { "t": "answer.submit", "pane": "01J/w1:p1", "id": "toolu_01ABC#1" }   // id optional
```

Commits a question that takes several answers, once the operator has ticked the ones they want with
ordinary `answer` presses.

**A frame of its own rather than a flag on `answer`.** `answer` carries a required `key` and a
submit carries none, so saying this with `answer` would mean reinterpreting a field every installed
client already sends — which this wire does not do. A new `t` is what it is additive *by*: a node
that has never heard of this ignores the frame and leaves the operator where they were.

The keystrokes are the **node's**, for the reason `answer`'s submit key is: which ones commit is a
measurement, and a phone already installed cannot be corrected when a harness changes its mind.
Measured for Claude in [#421](./03-probe-log.md) — a digit toggles, `\r` toggles the *focused row*
rather than committing, and it is right-arrow then Enter that completes it. A harness nobody has
raised a multiple-answer question on is **refused** with `bad_request` rather than sent a guess into
a live dialog; the operator answers that one at the pane.

### `paste`
```jsonc
client -> node  { "t": "paste", "pane": "01J/w1:p1", "b64": "<base64>", "name": "shot" }
```

Bytes for the pane's agent to work on. The node writes them to a file **on the pane's own machine**
and types the path in as ordinary `input`; there is no reply of its own, and what the operator sees
is the path appearing in the composer.

**The path is the whole point.** An agent reached over ssh reads a local file perfectly well — it is
the terminal's own image-paste protocol that dies, so nothing here tries to speak one.

`name` is a hint at the *stem* only, and it is the only thing the client has any say in. The node
owns the directory, and the **extension is derived from the bytes**, never from what the sender
called them: an extension decides what the harness on the far end will do with the file, so a body
claiming `png` while holding something else is the entire shape of the problem. A name that is a
path cannot climb out of the directory it is joined to — separators, `..` and a leading dot are
dropped rather than escaped.

Gated exactly as `input` is (as are `convo.steer`, `convo.set`, `convo.act` and `input.unqueue`), in
the same dispatch-time device refresh, because it **is** typing: a
device that may not type is refused with `not_writer`. A pane on a peer is relayed rather than
written here — the file has to land on the machine the harness will read it from.

Ceiling **8 MiB**, checked against the base64's own length before anything is allocated, and refused
with `bad_request` rather than truncated. A pasted file is swept after a day, and the directory is
capped, so a pane that never reads its paste does not keep the bytes for ever.

#### `typed: false` and `pasted`
```jsonc
client -> node  { "t": "paste", "pane": "01J/w1:p1", "b64": "<base64>", "name": "shot",
                  "typed": false, "id": "c1" }
node -> client  { "t": "pasted", "pane": "01J/w1:p1", "id": "c1",
                  "path": "/home/u/.local/state/kampr/pastes/shot-1762061518000.png",
                  "text": "/home/u/.local/state/kampr/pastes/shot-1762061518000.png " }
node -> client  { "t": "pasted", "pane": "01J/w1:p1", "id": "c2",
                  "refused": "8388609 bytes is larger than this node will take" }
```

The conversation's composer holds a file as a tile until its reply is sent, so it asks the node to
write the bytes and **type nothing**. A path typed at once lands on the harness's input line, which
the node reads straight back as the desk line and the composer's mirror. `typed` defaults to `true`,
so every older client, and the terminal view, still get the path typed in.

The answer is `pasted`, carrying the client's `id` back. `text` is what the reply should say for the
file, and it is the node's call: the path and a space, or a bracketed paste of the path where
that is what makes it a picture (muffit's TUI, Claude, Codex). The client puts each
attachment's `text` where its label stood in the reply box, the caret it was attached at. A refusal, the ceiling included, is `refused` on the
same frame instead of an `error`, so it names the file it is about. Gating is unchanged: a device that
may not type is still refused with `not_writer`.

A typed `paste` with an `id` is answered the same way once the pane has taken the path (or a
harness still starting up has it queued), so a client knows its upload is done; a
pane that refuses the write answers `refused`, so the tile stays to say so. A picture typed into a harness that takes one
from a bracketed paste (Claude and Codex, whose `keys` carry `images: true`) goes in as one, and
the harness draws `[Image #n]` at the pane's caret and sends the picture itself (#620). The
composer moves the pane's caret to its own before it asks, so the token lands where the
operator's caret was. A quiet `paste` into such a harness is answered with the bracketed form
as its `text` too, so a held file is a picture when the reply goes.

A lone Enter waits on the node until 300 ms after that pane's last other write, from whichever
client: Claude keeps one written at once behind a retyped line or a pasted picture as a newline
(#619, #621). It waits by itself: the socket goes straight on to its next message, and only
writes to that pane, from any socket, queue behind it.

#### In chunks
```jsonc
client -> node  { "t": "paste.open", "rid": 1, "pane": "01J/w1:p1", "size": 5592408, "name": "shot",
                  "typed": false, "id": "c1" }
node -> client  { "t": "paste.more", "rid": 1, "n": 4 }
client -> node  { "t": "paste.chunk", "rid": 1, "b64": "<the next slice of the base64>" }
either way      { "t": "paste.stop", "rid": 1 }
```

A `paste` is one frame, and a keystroke or a ping behind it waits until all of it has crossed: 5.2 s
for 4 MiB at 1 MiB/s, and at 300 KB/s the hub dropped the peer over an 8 MiB one for not answering
its keepalives. Where `caps["paste.chunk"]` says so, the same file goes as a `paste.open` naming its
`size`, the base64's length in characters, and then slices of that base64, each against the credit
the node gives with `paste.more`: four chunks to begin with and one more for each it takes. A client
sends 22,000 characters a chunk, and a chunk only when no other frame is waiting. The paste is
complete when `size` characters have arrived, and from there it is the `paste` above in every
respect, its answer, its refusals and its one audit line included. `rid` is the sender's own and
means nothing off its socket.

A `paste.stop` from the node means it wants no more of it; why is the `pasted` or the `error` beside
it. From a sender it abandons the file. A `size` of 0 is refused as an empty `paste` is,
before anything waits for it. A paste that stops moving for the upload idle limit
(`limits.upload_idle_secs`) is refused, and one whose socket goes is forgotten. A node receives four
files a socket at a time, one for each client behind a hub, and grants the rest their first credit
as those finish.

**What the same client types at a pane after a typed paste waits for its path**, on the pane's own
node, up to 1 MiB or 1,024 messages: past it the path would land in the middle of what was typed
next. Answers to a dialog do not wait, nothing waits for a `typed: false` paste, and a paste that is
refused, abandoned or given up lets go of what was behind it.

A hub relays the chunks as they come, or cuts a single frame into them itself, towards a peer whose
`hello` carries the capability. For one whose does not, it puts the file together and sends the
single frame.

Through a hub, the `paste` is relayed with `typed` and `id`, and the peer's `pasted` reaches the
clients **watching** that pane, as a `convo.find` answer does; `id` is how the asker tells its own
from another client's. A relay failure (a peer that left) is still a pane `error` with no `id`.

### `clipboard`
```jsonc
node -> client  { "t": "clipboard", "pane": "01J/w1:p1", "text": "the whole answer\n", "bytes": 17 }
```

A program in the pane copied something. It is sent to one client, the one last used on the pane of
those watching it, and through a hub by the same rule at each hop. `text` is absent when `bytes` is
over 1 MiB. There is no frame the other way: a program asking what is on a clipboard gets no answer.
See [`docs/34`](./34-clipboard.md).

### `convo.facets`
```jsonc
node -> client  { "t": "convo.facets", "pane": "01J/w1:p1", "facets": {
  "title":   { "text": "the width inference rewrite", "source": "manual" },
  "timings": [ { "turn": "<turn id>", "duration_ms": 315990, "messages": 144 } ],
  "queued":  [ { "text": "and copy the config across", "at": "2026-08-28T02:10:59.658Z" } ],
  "mode":    { "mode": "normal", "permission": "bypassPermissions" },
  "model":   "Opus 5.5",
  "compactions": [ { "trigger": "manual", "pre_tokens": 756165, "post_tokens": 18709 } ],
  "running": [ { "call": "toolu_01XX", "kind": "shell", "name": "Bash",
                 "title": "the workspace build", "since": "2026-09-01T23:46:16.370Z" } ]
} }
```

What the harness wrote down about the **session** rather than about any one turn. Sent unasked when
a conversation opens, and **again whenever any of it changes** — the newest one replaces what the
client holds, whole. A client that reads only the first still sees what it saw before.

The first collection is a whole-transcript read (154 ms for 29.4 MB measured), which a conversation
opening can afford and a poll cannot; the fold is then kept and fed only the records the transcript
has grown by, so a follow tick costs the tail. It is re-sent only when the facets *moved*: a prompt
queued mid-turn is on the wire within a follow tick, and an unchanged session is not a frame per
tick per pane.

**Every field is optional and the whole object may be `{}`.** Kampr serves three harnesses and the
wire is additive for ever, so nothing here is named after the record one harness happens to write:
a facet is filled only where a harness has been *measured* to carry an equivalent, and a harness
with nothing to say says nothing. Today Claude fills all seven and Codex and agy fill none — their
nearest candidates were looked at and rejected as unmeasured rather than guessed at. A client draws
nothing for what it does not get.

`model` is the model the session is on, in the name Claude gives it where it wrote one and as its id
otherwise (#716). It is absent until the first prompt, which is when Claude writes it down.

`title.source` is `manual` or `generated`, and it is the whole point of carrying the source at all:
a name a person typed outranks one a harness made up, however good. `timings[].turn` is a turn id
the client already holds, so a duration hangs off the turn it belongs to.

`running` is the work the session **launched and has not been told is over**: a subagent, or a
command it put in the background. It exists because `agent_status` cannot express the difference the
operator has to see — a pane reports `working` while anything at all is outstanding, so a shell left
running an hour ago makes an idle session look busy. `since` is an **instant, not a duration**, so a
client draws a stopwatch off it without the node sending a frame per second; `kind` is an open
string for the reason `mode` is — `agent` and `shell` are what Claude Code launches, and a client
renders the word it is given rather than matching an enum it would have to be reinstalled to extend.
`task` is the id the harness answered the launch with, where it has: the id `convo.tasks` names the same
thing by, and for a Claude agent one `convo.sub` opens.
`call` is the launching tool call's own id, which is what the harness's completion notification
names, and is stable for the life of the launch.

**What closes one is measured and is not what it looks like** ([#418](./03-probe-log.md)). A
background shell's `tool_result` arrives *at launch*, within 300–400 ms, carrying only a task id;
an asynchronous agent's says `async_launched`. Neither is an ending, so an outstanding call finds
nothing. The ending is the harness's own completion notification — except for a synchronous agent,
which never gets one and is closed by its own real result.

### `convo.heard`
```jsonc
node -> client  { "t": "convo.heard", "pane": "01J/w1:p1", "text": "push the branch" }
```

Claude's own `UserPromptSubmit` hook saying a prompt was submitted, with its exact text
([#631](./03-probe-log.md)), to every socket watching the pane's conversation. A client's sending
card whose text matches it is delivered, drawn as the operator's turn, until the transcript's
record replaces it. Only a hooked Claude sends it; a client must not wait for it.

A hooked pane's **live turn** (`id: "live"`) is Claude's own `MessageDisplay` deltas for the message
it is drawing, concatenated, rather than the screen's lift, and it is retired the same way.

### `claude.hooks`
```jsonc
node -> client  { "t": "claude.hooks", "pane": "01J/w1:p1", "state": "absent",   // current|stale|absent
                  "scope": "user",                // user|project, where Kampr's entries are; absent with none
                  "ask": true,                    // false once the operator said never, on this node
                  "project": "/home/me/dev/app" } // where a project install writes; absent with no cwd
```

Sent with a Claude pane's conversation when it opens and again after either op below. **current**
is a settings file holding Kampr's hooks; **stale** is one holding an entry from before they found
their own node, which is dead in a container sharing the file; **absent** is neither. A client offers to install on a pane that is not current while `ask`
holds. A Claude this node started itself — herdr's `agent.start` or a Kampr session running
`claude` — is handed the same hooks in `--settings`, so where no file holds them it is reported
**current** with no `scope`, and is not offered the install.

```jsonc
{ "t":"manage", "op":"claude.hooks.install", "at":"01J/w1:p1", "mode":"user" }    // or "project"
{ "t":"manage", "op":"claude.hooks.decline", "at":"01J/w1:p1" }
```

`user` writes `~/.claude/settings.json` (the node's journal home); `project` writes
`<project>/.claude/settings.local.json`, the local file because the command names a path on this
machine. Install rewrites the file in place, every key in its order, Kampr's old entries removed
first, and removes Kampr's entries from the other scope. A file that is not JSON is refused with
`bad_request` in words and left untouched. `decline` records `ask: false` in the node's state
directory. Both need write, are audited, and go to the node that owns the pane. Each re-sends
`claude.hooks` to the sockets watching a conversation on that node.

### `convo.composer`
```jsonc
node -> client  { "t": "convo.composer", "pane": "01J/w1:p1",
                  "text": "push the branch when", "clear": "\u0003", "caret": 20,
                  "keys": { "back": "\u007f", "left": "\u001b[D", "right": "\u001b[C", "newline": "\n",
                            "images": true, "paced": true } }
```

The line the operator has **half-typed at the pane's own keyboard** and not yet sent.

**Why it exists: `input` appends to it.** `input` is herdr's `pane.send_text`, which adds to
whatever is already on the pane's line — so a sentence begun at the desk and a reply sent from a
phone submit as one run-on line, and nothing on the phone had ever shown the first half. That is
not always wrong; it was always invisible.

**It is not the live turn.** The live turn is the message the *harness* is painting, lifted off the
screen above the composer; this is what a *person* left in the box. Both come off the same grid and
neither is the other.

**`text: null` is how the strip comes down**, and it is sent rather than omitted — the same shape
`pending` uses for a question that has been answered. A client that only ever hears about a
composer with something in it goes on claiming a line the desk emptied long ago.

`clear` is the keystroke measured to empty **that harness's** composer, and it is **absent where
nobody has measured one**. It is carried rather than looked up by the client for two reasons: it is
a measurement, and the node is where measurements live — a phone already installed cannot be
corrected when a harness changes its mind; and the three harnesses **do not agree**. `ctrl+u` empties
Codex's and agy's whole buffer and takes a single *visual row* of Claude's wrapped one; `ctrl+c`
empties Claude's and Codex's and arms an **exit** on agy. A client must send back exactly what it
was given, as ordinary `input` — which is already refused with `not_writer` on a device that may
not type — and must offer no takeover at all where `clear` is absent. A guessed key deletes part of
somebody's sentence or quits their agent.

Published **when the line moves**, read every 100 ms off the grid the client is already streaming
and only for a client that asked for the conversation, so a composer nobody is typing into is not a
frame: no `pane.read`, no socket call, no second emulation. A key typed at the desk reaches the
client in ~50 ms (#566). It is not held for a transcript — a fresh session's first message is
typed into a box the conversation has no turns for yet.

**One line, not two.** `caret` and `keys` ride only on a box that is **drawn with the caret in
it**, and a drawn empty box is published too, as `text: null` with `caret: 0` and `keys`: it is a box
a client can type into. `caret` is where the pane's caret is, in characters into `text`. `keys` are
the keystrokes measured to edit that harness's box a character at a time (#564) — one `back`
takes the character before the caret, `left`/`right` move one character and cross a wrapped row,
text lands at the caret, and a lone `newline` writes a line without submitting — and they are
**absent where nobody has measured them** (omp, pi). A frame without `keys` is a box nothing may be
typed into: not drawn, not a harness that has been measured, or not reading its keys yet.

A client mirrors its reply box through these and nothing else, as ordinary `input`:

- **Box → pane.** Once the reply box has been quiet for 0.7 s, or is put away for the terminal or
  another pane, its edits since the last are the fewest measured keys that make the pane's box read
  the same — walk the caret to the edit, `back` over what went, type what came — and only while
  `keys` is present, the socket is live, no question stands on the pane (a digit answers a dialog,
  #413/#421/#487) and the box holds no file's label. A write happens only because the operator
  pressed a key in the box: opening a view, switching to it and reconnecting never write (rule 3). Text goes in writes of at most 400 characters, each line its own run of
  them, and the node types a reply's writes no faster than 2,000 bytes a second, holding the
  pane's next write back by each one's length: back to back, two such writes came out as a
  `[Pasted text]` placeholder on Claude and Codex, and at that pace none did (#564, #666). `keys`
  carry `paced: true` where the harness takes a paste typed that way and a box it scrolls reads back
  as the last words of the message (Claude, Codex); a client keeps its line through a reading that
  is those last words. agy's scrolled box reads as words from its middle, so its `keys` say
  `paced: false`, as every node from before the pacing does. Without it a paste longer than 800
  characters is not typed and waits for the send, which goes whole.
- **Pacing applies only to the reply box.** `input` marked `typed` (keys pressed at the terminal)
  is written at once and holds nothing up behind it; every other `input`, and the keystrokes that
  answer a dialog, is paced.
- **Pane → box.** Whoever typed last wins the line. A reading whose words are the box's own, spaced
  differently, is the harness wrapping them (a wrap draws no space, and some harnesses cut a word
  across rows) and changes nothing. Any other reading is the desk typing, and replaces the box
  unless the box was written in within the last 1.9 s; then the box's words are typed over it. A
  box holding a file's label keeps its words, with the desk's line beside it. The box's own keys
  come back a frame or two behind it, so a line that disagrees is looked at only once they have.
- **Send** is `\r` alone when the pane already holds the line. Out of step, the pane's line is taken
  back with `back` — never with `clear`, which is `ctrl+c` on Claude and an exit on an empty one —
  and the reply typed in its place.

**The text is the operator's, reassembled from rows the harness drew.** All three harnesses wrap at
a word and draw nothing for the space they broke at, and a newline the operator wrote looks the
same on the screen — so a row filled to the wrap column broke at a space if it holds one and inside
a word if it does not, a row whose next word would not have fitted broke at a space, and a row that
stopped short of a word that would have fitted was ended by the operator (#564). Spaces typed
before the caret are part of the line. A placeholder painted after the caret — Claude's `Try "…"`
and its suggested next prompt, Codex's `Ask Codex to do anything` — is drawn faint, so a faint
remainder is an empty box and anything else is the operator's line with the caret at its front
(#565).

**A harness whose composer has not been probed publishes nothing**, which is the same conversation
this protocol described before desk lines existed. Today that is `claude`, `codex` and `agy`; every
other agent kind serves its transcript and nothing more.

### `convo.sub`
```jsonc
client -> node  { "t": "convo.sub", "pane": "01J/w1:p1", "id": "<handle>", "before": null }
node -> client  { "t": "convo", "pane": "01J/w1:p1", "sub": "<handle>", "fresh": true, "turns": [...] }
```

A page of a conversation the pane's agent **launched**, named by the handle a `sub` block carried.

**The node then follows it.** A subagent's transcript grows while it runs and the reason to open
one is to watch it work, so what it grows by arrives as `convo.turn` carrying the same `sub`:

```jsonc
node -> client  { "t": "convo.turn", "pane": "01J/w1:p1", "sub": "<handle>", "turns": [...] }
```

One at a time, and only while the reader has it open: asking for another replaces it, leaving the
pane replaces it with nothing, and a client that never opens one costs the node nothing. `sub` is
absent on the pane's own turns and always was, so an installed client only ever receives the frame
it already understood.

A turn carrying `sub` is **appended**, replaced by id — not merged the way a page is. A page runs
backwards and files what the reader does not hold above what they do; a transcript still being
written runs forwards, and merging it the page's way puts the newest step above the ones taken
before it. That is the same distinction `convo` and `convo.turn` already carry for a pane's own
conversation.

Its own verb rather than a field on `convo.load`, so a node that has never heard of it ignores the
frame exactly as it ignores any other unknown `t`. The page it answers with is an ordinary `convo`
frame wearing one additive field, `sub`, and it is **always `fresh`** — a launched conversation
shares no turn id with the pane's own, so there is nothing for a client to merge it into. A page
without `sub` is the pane's own and looks precisely as it always did.

`id` is opaque, minted by the node that served the turn, and resolved by handing it back. It is
**not** a path and must not be built by a client: the node proves the file it resolves to sits
under the session tree of the transcript *this node* derived for *this pane*, which is a fact the
request has no say in. Everything else is `not_found`, in the one wording every refusal here uses.

### `convo.input`
```jsonc
node -> client  { "t": "convo.input", "pane": "01J/m:s1", "id": "m-7f3a", "state": "kept", "text": "muffit had already taken it" }
```

Where an `input` that carried an `id` stands, to the socket that sent it. A conversation source that
takes `input.unqueue` answers every such message and every take-back. `state` is an open word:

| | |
|---|---|
| `queued` | the source has it, and may not have read it |
| `done` | it was a command, which has been run and leaves no record |
| `refused` | the source did not take it; `text` is why |
| `withdrawn` | taken back before it was read |
| `kept` | too late to take back: it has been read, or will be |
| `submitted` | the native pane's box it was typed into took it, which is not yet a turn |
| `unconfirmed` | its Enter went, and nothing the node can read says what became of it |

The last two, and `refused`, also answer the lone `"\r"` of a message typed into a native pane with an
agent in it, when that `input` carries the message's `id` (below). The node reads the box before the
Enter goes and for about two seconds after. A question on the screen is `refused` and no Enter is
written. A box that let its words go, or a `UserPromptSubmit` hook with the same words, is
`submitted`. A box that kept the Enter as a newline under the same words gets one more Enter, unless
anything has been written to the pane since; nothing is typed again. A harness with no measured box, a
box that cannot be read and one still holding the words are `unconfirmed`, which a client treats as no
answer. `text` is why, on `refused`.

A client puts a message's words back in its box on `withdrawn` and never on the press: until then they
may be read as well. A node that predates the frame answers nothing.

### `convo.tasks`, `convo.task`, `convo.follow`

`convo.tasks { pane, tasks }` is the whole list of what the source is running or has just ended, and
replaces the one held. `convo.follow { pane, id, from }` asks for a task's output, which arrives as
`convo.task { pane, id, at, text, start?, ended? }`: pieces of a stream, cut anywhere. `start` says
`text` is the beginning of what is served and whatever was held of that task goes; with it, `at`
greater than 0 says there was more before. A read-only device may follow, and a hub relays it.

A follow lives as long as one opening of the conversation, so a client with a task on screen asks
again at each `convo.abilities`, and `start` is what keeps that from doubling. `from` is always 0.

A Claude in a terminal is followed by its task file, `<id>.output`: the last 256 KiB from the start of
a line, then its growth, then `ended` once Claude no longer lists it running or its notification says
so (#656). An id that is not `[A-Za-z0-9_-]`, a link and a missing file are all answered
`ended.summary: "its output is gone"`, a file a running shell has not written yet once it ends. An
agent is opened by `convo.sub`. A node before this answered every follow on a terminal with
`not_found`; a client says that where the output would have been.

**What stands is stated at every opening.** A source speaks when something changes and a client keeps
what it last held, so after its own word each of `convo.live`, `.state`, `.trouble`, `.tasks`,
`.controls`, `.actions` and `pending` it did not say goes out once at nothing (a terminal's `pending`
excepted, which its screen or its hooks answer, and a Claude terminal's controls, read off its
footer). An older node never sends those, so a client drops its tasks with the socket.

### `convo.whole`, `convo.piece`

```text
client -> node  { "t": "convo.whole", "pane": "01J/w3:p2", "turn": "m9", "block": 1, "at": 0 }
node -> client  { "t": "convo.piece", "pane": "01J/w3:p2", "turn": "m9", "block": 1, "at": 0, "text": "@@ -1 +1 @@…", "next": 131072 }
```

A turn with blocks that were cut for their length carries
`"cut": [{ "block": 1, "bytes": 1048576, "added": 1, "removed": 1 }]`. `block` is an index into its
`blocks` and `bytes` the length of the whole text. An `md` or `code` block also has `shown`, the bytes of
the beginning that were sent, before the word on how much is left. A `diff` has `added` and `removed`
instead, counted over all of it: it is cut inside its lines, so its rest is read from `0` and replaces it.

- A `convo.piece` is at most 128 KiB of the block from `at`, a byte offset. `next` is where to ask from
  after it, and is absent on the last. A client asks for one when the one before it has arrived.
- `gone: true` says the node has no such block to give.
- `sub` on both names a launched conversation, which must be the one that is open.
- A hub older than this forwards neither, and a node older than this sends no `cut`.

### `convo.think`, `convo.thought`, `convo.sub.live`
```jsonc
client -> node  { "t": "convo.think", "pane": "01J/m:s1", "sub": "s1.s1", "id": "live", "open": true }
node -> client  { "t": "convo.thought", "pane": "01J/m:s1", "sub": "s1.s1", "id": "live", "start": true, "text": "The parser" }
```

**Thinking is sent as a size, and its words only to who opens them.** A recorded thought is a block,
`{ "b": "think", "id": "m2.0", "tokens": 840 }`. The one in progress is `live.thinking`, a token count
told every 50, with `live.thought` naming it: `"live"`, whichever message it belongs to. A thought
with no `id`, or a live one with no `thought`, has no words to ask for.

- `convo.thought` carries words in pieces, cut anywhere. `start` replaces what is held. A recorded
  thought is answered once; an empty `start` says its words are gone.
- `"live"` goes on, into the next message's thinking too, until `"open": false`. It lives as long as
  one opening of the conversation, so a client asks again at each `convo.abilities`, and for a
  launched conversation at each `fresh` page. Two clients of one node through one hub share it, and
  either closing it stops both.
- `sub` is the launched conversation's, absent for the pane's own. A read-only device may ask, and a
  hub relays both frames.

`convo.sub.live { pane, sub, live }` is `convo.live` for the launched conversation that is open.

### `convo.say`
```jsonc
client -> node  { "t": "convo.say", "pane": "01J/m:s1", "sub": "s1.s1", "text": "use tabs", "id": "<client id>" }
node -> client  { "t": "convo.said", "pane": "01J/m:s1", "sub": "s1.s1", "id": "<client id>", "ok": false, "text": "… it has finished (completed)" }
```

A message to a conversation the pane's agent launched, offered where the source declares `workers`
in `convo.abilities.input`: a muffit daemon of wire 3.12 and later. `convo.said` answers to the
client's `id`: `ok` is that the worker has been handed it, and `text` is why it was not. What the
worker read is a user turn of its own transcript, which may hold several messages that waited
together. It is a write, so a read-only device is `not_writer`, and sending the same `id` again
delivers nothing twice.

### `error`
```jsonc
{ "t": "error", "code": "not_writer", "message": "this device is read-only", "pane": null }
```
Codes: `not_writer` · `unknown_pane` · `node_offline` · `herdr_unavailable` · `bad_request` ·
`not_found` · `revoked` · `unsupported` (the node does not implement that op) ·
`stream_unavailable` (the herd is reachable and this pane's *screen* is not) ·
`session_unavailable` (a native session refused: it has ended, or its keeper is not answering) ·
`busy` (a Claude hand-over would stop a turn, a question or a command; `message` names it) ·
`worktree_dirty` (removing the worktree would lose changed files, or commits no ref has; `message`
counts them) · `git_nothing_staged` · `git_conflict` · `git_identity` · `git_auth` · `git_rejected` ·
`git_hook` · `git` (a `git.*` op git refused, `message` in git's words; docs/33) · `approval_required` (an agent's write its grant's mode sends to the operator; the
`error`, and the `managed` ack of a refused op, carry `approval`, the id to wait on; docs/28).

There is no `rate_limited` error code. Pairing throttling is an HTTP **429**, so nothing ever
emitted one and a client written to expect it was written against a code that does not exist.
Relayed errors are the one exception to this list being closed: a hub forwards a peer's `code`
verbatim, so a newer peer's code reaches a client unchanged rather than being dropped.

`herdr_unavailable` and `node_offline` are two facts, sent on their edges: `herdr_unavailable` when
a node's herdr goes (`online` falling), `node_offline` when nothing on the node can be served any
more — it is unreachable, or its herdr went and it keeps no native sessions. A herdr-only node
losing its herdr therefore sends both, as it always has; a node that keeps native sessions sends
only `herdr_unavailable`, and one first seen with no herdr but serving native sessions sends
neither (its `herd` entry already says so). An op addressed at a herdr pane on a node that is down
is refused with `node_offline` rather than left to time out; one addressed at a native pane is
refused with `session_unavailable`, never a herdr code. **Both carry `node`**, the id of the node
they are about:

```jsonc
{ "t": "error", "code": "node_offline", "message": "workbox is offline", "node": "01JWORKBOX" }
```

Additive and optional — absent is what every error carried before it, and absent is what a
pane-scoped or connection-scoped error carries still, so an installed client that has never heard
of the field behaves exactly as it did. It exists because **only the client can tell a fault from
an interruption**: a node going unreachable used to arrive with no subject at all, so a client
showed it the only way it could, as a strip over whatever screen was open — and a node the
operator was not looking at interrupted a pane on a different one. The node cannot know which
pane is on screen and must not guess. A client that reads `node` should say it loudly only when
it is about the node whose pane is in front of the operator, and otherwise leave it to the herd
screen, where `nodes[].online` and `nodes[].detail` already say the same thing quietly. A native
pane is not served by herdr, so `herdr_unavailable` about its node is not about the pane in front
of the operator either.

`stream_unavailable` is **not** an outage and is deliberately its own code: the node is answering,
the pane list is right, and only the frames are missing. It always names a `pane`, it carries the
same words as that pane's `herd` `detail`, and it is sent **once per fault**, on the edge — a
supervisor retrying for ever must not raise a strip for ever. Recovery has no frame of its own:
the `herd` entry clearing is what takes the notice down, and `error` has no form that means
*never mind*. A client that only knows the v1 code list shows `message`, which is the rule this
list already runs on, so a 0.1.9 phone gets the diagnosis and the fix in the error strip it
already draws.

`code` is an open string, not a closed enum: a client must handle an unrecognised code by showing
`message` rather than failing. `revoked` is one such: the node re-reads the device behind a live
socket, so a revocation or a Tier 0 expiry lands on the connection that is already open rather
than at the next handshake. `revoked` is followed by a close. A demotion to `readonly` is read on
the same path but is **not** an error and does not close anything — it arrives as `role`.

### `approvals` — what agent grants are waiting on the operator for
```jsonc
{ "t": "approvals", "items": [
  { "id": "01K…", "grant": "Claude on dev", "session": "~/dev/kob", // session: optional
    "action": "start",                                           // start · input · manage · read · write
    "node": "01J…", "cwd": "~/dev/kob", "pane": null, "summary": "cargo test",
    "state": "pending",                                          // pending · allowed · denied · lapsed
    "at": 1800000000, "expires_at": 1800000600 } ] }
```
Sent by the node an agent dialled (the hub), at greeting after `fleet.book` and on every change.
A person's device is sent every approval; an agent device only its own. A pending item lapses at
`expires_at` with no frame to say so, so a client hides it then. Answered and lapsed items stay
listed about two minutes. Never sent to a hub's own link. docs/28 §"Approvals come to the phone".
`also` (`{"action":"read","node":"01J…","cwd":"~/logs"}`), on a copy between two nodes, is the
other end, which the one answer covers. For `read` and `write`, `cwd` is the path itself.
`session` is the label the asking socket gave in `/ws?session=` (see Auth); one grant serves every
agent on its machine, so it is what tells two of them apart. Absent when the socket gave none.

## Client → server

```jsonc
{ "t": "watch",   "pane": "01J.../w3:p2", "scrollback": true, "conversation": true }
// Optional `reflow`: a native pane's primary screen and history re-laid at this width, without
// touching its PTY. See "Native sessions" below. Absent is the pane's own grid, as before.
{ "t": "watch",   "pane": "01J.../n:01k8…", "scrollback": true, "reflow": { "cols": 40 } }
{ "t": "unwatch", "pane": "01J.../w3:p2" }

// Input. Exactly one of text/b64/keys. text and b64 go to pane.send_text;
// `pane.send_text` takes a JSON string, so bytes that are not valid UTF-8 have no
// representation on the wire to Herdr. b64 is a convenience for control characters,
// NOT a raw-byte escape hatch: invalid UTF-8 is rejected with bad_request rather than
// mangled. Every escape sequence Herdr's key grammar rejects is UTF-8-safe, so nothing
// the key row needs is lost.
// keys goes to pane.send_keys and is limited to Herdr's grammar (probe #7).
// Anything Herdr's grammar rejects — Home, End, PageUp, PageDown, Insert, Delete — is sent as
// its escape sequence through text/b64 instead (probe #8/#9). Clients should prefer text.
{ "t": "input", "pane": "01J.../w3:p2", "text": "\u001b[5~" }
{ "t": "input", "pane": "01J.../w3:p2", "b64": "G1s1fg==" }   // must decode to valid UTF-8
{ "t": "input", "pane": "01J.../w3:p2", "keys": ["ctrl+c"] }
// Optional `typed: true` says the input was typed at the grid, by someone looking at the screen it
// lands on. Absent, it is a reply, and a reply into a harness that has not drawn its composer yet
// is held until it has (up to 8 s), because one written earlier does not submit (#535). Typed
// input is never held — but it still queues behind a reply that is, so it cannot land inside it.
// An installed client that predates the field sends none, and keeps the hold on everything.
{ "t": "input", "pane": "01J.../w3:p2", "text": "ls\r", "typed": true }
// Optional `paste: true` says `text` is exactly one bracketed paste, `ESC[200~…ESC[201~`. The
// pane's own node takes the frame off and writes the paste as the program there asked: framed for
// one that turned on bracketed paste (2004), and otherwise bare with each line ending in `\r`, as
// a terminal types it — so `read -s` or a password prompt gets the secret and not the escapes.
// A native pane (fleet runs and docker shells included) is read from its emulator's 2004. herdr
// says nothing of 2004 (#667), so a herdr pane is framed unless its terminal is in canonical mode
// (ICANON), which no program that turns 2004 on reads in; unknown is framed. A muffit pane's line
// editor reads the frame itself. Text that is not one whole paste is written as sent. The client
// keeps the frame on so a node that predates the mark, or a peer behind a hub that does, writes
// what every node always wrote; a hub relays the mark to the pane's node.
{ "t": "input", "pane": "01J.../w3:p2", "text": "\u001b[200~one\ntwo\u001b[201~", "paste": true, "typed": true }
// Optional `id` and `when`, from a conversation pane's composer. `id` is the message's own id,
// minted by the client: the pane queues the message under it and `input.unqueue` names it. Absent,
// the node mints one that client cannot name. `when` is the queue word: `now` preempts the turn in
// flight, `next` waits behind it; absent, the message goes when the conversation is idle.
{ "t": "input", "pane": "01J.../c:01k8…", "text": "and the tests", "id": "m-7f3a", "when": "next" }
// On a terminal the words are typed first and the `id` goes only on the lone "\r" that submits them,
// which a native pane's node answers with `convo.input`. Never on live typing or an answer to a question.
{ "t": "input", "pane": "01J.../n:01k8…", "text": "\r", "id": "m-7f3a" }
// Drop a queued message before it goes, by its `id`. A new `t` rather than a flag on `input`: a
// node that predates it ignores the frame, which leaves the queue as it was.
{ "t": "input.unqueue", "pane": "01J.../c:01k8…", "id": "m-7f3a" }

{ "t": "answer",      "pane": "01J.../w3:p2", "key": "1" }
// The NODE decides whether a submit key follows, per harness — Claude selects on the digit alone,
// Codex needs Enter (probe #43). A client sends only the key it was offered in `pending.options`.
{ "t": "answer",      "pane": "01J.../w3:p2", "key": "1", "id": "toolu_01ABC" }
// Optional `id`: the `pending.id` the press was for. A node refuses a press whose `id` is not the
// question standing now (`bad_request`, "that question has already been answered") and decides
// nothing. `answer.submit` takes the same `id`. Absent is a press for whatever stands.
{ "t": "answer",      "pane": "01J.../w3:p2", "key": "3", "text": "Mango, but only ripe ones" }
// Optional `text`: the words for an option offered with `text: true` (`pending` above). Refused
// on any other option. A node that predates it ignores the field.
{ "t": "convo.load",  "pane": "01J.../w3:p2", "before": "opaque" }

// Search this pane's WHOLE scrollback. `backward` defaults to true, the way `/` does in a pager;
// `from` is a starting point in rows from the live row and defaults to the bottom.
{ "t": "find", "pane": "01J.../w3:p2", "query": "panic", "backward": true, "from": 0 }
// Search this pane's WHOLE transcript — the same question one model up, answered in turns.
{ "t": "convo.find", "pane": "01J.../w3:p2", "query": "the width inference" }
// Per-pane, per-device preferences — zoom level, view choice, render mode. The node stores them
// against the device, so they follow you between browsers on the same enrolled device.
{ "t": "prefs", "pane": "01J.../w3:p2", "prefs": { "zoom": 1.6, "view": "terminal" } }
//   -> { "t": "prefs", "panes": { "01J.../w3:p2": { "zoom": 1.6, "view": "terminal" } } }
// `match` is the standing intent behind `pane.size`'s `match` mode (ADR 0013): "on" or "off", and
// *absent* means neither — the client's own viewport decides, and a desk-sized terminal view holds
// where a phone does not. An operator who touches the switch is stored as having touched it, which
// is what stops a default changing an answer they already gave.
{ "t": "prefs", "pane": "01J.../w3:p2", "prefs": { "match": "off" } }
// A write with no `pane` (or no `prefs`) stores nothing and just asks for the current set.
// `pane` must be a pane this node is serving (`unknown_pane` otherwise) and the *stored* blob must
// fit in 2 KiB (`bad_request`). Unbounded rows under an arbitrary id is a disk-fill, whatever the
// role, so the bound is on the write rather than on `readonly`. A node keeps at most 256 panes'
// preferences per device and drops the least recently updated first.

// The fleet book: commands run across this herd, and commands kept. Server -> client only; the
// writes are `manage` ops. See "The fleet book" below.
{ "t": "fleet.book", "recent": [ … ], "saved": [ … ] }

// The operator read this pane's finish, on this device. `at` is the pane's `updated_at` as the
// client saw it. The node keeps it (`<state>/reads.json`, the newest 256) and publishes a `done`
// pane whose `updated_at` matches — or that has none — as `idle` from then on, so every other
// client and the phone's notification see it read. No reply: the herd frame is the answer. A pane
// this node is not serving is `unknown_pane`. herdr's own `done` is not touched; only focus clears
// that, and Kampr does not focus (rule 3).
{ "t": "done.read", "pane": "01J.../w3:p2", "at": "2026-10-14T09:00:00Z" }

{ "t": "resync" }                       // node replies with herd + grid.reset for every watched pane
{ "t": "ping", "n": 7 }                 // -> {"t":"pong","n":7}
```

There is **no resize message on the client socket**, and there will not be one: a resize is not
something a viewing client does. Reshaping a pane is a `manage` op — `pane.size` — asked for
explicitly, like every other structural action ([ADR 0012](adr/0012-one-deliberate-resize-behind-a-panel.md)).
A desk-sized terminal view holding a pane at its own geometry is the same op under a standing
intent the operator set, not a second path ([ADR 0013](adr/0013-a-standing-intent-to-match-the-view.md)).

**A `prefs` write is a merge, not a replacement.** It names the keys it is changing and leaves the
rest of that pane's blob alone, so a client that stores a zoom does not thereby forget the view.
`null` as a value **removes** that key — with a merge there is no other way back. Two writes:

```jsonc
{ "t": "prefs", "pane": "01J.../w3:p2", "prefs": { "view": "conversation" } }
{ "t": "prefs", "pane": "01J.../w3:p2", "prefs": { "zoom": "2" } }
//   -> { "t": "prefs", "panes": { "01J.../w3:p2": { "view": "conversation", "zoom": "2" } } }
{ "t": "prefs", "pane": "01J.../w3:p2", "prefs": { "view": null } }
//   -> { "t": "prefs", "panes": { "01J.../w3:p2": { "zoom": "2" } } }
```

**The node pushes `prefs` unasked, as the third frame of the greeting** — after `hello` and `herd`,
on every connection, whether or not anything is stored (`{"panes":{}}` when nothing is). There is no
other way for a client to learn the zoom it left a pane at, and a client that has to ask has already
painted the pane at the wrong size. A client must therefore expect a `prefs` frame it did not
request, and must not treat the first one on a socket as the answer to its own write.

Values are opaque to the node: it stores and returns whatever JSON it is given, so `"1.6"` and
`1.6` both round-trip and a client should read either.

### `approve` — a person answers an agent's approval
```jsonc
{ "t": "approve", "id": "01K…", "decision": "allow" }   // allow · always · deny
```
A `full` device only; anything else is refused `not_writer`. An approval already answered or lapsed
is `not_found`. `always` writes a rule into the grant first (a start: its node and directory;
typing and other changes: its node), as a plain `allow` does under `ask_new`. Otherwise an allow
permits the one write it was for, once.

### `find` — the whole scrollback, not the rows anybody holds

```jsonc
{ "t": "find", "pane": "01J.../w3:p2", "query": "panic", "total": 400, "current": 0,
  "matches": [
    { "from_bottom": 2500, "col": 4, "end_from_bottom": 2500, "end_col": 9, "text": "…panic at…" }
  ] }
```

**Positions are rows from the live row, and that is the whole reason they are usable.** The node's
history indexing and a client's ring indexing are different spaces, but both are contiguous and both
end on the same row — so `from_bottom` means the same thing at each end without either having to
know the other's numbering.

**`total` is every match; `matches` is a capped list.** The node reads each listed hit's row back
one at a time, so a search of four hundred rows says four hundred and hands over the first few
rather than making four hundred round trips to say so. A client shows both.

**`text` is the row the hit is on**, which is what makes a result deeper than the client's own ring
worth listing at all: it can be read even where it cannot be scrolled to.

The node answers this by asking herdr's `pane.copy_search` rather than by searching the ring it
holds, because the ring is a window: `pane.read recent` caps at 1000 rows with no offset (probe
#51/#511). A provider with no herdr behind it — a fleet run's pty — answers with no matches and a
`total` of zero rather than an error, because "nothing to search" is not a failed search.

**`find` is the one verb on this wire that owes an answer, and the only one gated on a capability.**
Everywhere else, an unknown `t` being ignored is exactly what lets a newer client talk to an older
node. Here it is not: an ignored `find` is a search that never comes back, with nothing on the
client to say why — and the phones this ships to update on their own schedule, so a client newer
than its node is the ordinary case rather than the exotic one. So a client offers the affordance
only when `hello.caps.find` is true, and hides it otherwise, which is the same rule the passkey
button follows. **Across the mesh the hub asks the same question of the peer**, from that peer's own
`hello`, exactly as it does for `att.fetch`: a `find` aimed at a pane on a node too old to answer is
refused `unsupported` at the hub rather than relayed into silence.

### `convo.find` — the whole transcript, not the page the reader opened on

```jsonc
{ "t": "convo.find", "pane": "01J.../w3:p2", "query": "scrollbar", "total": 41,
  "matches": [
    { "turn": "a-98", "role": "assistant", "at": "2026-09-12T02:14:08Z", "from_end": 2,
      "hits": 1, "text": "…the scrollbar column is the one it keeps back…" }
  ] }
```

**This is `find` one model up.** `find` searches the scrollback herdr retains and answers in rows
from the live row; this searches the transcript the harness wrote and answers in **turns**. Both
exist because they are different histories: a pane's scrollback is what was drawn on it, and its
transcript is what the agent recorded, which outlives any number of `clear`s.

**Why it is a node question at all.** A conversation opens on a page of forty turns and pages
backwards only as the reader reaches the top (`convo.load`), so a client searching what it holds is
searching the newest page — and it cannot know by how much its count is short. The node holds the
whole folded transcript, and searching all of it costs **6–9 ms, and 28 ms for a query that is not
in it** on a 28 MiB, 2459-turn session — measured, because the first cut of it cost 380 ms with the
pane's conversation lock held (probe #541).

**`turn` is the coordinate, and it is the one a client can act on.** It either holds that turn
already, or it pages backwards with `convo.load` until it does — the same walk the reader makes by
scrolling, which keeps what the client holds contiguous. `from_end` is how many turns back the hit
is, so that walk is bounded and a hit can say how old it is before anybody holds it.

**`total` is every matching turn; `matches` is a capped list, newest first.** A turn is one result
however many times it says the word, and `hits` says how many. Newest first because that is the end
the reader is standing at and the direction paging goes.

**`text` is the line the first match is on**, clipped around the match rather than shipped whole —
a tool's output is one `text` field and can be thousands of columns. It is what makes a hit deeper
than the client's own window worth listing: it can be read where it cannot yet be scrolled to.

**What is searched is what a client draws.** A card's own header rather than the marker it replaced,
a tool's label rather than its output, a launched conversation's type and title rather than its
turns — those belong to another transcript and are not on this screen to be found. A hit the count
promises and the screen cannot show is the same defect as a count that is quietly short.

**It owes an answer, so it is gated like `find`.** `hello.caps["convo.find"]` is the node saying it
has the verb; a client without that promise keeps its own search over the turns it holds and says
so (it reads `1/7 so far` rather than `1/7`). A pane with no transcript open is answered
`not_found` rather than left silent, because silence is the one thing a client cannot tell from a
search still in flight. Across the mesh the hub asks the peer's own `hello` the same question and
refuses `unsupported` rather than relaying into silence — and it asks it *separately* from `find`,
because a peer can be new enough for one and predate the other.

### The fleet book

What this node remembers about fleet runs: up to five commands recently run, and however many the
operator has kept. Pushed unasked as the fourth frame of the greeting and again after **every**
change, from whichever socket made it — so two devices looking at the same node at once do not
disagree about what is saved.

```jsonc
{ "t": "fleet.book",
  "recent": [ { "id": "01JBOOK…", "args": ["pacman -Syu && reboot"], "at": 1774000000 } ],
  "saved":  [ { "id": "01JBOOK…", "args": ["kampr","update"], "cwd": null,
                "label": "update everything", "at": 1774000000 } ] }
```

**An entry is rendered by joining `args` with spaces, and a typed line is stored as its single
argument.** That is what keeps the book readable on a client from before `fleet.run` had a
`command`: `["pacman -Syu && reboot"]` joins back to exactly what was typed, pipe, quotes and all,
with no new field for an old client to not know about. Splitting such a line into words to make it
look argv-shaped would render `echo "hello world"` as `echo hello world` and lose the thing that
made it one argument. An entry written by an older client is still a real argv and still renders the
same way; pressing it stages its joined text, which is what a client sends now.

**The book belongs to the node, not to the device.** Every other stored thing on this wire —
`prefs`, push subscriptions, push rules — hangs off the device row, and a device row *is* the
identity in the node's schema: there is no account above it, so an operator's phone and their
desktop are two of them. A book kept that way would be empty on whichever one they picked up
second, and following them between devices is the whole point of storing it on the server. It is
also why it is not per-herd: a peer dials outbound to a hub and has no inbound path
([ADR 0007](adr/0007-peers-dial-outbound-to-a-hub.md)), so every device is paired against the one
reachable node and the book lives there.

**An entry is a command, not a run and not a host selection.** The stored `args` and the working
directory are what make two entries the same; nothing about which machines it reached is stored. A run is
fanned out to every host reachable when it starts, that set is different next week, and an entry
pinning last week's would offer to run somewhere that no longer exists. The count a run is about to
reach is resolved fresh and shown before it goes.

**`recent` is written when a `fleet.run` is acknowledged, not when it finishes.** Whether a command
worked is knowable only per host and only on the host that ran it, so a node deciding for five
machines having seen one would be a check answering its own question ([#233](./03-probe-log.md)) —
and it would be wrong where it *could* see, because answering `n` to `sudo pacman -Syu` exits
non-zero everywhere and is a perfectly good command. What bounds a list of typos instead is that it
holds five, deduplicates, and every entry can be deleted.

A command already in the book is **moved, not copied**: one fan-out is one `fleet.run` per host and
one entry, re-running a command lifts it to the top, and re-running a *saved* one leaves it saved
rather than putting it in both lists.

**A secret-shaped command is not written to `recent` by itself.** A command line can carry a
credential — `TOKEN=… ./deploy`, `--password=…`, `Authorization: Bearer …` — and nothing the
operator pressed asked for the history, so the automatic half declines the shapes it recognises.
**This is a blast-radius reduction and not a filter**: a positional secret (`./deploy hunter2`) is
invisible to it, and the shapes it cannot see are enumerated in
`crates/kampr-node/tests/fixtures/secretish.json`, which the node and the Compose client both read
so their behaviour and their warning cannot drift. An *explicit* `fleet.save` of such a command is
accepted — the operator pressed it, and a rule they cannot get past on their own machine is one
that gets removed — and the client says what it saw before they press.

Three things curate it, and the writes are `manage` ops so they get the role gate, the audit line
and the `managed` ack every other write on this socket gets:

```jsonc
{ "t":"manage", "op":"fleet.save", "args":["kampr","update"], "cwd":null,
  "label":"update everything" }                                   // keep a command
{ "t":"manage", "op":"fleet.save", "entry":"01JBOOK…", "label":"…" }  // keep one already in the book
{ "t":"manage", "op":"fleet.drop", "entry":"01JBOOK…" }               // remove one, either list
```

**`entry` and never `at`.** `at` is what the node routes on, and a book entry names no host — a
`fleet.drop` carrying one in `at` would be relayed down a mesh link looking for the node that owns
an id no node owns. For the same reason a book op carrying a `node` is **not** relayed: it is
always this node's book. `fleet.save` acks the entry's id.

Promotion is by `entry` rather than by argv so a command cannot end up in both lists: re-deriving
"the same command" from a re-typed line is a second chance for the two ends to disagree. A saved
entry keeps its id when it is promoted, and `label` is optional — it never replaces the command,
which a client must always show, because a name that hides what is about to run on every machine in
the herd is a trap.

A read-only device is sent the book and refused both writes with `not_writer`. It can already read
every command in every pane, so hiding the list would cost a feature and fix nothing; the refusal
is on the write.

## Ordering and recovery

- Per pane the node sends exactly one `grid.reset` before any `grid.patch`, and re-sends `grid.reset`
  after any gap it cannot patch across (observer restart, herdr reconnect, native geometry change).
- **`grid.reset` is sent once the stream exists, never before it.** The geometry is a promise that
  rows are coming; a pane the node cannot stream gets `error{stream_unavailable}` and a `detail` in
  the herd instead, and no grid at all until it can keep the promise.
- Geometry changes arrive as a fresh `grid.reset` with new `cols`/`rows`. Herdr's own `full:true`
  frames map to this one-to-one, and cost nothing: only the first frame of a stream is `full`
  (probe #53).
- **The node polls to notice a desk resize.** No Herdr event fires when the attached client resizes —
  verified across six event types and three confirmed geometry changes (probe #52). `layout.updated`
  covers structural change only. Clients see the same `grid.reset` either way.
- **Reconnect is cheap by construction**: a full grid is ~3 KB and Herdr coalesces bursts to end
  state (probe #23/#25), so there is never a backlog. Clients render their cached last grid
  immediately, marked stale, and swap on the `grid.reset`. No spinner.
- The node drops a slow client's `grid.patch` queue and sends one `grid.reset` instead of buffering.

## The terminal surface always fills the viewport

A client must never letterbox a pane. Blank space below the last row is a bug, not a layout.

- **Scrollback and the live grid are one continuous surface**, not two panels. History scrolls up out
  of the top; the live viewport sits at the bottom and stays pinned there unless the user scrolls
  away. There is no divider and no separate scrollback mode.
- **A terminal client has no zoom**, so a pane another window is holding shorter than this one, with
  no ring to fill the rest, starts at the top of its box and leaves the rest blank below it.
- **Default zoom fills at least one axis.** Compute `max(fit-width, fit-height)` and pan the other,
  rather than `min(...)`, which is what produces letterboxing. A user may zoom further out, but the
  default never leaves a margin.
- **When a pane has no ring** (alt-screen, so `scrollback_rows == 0`) there is nothing above the grid
  to fill with, so fill-height wins and the surface pans horizontally — **but the fill counts the
  deepest ring the pane has shown, not the one it is holding now.** The two answers are two sizes
  for one pane, and a harness picks between them by starting: it takes herdr's ring away for as long
  as it holds the screen and hands the same rows back on exit (#498), so a `claude` that came and
  went halved the pane and put it back under an operator who had touched nothing. A ring that goes
  away has not made the pane shorter — and the surface keeps its **height** too, holding the space
  the missing rows will come back into, so the end of the record stays on the bottom of the screen
  where a follower rests instead of being hauled a screen up it and dropped back. `scrollback_rows
  == 0` says
  only that there is no history *above* the grid — the live grid comes off the observe stream and is
  unaffected — so it is not a reason to show a pane on any surface other than the one this device
  last chose for it. A pane opens on its remembered `view`, and on the terminal when it has none.
- **No fixed row budget in the UI.** The node's ring bound is a memory limit, not a display one, and
  it is configurable — a client must not impose its own cap on top.
- Full bleed on every breakpoint: the terminal reaches the edges, with chrome floating over it rather
  than insetting it.
- **Paint bleeds; content insets.** These are two different rectangles and conflating them is what
  produces either a letterbox or an unreadable row hidden under the key row. The terminal *paints*
  edge to edge, so rows run under the header and the key row and nothing is ever blank. The
  *scrollable content* is inset by the chrome, so the pinned last row settles clear of it and no row
  is permanently obscured. Same semantics as safe-area insets on a phone, and the reason chrome can
  stay opaque.
- **Fill is computed against the paint rectangle**, not the inset one — otherwise the insets
  reintroduce the letterbox they exist to avoid.
- **Selection is by long-press and drag**, with handles at each end and a floating Copy action —
  the same idiom as selecting text anywhere else on the phone. Selection is **linear** by default,
  flowing across intervening rows like a paragraph; block selection is a secondary mode.
- **Copied text is the logical text, not the painted grid.** Strip each row's trailing padding, and
  join rows that are a soft wrap of one logical line. A path or URL copied with a newline through the
  middle of it is worse than not copying at all.
- **Links are tappable, and the data is already there.** A cell carries `link` into the pane's link
  table, so an OSC 8 hyperlink is a real harness-declared URI — one that `pane.read` drops and the
  frame stream preserves (probes #36, #37). Bare URLs in cell text are detected too, but **detected
  is not declared**: match a strict scheme conservatively, run detection over *logical* lines so a
  URL wrapped at the grid edge is not missed, and never auto-navigate. Pane output is
  attacker-influenceable.
- **Paste must supply its own bracketed-paste framing.** `pane.send_text` writes raw bytes with no
  framing (probe #9), so a multi-line paste without `ESC[200~` / `ESC[201~` executes line by line in
  a shell instead of arriving as one block.
- **Tapping the grid raises the keyboard.** No button summons it: a "show keyboard" control is a
  workaround for focus not working, not a feature. The tap gesture must lose to drag, so panning the
  grid does not toggle the keyboard on every flick.
- **Touch targets are 44 dp in portrait and 36 dp in landscape.** The 44 dp guideline assumes a
  one-handed reach; a landscape key row is a two-thumb precision posture at the screen edges, and
  44 dp there costs a quarter of a 390 dp-tall screen. The second landscape row is also collapsible,
  with the state remembered — a user who wants maximum terminal can drop the symbols row without
  losing the inverted T.
- **The key row docks flush to the keyboard**, with no space between them — it is an accessory to the
  keyboard and reads as part of it. Track `visualViewport.height + offsetTop` live through the
  show/hide animation; laying out against `window.innerHeight` or a fixed inset produces exactly the
  gap this rule exists to forbid. On Android use the animated `WindowInsets.ime`, not
  `navigationBars`, which leaves a static gap the height of the nav bar.


## Herd management

Everything you would do at the keyboard. Additive to v1 — a node that does not implement these
replies `error{code:"unsupported"}`, and a client hides what a node's `hello.caps` does not claim.

`hello.caps` gains `"manage": true` when the node exposes them.

```jsonc
// Structure. `at` is a pane, tab or workspace id depending on the verb.
{ "t": "manage", "op": "workspace.create", "node": "01J...", "label": "kampr", "cwd": "~/dev/kampr", "env": {} }
{ "t": "manage", "op": "tab.create",       "at": "01J.../w3",    "label": "tests", "cwd": "~/dev/kampr" }
// `at` for tab.create is a WORKSPACE id. Nodes accept a tab id too and derive its workspace.
{ "t": "manage", "op": "pane.split",       "at": "01J.../w3:p2", "direction": "right", "ratio": 0.5, "cwd": null }
{ "t": "manage", "op": "pane.zoom",        "at": "01J.../w3:p2", "mode": "toggle" }

// The one op that reshapes a pane's PTY, and the only caller of `terminal session control` in the
// product (ADR 0012). `mode` defaults to "once": claim, resize, release, then *measure* — on a pane
// with a desk attached the geometry is restored the moment the claim goes (#19), and the ack says
// `kept` and `measured_rows` rather than echoing what was asked for. "hold" keeps the claim so the
// size survives there, at the cost of that desk rendering wrong while held (#298); "release" ends
// one. Refused below 80x24, because a headless resize persists (#219, #305) and a pane fitted to a
// small screen would stay that narrow for everybody.
{ "t": "manage", "op": "pane.size",        "at": "01J.../w3:p2", "cols": 200, "rows": 50 }
{ "t": "manage", "op": "pane.size",        "at": "01J.../w3:p2", "cols": 200, "rows": 50, "mode": "hold" }
{ "t": "manage", "op": "pane.size",        "at": "01J.../w3:p2", "mode": "release" }

// "match" is "hold" with an owner and an undo, and it is what a desk-sized terminal view sends to
// keep a pane at its own geometry for as long as it is open (ADR 0013). The hold belongs to *this
// websocket*, so it ends when the socket does however it ends — a closed laptop is a socket that
// stops answering, and nothing the client remembered to send is what releases it. The ack carries
// `lease`, and a `release` that names one lets go of that hold and no other, so a viewer displaced
// by a newer one cannot take the newer one's hold down with it. Same floor, same measurement rule.
{ "t": "manage", "op": "pane.size",        "at": "01J.../w3:p2", "cols": 200, "rows": 50, "mode": "match" }
{ "t": "manage", "op": "pane.size",        "at": "01J.../w3:p2", "mode": "release", "lease": 7 }
// "grow" is "match" for a view below the desk threshold, and it is what a phone sends by default:
// the node enlarges only the dimensions the pane is short of — `cols` and `rows` are the view's, and
// the target is max(pane, view) per dimension, measured at the node against the pane's honest
// geometry. No floor, because nothing is made smaller than the pane already was. Against this
// socket's own hold it measures what that hold will put back, so a view that no longer needs more
// than the pane has lets the hold go. A pane already at least the view both ways is acked `ok` with
// `held: false` and nothing is claimed. A node that has not promised `caps["pane.grow"]` is never
// sent one: it would refuse it as an unknown mode.
{ "t": "manage", "op": "pane.size",        "at": "01J.../w3:p2", "cols": 45, "rows": 50, "mode": "grow" }
// A `release` with no `lease` lets go of whatever is standing, which is the panel's meaning of it.
// A node scopes its own clients' releases for them: a socket that is matching a pane has its bare
// `release` narrowed to that socket's hold before it runs.
//
// Server → client: somebody else took a pane this socket was holding — another socket's `match`,
// `grow` or plain claim, or the panel's bare `release` — and `lease` is the one it ended. A client
// stops saying the pane is held and asks again the next time somebody comes back to the window,
// never at once (ADR 0013 point 2). The socket's next bare `release` for that pane is acked and
// dropped: it was sent for the lease that is gone, and run it would let go of the hold that took
// it. A peer's link to its hub is every viewer behind the hub, so the peer sends this up the link
// for each of the link's leases it ends, including one another viewer through the same link
// replaced, and the hub hands it to whichever of its sockets holds that lease on that pane.
{ "t": "hold.lost", "pane": "01J.../w3:p2", "lease": 7 }
{ "t": "manage", "op": "rename",           "at": "01J.../w3:p2", "label": "build" }   // null clears, panes only
{ "t": "manage", "op": "close",            "at": "01J.../w3:p2" }                     // pane | tab | workspace
{ "t": "manage", "op": "focus",            "at": "01J.../w3:p2" }

// Agents. `kinds` come from the node, not a hardcoded client list — 20 on a typical host.
{ "t": "manage", "op": "agent.start", "at": "01J.../w3:p2", "kind": "claude", "name": "reviewer", "args": [] }

// Worktrees — Herdr has first-class git support and it maps straight through.
{ "t": "manage", "op": "worktree.create", "node": "01J...", "cwd": "~/dev/kampr", "branch": "feat/x", "base": "main" }
{ "t": "manage", "op": "worktree.open",   "node": "01J...", "path": "~/dev/kampr-feat-x" }
{ "t": "manage", "op": "worktree.list",   "node": "01J...", "cwd": "~/dev/kampr" }          // or `at`, a pane in it — see "Worktrees"
{ "t": "manage", "op": "worktree.remove", "node": "01J...", "path": "/home/me/dev/kampr-feat-x" }

// Clear a pane's screen and scrollback, keeping the line its cursor is on — see "Clearing a pane".
{ "t": "manage", "op": "pane.clear",      "at": "01J.../w3:p2" }

// Layouts. `layout` is Herdr's own nestable split tree, opaque to the client.
{ "t": "manage", "op": "layout.export", "at": "01J.../w3:t1" }
{ "t": "manage", "op": "layout.apply",  "at": "01J.../w3:t1", "layout": { } }
// `layout` is either Herdr's `layout.export` reply verbatim or just its `root` node; both accepted.

// Named sessions are separate Herdr servers, so this one shells out on the node rather than
// calling a socket method. Same shape to the client; only the node knows the difference.
{ "t": "manage", "op": "session.create", "node": "01J...", "name": "agents" }
{ "t": "manage", "op": "session.stop",   "node": "01J...", "name": "agents" }
```

### Native sessions

A terminal Kampr keeps itself, with no herdr behind it ([`17-native-sessions.md`](./17-native-sessions.md)).
It is an ordinary pane in every other respect — watched, scrolled, searched, typed into and resized
with the messages every pane takes — and its id is `<node_id>/n:<session id>`. What marks one is
`"provider": "native"`, and the five fields beside it are present **only** on such a pane:

```jsonc
"provider": "native",
"session_id": "01k8…",          // the keeper's own id: what `kampr attach` and `kampr ls` print
"on_desk": "w1:p3",             // ABSENT unless a `kampr attach` in a herdr pane is showing it
"detached": true,               // nothing is showing it anywhere but through a node
"size_holder": "phone:pixel",   // ABSENT until somebody claims a size; "spawn", "attach:<pid>", "phone:<device>"
"exited": { "code": 0 }         // ABSENT while it runs; `signal` instead of `code` for a kill, `{}` when
                                // the keeper died without recording either
```

An ended session **leaves the herd at once**, whatever its status: a shell left with ctrl+d ends
with its last command's code. Its status goes to the history, and its pane id is still watched,
searched and read from there, read-only — see "Session history" below. `exited` is on a session the
herd still lists only while it is on its way out, or when its keeper died with no status recorded.

`cmd` is the PTY's foreground process. `argv` follows `[naming] send_argv` exactly as on a herdr pane,
and so does `label` when the session was given none: a label made of the command line would be the
command line.

`agent_status` is measured from output rather than scraped: `working` while the program has written
something in the last 1.5 s (keystroke echo excluded), `done` once that stops until something is
typed, `idle` otherwise, and `blocked` when an agent's screen reads as one of the dialogs `pending`
recognises. An ended session is never `working`. `agent`, and the harness behind it, come from the
PTY's foreground process (`claude`, `codex`, `omp`, `pi`, `agy`).

```jsonc
{ "t":"manage", "op":"native.create", "node":"01J…",
  "command":"claude --resume",        // a line for the login shell, as on fleet.run …
  "args":["htop","-d","10"],          // … or an argv; neither is the login shell itself
  "cwd":"/home/dbrain/dev/kampr", "label":"review",
  "cols":100, "rows":30,              // both or neither, 80x24 when absent
  "desk":true, "at":"01J…/w3:p2" }    // also show it in a herdr pane, beside `at`
{ "t":"manage", "op":"native.close",  "at":"01J…/n:01k8…" }   // hang it up (SIGHUP to its process group)
{ "t":"manage", "op":"native.forget", "at":"01J…/n:01k8…" }   // move an ENDED session into the history
{ "t":"manage", "op":"native.desk",   "at":"01J…/n:01k8…" }   // show it in a herdr pane again
```

`native.create` acks the pane it made, as `fleet.run` does, and is routed by `node`. With
`"desk": true` it is also shown on the desk: beside `at`, or in a new workspace of its own when there
is no `at`, never as a split of whatever the desk has focused. A desk herdr cannot give is
`herdr_unavailable` and makes no session.

A session leaves the herd by itself once it ends, after `native.close` or with any status, as a
herdr pane does when its shell exits, and is archived on the way (docs/30). `native.forget` is for
one whose keeper died without a status, and refuses a session that is still running.

#### Resume after a reboot

A program in a native session may register the command that brings it back (`OSC 7577`,
[docs/25](./25-program-resume.md)), and the node records `claude --resume <id>` for a Claude it finds
in one; a keeper and its log are on tmpfs, the records are not. Under
`[native] resume_shells`, off by default, one that registered nothing is kept as a shell: its directory,
its place and its last screen. After a
boot, or the crash of its keeper, what is left is listed and started on request, both routed by `node`:

```jsonc
{ "t":"manage", "op":"native.resumable", "node":"01J…" }
// ack: { "t":"managed", "op":"native.resumable", "ok":true,
//        "resumable":[ { "id":"01k8…/74877", "label":"work", "argv":["nvim","-S","/home/u/s.vim"], "cwd":"/home/u" },
//                      { "id":"01k9…/shell", "shell":true, "label":"build", "workspace":"My API",
//                        "argv":["/usr/bin/zsh","-l"], "cwd":"/home/u", "ended":1796000000 } ] }
{ "t":"manage", "op":"native.resume", "node":"01J…", "id":"01k8…/74877" }   // acks the new pane's `id`
{ "t":"manage", "op":"native.resume.dismiss", "node":"01J…", "id":"01k8…/74877" }   // spends it unrun
```

`argv` is a list and is run as one, never through a shell; a client shows each element escaped. A
record is listed only while its session is gone or lost, its `cwd` exists and no resume was tried; one
`native.resume` spends it whatever becomes of the run, and a second is `bad_request`. A `shell`
record is listed where none of its session's programs is, `ended` is unix
seconds, and resuming it opens `argv` in `cwd` with the old screen above it as text; it is spent only
once the shell has started. A client that does not know `shell` shows its `argv` and can still send
both verbs. Without `resume_shells` none is listed and
a `/shell` id is `bad_request`, naming the setting. A lost session is never a pane: it is what is listed
here, and goes to the history (docs/30) once the last record it left is spent, unless what was resumed
starts with its screen. Under
`[native] resume = "auto"` the node starts at start those a boot or a dead keeper took; one whose program
a signal killed is only listed. Under `"off"` (or as root) nothing is stored and both answer empty or
refuse. `native.resume.dismiss` spends a record the way a
tried one is spent, without running it, and a second is `bad_request`. The client asks
`native.resumable` of each reachable node that keeps sessions, once per socket and again when a node
drops out of the herd and comes back or its `resumes` moves, which is how a record spent on one device
leaves the others, with the node in the `rid` (the ack names none), and draws the
answer as that node's **Resume after reboot** group; a node that refuses the op shows nothing.

#### Workspaces, tabs, agents, worktrees and layouts of Kampr sessions

The structure ops are Kampr's as well as herdr's (docs/17 §5). One goes to herdr when its `at`
names something of herdr's or it says `"provider": "herdr"`, and to Kampr when its `at` names a
Kampr session, workspace (`kw:…`) or tab (`k:…`), when it says `"provider": "native"`, or when it
names nothing at all — Kampr first, herdr on or not. A herdr op on a node with herdr off is
`herdr_unavailable`, "herdr is off on this node".

```jsonc
{ "t":"manage", "op":"workspace.create", "label":"api", "cwd":"~/dev/api" }       // a workspace and its first session
{ "t":"manage", "op":"tab.create",       "at":"01J…/kw:api" }                      // a session as a new tab of it
{ "t":"manage", "op":"native.create",    "args":["sh"], "workspace":"api" }        // joins by id or name; a new name makes one
{ "t":"manage", "op":"agent.start",      "kind":"claude", "at":"01J…/n:01k8…", "args":["--resume"] } // where `at` is; split beside it only with a `direction`
{ "t":"manage", "op":"worktree.create",  "cwd":"~/dev/api", "branch":"feat/y", "base":"main" }
{ "t":"manage", "op":"worktree.open",    "path":"~/.kampr/worktrees/api/feat-y" }
{ "t":"manage", "op":"layout.export",    "at":"01J…/k:01k8…" }                     // ack carries `layout`
{ "t":"manage", "op":"layout.apply",     "at":"01J…/kw:api", "layout":{ "root":{ "type":"split", … } } }
{ "t":"manage", "op":"rename",           "at":"01J…/kw:api", "label":"backend" }
{ "t":"manage", "op":"close",            "at":"01J…/kw:api" }                      // every session in it; a tab id closes a tab
```

Each creating op acks the first session it made as its `id`. A Kampr session's pane carries
`workspace`, `workspace_id`, `tab` and `tab_id` as a herdr pane does: the workspace by name and
`kw:` id, the tab numbered `1`, `2`… oldest first and named by `k:` and the session it began with.
`agent.start` runs only the harnesses Kampr reads the conversations of whose binary is on the node's
PATH, listed as `caps.native_agents`. A worktree is checked out at
`~/.kampr/worktrees/<repo>/<branch, / made ->` (herdr's own shape, #617) with one session in it,
labelled `label` or the branch.

**Nothing joins a workspace unasked.** A worktree's session is in one only when `workspace`, or an
`at` that is a workspace, names it; an `at` that is a pane says only which repository. `agent.start`
takes its directory and its workspace from `at`, and is split beside it only when `direction` (`right`
or `down`) is there. A `kw:` id nobody has is `bad_request`, never a new workspace.

`layout.export` gives herdr's tree (#47) with each leaf's `cwd` and `command`, and
`layout.apply` starts a session per leaf as a new tab.

#### Worktrees

```jsonc
{ "t":"manage", "op":"worktree.list", "node":"01J…", "cwd":"~/dev/api" }   // or "at": a pane, for the repository it is in
// ack: { "t":"managed", "op":"worktree.list", "ok":true, "worktrees":[
//        { "path":"/home/me/dev/api", "branch":"main", "main":true, "dirty":false },
//        { "path":"/home/me/.kampr/worktrees/api/feat-y", "branch":"feat/y", "main":false, "dirty":true, "open":"01J…/n:01k8…" } ] }
{ "t":"manage", "op":"worktree.remove", "node":"01J…", "path":"/home/me/.kampr/worktrees/api/feat-y", "cwd":"/home/me/dev/api" }   // "force": true after worktree_dirty
```

`open` is a pane whose session is in that worktree, absent when none is. `branch` is null on a
detached head, and `commits` counts those made there that no ref has (absent at none). `ignored` names
what git ignores in it, a directory for everything inside it, as a sentence to show (`".env, target/"`,
at most eight names), and is absent when there is nothing. `gone` is true on a worktree whose directory
somebody deleted, which git goes on listing.

A removal takes the checkout and never the branch. It is refused with `bad_request` for the main
worktree, for a path git does not list as a worktree of its repository (a directory inside one
included) and while anything is running in it, naming what; with `herdr_unavailable` when a herdr that
is running does not say what is; and with `worktree_dirty`, whose `message` counts the changed files and
the commits no ref has and names the ignored files, until `force` is sent. Ignored files alone do not
refuse it, so a client names `ignored` before it asks. `cwd` is any directory of the repository, and only
a `gone` worktree needs it: there is nothing at its path to ask git in, and removing one takes git's
record of it away.

The four `worktree.*` ops run git over whole checkouts, so acks of other ops may come first; see
"Which op is answered when" below.

With `"provider":"herdr"` the list is git's, with `open` a pane of the workspace herdr has open on each.
herdr removes a worktree by that workspace and closes it (#718), so its own panes do not stand in the
way; one nothing is open on, or that is `gone`, is removed by git.

#### Git

```jsonc
{ "t":"manage", "op":"git.commit", "node":"01J…", "root":"/home/me/dev/api", "message":"Fix the thing" }
// ack: { "t":"managed", "op":"git.commit", "ok":true, "sha":"8a50ea5…" }
```

`git.stage`, `git.unstage`, `git.discard`, `git.apply`, `git.commit`, `git.switch`, `git.fetch`, `git.pull`, `git.push` and
`git.pr` are docs/33's, with their fields, answers and refusals. A hub waits ten minutes for the ones that run hooks or
reach a remote.

#### Clearing a pane

`pane.clear {at}` empties a pane's screen and scrollback and keeps the line its cursor is on, at the
top. Nothing is typed and no size is claimed (ADR 0015). On a Kampr session every watcher gets a fresh
`grid.reset` and an empty `scrollback` of a new `era`, and it stays cleared across a node restart.
The program is told nothing: a shell draws relative to its cursor and goes on as before, with the rows
of a many-line prompt above the cursor's own gone until the next prompt. A program that had placed
text at absolute rows of the primary screen would draw at those rows still, which is why the node
refuses on the alternate screen and while an agent has the session. On a herdr pane it is herdr's own
`pane.clear` (#717), which keeps the cursor's row and does nothing under a full-screen program.

#### Moving Kampr sessions

```jsonc
{ "t":"manage", "op":"native.move", "at":"01J…/n:01k8…" }                        // out of its split, to stand alone
{ "t":"manage", "op":"native.move", "at":"01J…/n:01k8…", "beside":"01J…/n:01k9…", "direction":"down", "ratio":0.5 }
{ "t":"manage", "op":"native.move", "at":"01J…/n:01k8…", "workspace":"01J…/kw:api" }   // null leaves the one it is in
{ "t":"manage", "op":"native.swap", "at":"01J…/n:01k8…", "with":"01J…/n:01k9…" }
```

Both sessions are on one machine. `beside` takes it from wherever it is, into the other's tab and its
workspace; `direction` is `right` when absent. A tab is in one workspace, so a session that changes its
workspace leaves its split. `beside` and `workspace` together are `bad_request`. A swap exchanges
places, workspaces included, and one of the two may stand alone. A tab is named for a session in it,
so moving that one renames the tab. No PTY is touched.

#### A reflowed view: `watch` with `reflow`

A native pane can be watched at a width of the watcher's own (docs/17 §3). The node holds the
program's logical lines, so it re-lays the history and the live primary screen at `reflow.cols`
(clamped to 10–1000) for that watch alone. **Nothing reaches the PTY**: no claim, no resize, no
`size_holder`; input is unchanged and goes to the real pane. Watchers asking the same width share
one view, and watchers that do not ask keep the pane's own grid at the pane's own width.

Every `grid.reset` on such a watch carries `reflow`, saying which grid it is:

```jsonc
{ "t": "grid.reset", "pane": "01J…/n:01k8…", "cols": 40, "rows": 24, …, "reflow": "on" }
//   "on"           re-laid at the asked width; `rows` is the pane's own
//   "alternate"    the pane's own grid: a full-screen program has the alternate screen
//   "harness"      the pane's own grid: an agent wraps its own lines at the PTY's width (#588)
//   "unsupported"  the pane's own grid: a herdr pane, or a peer's pane whose node is too old to re-lay it
// absent on a reflowed watch: a node older than the field, which ignored the request
```

The answer can change while the watch stands (a pager starts, a shell runs `claude`), and every
change arrives as a new `grid.reset` with the new geometry and label, and a `scrollback` of a new
`era`, so a client replaces its history rather than appending one width's rows to another's.
`scrollback` and `find` on a re-laid watch count rows of the re-laid width. A line that shrinks
leaves blank rows at the bottom rather than pulling back rows already sent as history, as a
terminal's own screen does; a program that rewrites rows high on the primary screen after they
were sent as history leaves the old copy there.

`pane.size`, `rename` and `close` on an `n:` target reach the session rather than herdr, with the
same modes and the same ack fields. There is no desk to take a size back, so `kept` is `true`
whenever the claim was made; `hold` is a plain claim that sticks until the next one; and `match` /
`grow` remember the size they found and put it back on `release`, exactly as ADR 0013 describes.
Every other op on an `n:` target is refused. **None of these ops start herdr**, and none of them need
it: a machine whose herdr is stopped still keeps, creates and serves native sessions.

### Session history, output search and tags

[docs/30](./30-history-and-filters.md). Whenever a node would delete a Kampr session (a native
session that ended, one `native.forget` or `fleet.forget` names, an agent's run past its linger), it
first copies it into `[history] dir` (default `<state dir>/history/<session>/`), with a
`record.json`. Under `[history] keep = false` nothing is copied. A resume that replaces a lost
session copies nothing: the new one starts with its screen. The archive is pruned, oldest
`ended_unix` first, under `max_size_mb` and `max_age_days`, at every archive and at node start.

- **The id does not change.** `watch` (screen and `scrollback`), `find` and the rows a gap asks for
  of `<node>/n:<session>` or `<node>/fleet:<SESSION>` are answered from the copy once the session has
  left the herd. `input` and `paste` to one are refused, `session_unavailable`, "… has ended".
- **An agent's run lingers.** A fleet run with a `grant` stays in the herd `[history] linger_secs`
  (120) after it exits, so a `kampr_run` still waiting reads its end, and is then archived. A
  Fleet board run (no `grant`) stays until `fleet.forget`.

```jsonc
{ "t":"manage", "op":"history.list", "node":"01J…",
  "query":"deploy",        // optional: every word in label, command, cwd or tags, any case
  "grant":"Claude on dev", // optional: one agent's runs
  "ids":["01J…/n:01k8…"],  // optional: these entries (a pane id, local or global, or a session id)
  "before":1796000000,     // optional: ended before this, the cursor for the next page
  "limit":100 }            // optional: 100 when absent, 1000 at most
// ack: { "t":"managed", "op":"history.list", "ok":true, "more":false, "history":[
//   { "id":"01J…/n:01k8…", "node_id":"01J…", "session":"01k8…", "kind":"native",   // or "fleet"
//     "label":"build",                    // ABSENT unless it was given one
//     "command":"cargo test",             // ABSENT on a native session unless [naming] send_argv
//     "cwd":"/home/u/dev/x",              // ABSENT if it had none
//     "cohort":"01JT…", "grant":"Claude on dev",   // fleet runs only, each ABSENT if it had none
//     "agent_label":"~/dev/kampr",        // the run's fleet.label (docs/28); ABSENT if it had none
//     "container":"db",                   // ABSENT unless it was a docker.shell
//     "tags":["deploy"], "started_unix":1795999958, "ended_unix":1796000000,
//     "exit":{ "code":127 },              // or { "signal":9 }, or {} when unknown
//     "bytes":123456 } ] }                // newest first

{ "t":"manage", "op":"history.search", "node":"01J…", "query":"connection refused",
  "include_ended":true,    // optional: the archive as well as live sessions, when [search] allows it
  "limit":50 }             // optional: at most [search] max_hits
// ack: { "t":"managed", "op":"history.search", "ok":true, "total":7, "scanned_bytes":482113,
//        "stopped":"bytes",               // or "timeout"; ABSENT when everything was read
//        "hits":[ { "pane":"01J…/n:01k8…", "line":"curl: (7) connection refused",
//                   "ended":true, "title":"build" } ] }

{ "t":"manage", "op":"pane.tags", "at":"01J…/w1:p2", "tags":["deploy","db.v2"] }   // replaces; [] clears

{ "t":"manage", "op":"pane.answer", "at":"01J…/w1:p2", "id":"toolu_01…", "key":"1" }   // "text" beside a key that takes words
```

`pane.answer` answers the `ask` a pane carries, whether or not anybody has the pane open, and acks
once it was taken. `id` is required: one that is not standing is refused with `bad_request`, as is a
key the ask does not offer. An agent's grant is refused it. `POST /api/answer {pane, id, key, text?}`
is the same press with no socket, and `POST /api/approve {id, decision}` is `approve`; both take a
`full` device's token and say `409 {"error"}` when nothing was answered. [docs/16](./16-notifications.md)
has the rest, with `notices.watch`, sent to a node whose `hello` has `caps.notices`: it is answered
with the notification payloads themselves, as `{"t":"notice","note":{…}}`, until `notices.unwatch`.

`history.search` reads every Kampr session log on the node, live sessions newest first and then the
archive newest first, and a line is a hit when it holds every word of `query`, case-insensitive,
with escape sequences and control characters stripped. It lists at most 3 hits a session and
`max_hits` in all; `total` counts every matching line it read. It stops at `[search] max_scan_mb`
(`"stopped":"bytes"`) or `timeout_ms` (`"timeout"`). Under `[search] output = false` it is
refused and the node does not offer it.

Both history ops are reads: a `readonly` device and an agent grant in any mode may send them, and
neither is audited. A hub relays them to the node they name, as it does `worktree.list`, and passes
the reply fields back. `pane.tags` is a write. A tag is lowercase letters, digits, `-`, `_` and `.`,
at most 32 long and 16 to a pane, kept by the node in `<state dir>/tags.json` for every kind of pane,
herdr's included; tags of a pane unseen for 7 days are dropped (a herdr that is down does not count
as its panes unseen). Archiving copies a session's tags into its record, and `pane.tags` on an
archived id edits the record. `away.digest` is a read of the same standing, and `away.summary` a
write: both are in [docs/35](./35-while-away.md). `auto.*` and `pane.say` are in [docs/38](./38-automations.md). `prs.logins`, `prs.read`, `prs.news`, `prs.look`, `git.where`, `prs.list` and `prs.one` are reads, and `prs.notify` and
`prs.seen` writes, all in [docs/37](./37-pull-requests.md); the last four are answered by the node a client is connected to. A node offers `history.list` and `pane.tags` in `NodeEntry.ops`, and
`history.search` where output search is on.

### Muffit sessions

A conversation a [muffit](./18-muffit.md) daemon on the node's machine is running. It has **no
terminal**: no `grid.*`, `scrollback` or size op ever applies to it, and everything a reader sees
arrives on the conversation frames. Its id is `<node_id>/m:<session id>` and it is marked by
`"provider": "muffit"`, with `session_id` beside it. `agent` is `"muffit"`, `converses` and
`has_conversation` are always true, `cols` is absent and `rows` is `0`. `label` is the session's
title. A node that lists muffit sessions says `"muffit": true` on its `nodes[]` entry and
`caps.muffit` in `hello`.

Only live sessions are panes: one whose turn ended with nobody attached leaves the herd.

**A terminal running muffit's TUI is that session's pane**, and the session has no `m:` pane
beside it. The terminal keeps its own id and `provider`; `agent` is `"muffit"`, `converses` and
`has_conversation` are true, `title` and `agent_status` are the session's. Its conversation frames,
`pending`, `answer`, `convo.sub`, `convo.load` and `convo.find` are the muffit session's, exactly
as below. `input` and `paste` stay the terminal's: typing goes to the TUI, and a pasted file is
typed into it as a bracketed paste, which the TUI attaches as a picture.

- **`convo` / `convo.turn`.** Turn ids are `m<seq>`; `cursor` is the oldest id served. A tool's
  result is folded into its `tool` block, revising the turn that made the call. The `live` turn
  comes from muffit's own stream of the turn in progress, not from a screen, and follows the same
  three rules.
- **`pending`** is a permission prompt: `source: "conversation"` (`"transcript"` from a node before 0.1.154), the tool as `header`, what it wants
  to do as `question`, and the options `1` Allow, `2` Always allow, `3` Deny. `answer` posts that
  answer to muffit; it is never keystrokes. A prompt answered elsewhere clears.
  `answer.submit` is `bad_request`.
- **`convo.sub`** takes a worker's session id (`<parent>.s<n>`), from the `sub` block of the
  `delegate` call that started it, and so does **`convo.say`**.
- **`input`.** Text is held until `"\r"` and sent as one message. ctrl-c and a lone esc interrupt
  the turn; any other escape sequence is dropped. A picture `paste`d into the pane goes with the
  next message as an image rather than as its path.
  A hub relaying `input` stamps an optional `from` naming its own client, so two people typing into
  one muffit pane through one hub each send their own message; a node trusts `from` only from a hub.

```jsonc
{ "t":"manage", "op":"muffit.create", "node":"01J…",
  "cwd":"/home/dbrain/dev/kampr",     // the node's home when absent
  "prompt":"fix the flaky test",      // required unless `terminal`
  "terminal":true }                   // in a native session running the TUI
{ "t":"manage", "op":"native.close", "at":"01J…/m:06GQ…" }   // stops the session
```

`muffit.create` acks the pane it made as `native.create` does, and is routed by `node`: the
native session running the TUI with `terminal`, else the session's `m:` pane. `close`,
`native.close` and `muffit.close` stop a muffit session; every other management op is
`bad_request` on one.

### Claude with no terminal

A node with `"claude": true` on its `nodes[]` entry starts `claude -p` under a keeper as a `c:`
pane with no screen ([docs/21](./21-conversation-sources.md), "Starting a conversation without a
terminal"). `input` to one is the conversation's: text is one message, and named `keys` are a
line the composer model reads, where `Enter` sends it, `ctrl+c` and `Escape` interrupt, and a key
with no text meaning is dropped.

```jsonc
{ "t":"manage", "op":"claude.create", "node":"01J…", "cwd":"/w", "prompt":"fix the test" }  // prompt optional
{ "t":"manage", "op":"claude.resumable", "node":"01J…", "cwd":"/w" }    // cwd optional
// ack: { "t":"managed", "op":"claude.resumable", "ok":true,
//        "resumable":[ { "id":"3f…-uuid", "cwd":"/w", "title":"fix the build" } ] }
{ "t":"manage", "op":"claude.resume", "node":"01J…", "id":"3f…-uuid" }  // cwd optional: where it ran
{ "t":"manage", "op":"claude.to_terminal", "at":"01J…/c:c4a…",
  "cols":100, "rows":30 }                                               // both or neither, 80x24 when absent; ack id: the n: session
{ "t":"manage", "op":"claude.from_terminal", "at":"01J…/n:01j…" }       // ack id: the c: pane
// either hand-over of a busy Claude:
// ack: { "t":"managed", "op":"claude.from_terminal", "ok":false, "code":"busy",
//        "message":"Claude is busy: moving it now stops the turn in progress." }
{ "t":"manage", "op":"claude.from_terminal", "at":"01J…/n:01j…", "interrupt":true }  // the operator said yes
{ "t":"manage", "op":"claude.end", "at":"01J…/c:c4a…" }
```

`create`, `resume` and both hand-overs ack the pane they made in `id`. A hand-over of a Claude at
rest needs no confirmation. One that would stop something (a turn, a permission, question, plan or
form waiting, or a terminal Claude's `!` command) is refused with `busy` and a `message` naming
what, which a client shows as its confirmation; the same op with `interrupt: true` interrupts it,
waits up to 5 s for it to come to rest and moves it. A node older than this refuses a busy
`from_terminal` with `bad_request` and stops a busy headless turn unasked. `from_terminal` is
`bad_request` before Claude's first prompt and on a pane whose Claude session the node cannot
read; `resume` is `bad_request` on a conversation another process holds open.

### Docker containers

The containers on the node's machine ([docs/19](./19-docker.md)), followed over the daemon's
`/events` and listed on the node's `nodes[]` entry. A node with a docker source says `caps.docker`
in `hello` and `"docker"` on its node: `true` while the daemon answers, `false` while a socket the
operator configured does not. A daemon that is down is no containers, never an error.

```jsonc
"containers": [ {
  "id": "f49c60fac115…",             // full id
  "name": "kobbler-postgres-test-1",
  "image": "postgres:18.6",
  "state": "running",                // created|running|paused|restarting|exited|dead|removing,
                                     // or missing: adopted, and the daemon no longer has it (id is its name)
  "health": "healthy",               // ABSENT without a healthcheck; starting|healthy|unhealthy
  "started_at": 1794219336,          // unix seconds
  "finished_at": 1794212000,         // ABSENT while it never finished
  "exit_code": 137,                  // ABSENT while running
  "oom": true,                       // ABSENT when false
  "restarts": 3,                     // RestartCount, ABSENT when 0
  "crashes": 4,                      // non-zero exits in the last 24 h, ABSENT when 0
  "last_crash": { "at": 1794219337, "exit_code": 137, "oom": true },   // ABSENT when none journalled
  "project": "kobbler",              // com.docker.compose.project
  "service": "postgres-test",        // com.docker.compose.service
  "ports": ["5432→5432/tcp"],        // host→container, ABSENT when none are published
  "child": "01J…-c-f49c60fac115",    // ABSENT unless adopted
  "adopt_error": "…"                 // ABSENT unless adopted and that is failing: why, in a sentence
} ]
```

Sorted by compose project, then name. The daemon keeps only its last 256 events, so `crashes` and
`last_crash` come from the node's own journal (`<state>/docker/events.jsonl`, 14 days or 2 MB). A
crash is a `die` with a non-zero exit that nobody asked for: one beside a `kill` or `stop` is a
`docker stop` or `docker kill`. `oom` on a crash is an `oom` event just before its `die`, or
`OOMKilled` on the container when that die is its last exit.

```jsonc
{ "t":"manage", "op":"docker.detail",  "node":"01J…", "id":"kobbler-postgres-test-1" }
{ "t":"manage", "op":"docker.shell",   "node":"01J…", "id":"f49c60fac115…" }
{ "t":"manage", "op":"docker.start",   "node":"01J…", "id":"…" }   // and docker.stop, docker.restart, docker.kill, docker.remove
{ "t":"manage", "op":"docker.adopt",   "node":"01J…", "id":"…" }   // and docker.release
```

`id` is a container id or name. A container that is not there is `unknown_pane`.

- **`docker.detail`** acks with `detail`: the container's entry plus `command`, `created`,
  `restart_policy` (`on-failure:3`), `limits {memory, nano_cpus}` (0 is unlimited), `env[]`,
  `labels{}`, `mounts[{src,dst,mode}]`, `networks[]`, `health_log[{start,end,exit_code,output}]`,
  `logs[{at,stream,line}]` (the last 200), `stats {cpu_pct, mem_used, mem_limit, net_rx, net_tx,
  blk_read, blk_write, pids}` (running only; `mem_used` leaves out page cache, as `docker stats`
  does) and `events[{at, action, exit_code?, signal?, health?}]` (the journal's last 100). It is
  read-only and polled while a sheet is open, so it is served beside the socket's other messages
  rather than in turn with them, and it is not audited. With `since`, the `cursor` of an earlier
  answer, it answers a delta (`delta: true`, `since` echoed): `logs` and `events` only after the
  cursor, to be appended; the keys in `kept` left out as unchanged; everything else replacing.
- **`docker.watch`** is a frame of its own, sent to a node whose `hello` has `caps["docker.watch"]`:

  ```jsonc
  client → node  { "t":"docker.watch", "rid":3, "node":"01J…", "id":"f49c60fac115…" }
  node → client  { "t":"docker.detail", "rid":3, "detail":{ … } }   // whole, then deltas as above
  node → client  { "t":"docker.error", "rid":3, "code":"unknown_pane", "message":"…" }   // the end
  client → node  { "t":"docker.unwatch", "rid":3 }
  ```

  The node pushes a delta only when the container moved: its output, its events, a health probe,
  or its usage while it runs. A hub relays the watch by `rid` to the peer that runs it, and ends it
  with `code: "unsupported"` when that peer's build predates the frame, which a reader answers by
  asking `docker.detail` instead. A read-only device is refused it with `not_writer`, as it is
  `docker.detail`. A reader that cannot lay a delta over what it holds unwatches and watches again.
- **`docker.shell`** starts a native session into the container and acks the pane's `id` as
  `native.create` does, with `shell`: `bash` or `sh` when it runs the container's own (`docker exec
  -it` at its working directory, `bash -l` where there is one), `debug` when the container has no
  shell and the session is a sidecar from the node's debug image sharing its processes and network,
  started in its filesystem at `/proc/1/root`. The pane is labelled with the container's name
  (`<name> · debug` for a sidecar) and carries `"container"`. `bad_request` on a container that is
  not running (`<name> isn't running — start it first`), and on one with no shell whose debug image
  cannot be pulled, saying why. It is served beside the socket's other messages, since a pull can
  take a while.
- **`docker.start`**, **`docker.stop`** and **`docker.restart`** ack once the daemon has; the
  herd follows from the daemon's own events. A stop gives the container ten seconds.
- **`docker.kill`** sends SIGKILL at once, for a container a stop would wait on; **`docker.remove`**
  deletes the container, forcing it if it is running, and the herd drops it on the daemon's
  `destroy`. Neither asks first: whoever can send them can already run `docker` on that machine.
- **`docker.adopt`** copies a static `kampr` that runs there (the configured one, the host's own,
  or this version's published release, fetched and verified) into the container and runs a node there
  over `docker exec`, and acks with `node`: the child's node id, `<host id>-c-<12 hex of the
  container id>`, sent once the herd lists it (or after 60 s if it has not come up). The id is kept
  by container *name*, so a container recreated under the same name is the same node. `bad_request`
  on a container that is not running, one whose root filesystem is read-only, and when nothing
  would run there and no release could be fetched (the message names each binary tried and why);
  nothing is copied or remembered then. It is served beside the socket's other
  messages, as `docker.detail` is, and audited with its `id`.
- **`docker.release`** stops that node, revokes its key and forgets the adoption; the node leaves
  the herd rather than staying listed offline. Sessions inside keep running until the container
  stops. `bad_request` on a container that is not adopted.

An adopted container's entry carries **`child`**, the child's node id, and that node's own entry
carries **`parent`**, the host's id. `parent` is stamped by the host on everything the child's link
advertises and never taken from the child, so a node cannot claim to be somebody's container. A
client draws a node with `parent` under its container's row; one that ignores both shows it as an
ordinary host.

A node run over ssh ([docs/15](./15-mesh-deployment.md)) carries `parent` too, and **`via`**:
`"ssh"`, stamped beside it under the same rule. It is listed from the moment it is configured, with
`reachable: false` and `detail` saying why whenever it is not up, including when it never has been.
A hub that predates `via` drops it, and a client behind one calls the node a container's.

### Fleet runs

One command sent to several hosts at once. Each host serves it as an ordinary pane — it is watched,
scrolled and **answered with the same `input` message as every other pane**, because a second way to
type into a terminal is a second thing to get wrong. What marks it is a `fleet` object, and its
presence is what groups the pane onto the fleet board instead of listing it beside the operator's
own workspaces:

```jsonc
"fleet": {
  "cohort": "01JT…",                  // one fan-out; the same value on every host it reached
  "grant": "Claude on dev",           // ABSENT unless an agent's grant started it (docs/28)
  "command": "pacman -Syu",
  "state": "waiting",                 // running | waiting | quiet | exited | idle (an agent's shell)
  "question": {                       // present exactly when state is "waiting"
    "prompt": ":: Proceed with installation? [Y/n]",
    "context": ["Total Installed Size:  9.69 MiB"],
    "shape": "confirm",               // confirm | numbered | secret | free
    "options": [ {"key":"y","label":"Y"}, {"key":"n","label":"n"} ],
    "default_key": "y",               // only when the prompt capitalised one
    "inferred": true                  // ABSENT unless the SCREEN said so and the kernel did not
  },
  "quiet_seconds": 45,                // present exactly when state is "quiet"
  "exit_code": 0,                     // present when state is "exited" AND it exited normally
  "signal": 15,                       // present instead when a signal killed it
  "blind": false,                     // the node cannot read this run's state at all
  "started_unix": 1774000000,
  "label": "~/dev/kampr",             // ABSENT unless an agent socket with a session label started it
  "shell": { "prompts": 3, "exit_code": 1 }  // ABSENT unless it is an agent's shell (below)
}
```

**An agent's run** (docs/28) carries `grant`, the name of the agent device that started it. A
client lists it with the machine it runs on, under that grant, and **not** on the fleet board. The
field is the node's word and never the client's: the node that authenticated the device sets it on
`fleet.run` and overwrites whatever a client sent, and a peer takes it only from its hub. An agent
device is refused `input`, `paste` and `answer` on a pane whose `question.shape` is `secret`,
with `not_writer`, whatever its grant's mode.

`label` is the session label of the agent socket that started the run (`/ws?session=`, docs/28),
set beside `grant` by the same node and taken by a peer only from its hub. A client groups an
agent's runs by node, `grant` and `label`, so two Claudes on one machine are two groups.

**An agent's shell** is a `fleet.run` with `"shell": true` and no command: bash, reading no rc
file, left at its prompt so the agent can type command after command into it and keep its
directory and environment (docs/28, `kampr_run`'s `in`). Its prompt reports each exit status as an
`OSC 133 ; D ; <status>` that no terminal draws, and the node reads that from the run's log:
`shell` appears with the first prompt, `prompts` counts every prompt drawn (the first included),
and `exit_code` is the status reported at the latest one. A command typed into the shell has
finished once `prompts` moves. `state` is `idle` while nothing but the prompt has been written
since the latest report, and otherwise the ladder's own reading of whatever the shell is running,
so a command in it that asks something is `waiting` like any run. A shell never exits by itself,
so it never lingers out of the herd until it is stopped or told `exit`. An agent's live run (shell
or one-off) is sized by `pane.size` like a native session, so the operator's view fits it; a
release gives back the size it started at. A board's run keeps its geometry.

**`quiet` is not a kind of `waiting`, and a client must never render it as a question.** A node can
read whether a job is parked on a read only through the job's keeper, its parent, and only at its
own privilege (probes #331, #334);
for anything else — and for every command that changes user — `/proc` refuses it outright
(#331, #332). `quiet` is the honest answer for those, and `blind: true` says the run will never
answer anything else. A board that added the two together would send somebody to a machine that is
only slow.

**`exit_code` and `signal` are never both present, and neither is invented.** A run the kernel
killed has no exit code; rendering one as `0` would report a death as a clean upgrade.

**`inferred` means the screen said so and the kernel did not.** It is set only where `/proc` is
closed to the node — every command that changes user — and the evidence is then: the output stopped,
the last line was never terminated, and it parses as a question. Enough to show, not enough to be
silent about, so a client says something like "looks like it is asking" rather than presenting it as
a measurement. Note that termios is *not* consulted there: `sudo` relays for a command with a
controlling terminal and the pty's ECHO and ICANON then describe the relay rather than the job
(probe #341).

`shape` decides the answer control and nothing else. `confirm` and `numbered` offer buttons;
`secret` means the terminal stopped echoing and the reply must never be shown, stored or logged;
`free` means nothing was recognised and the operator types. **Failing to recognise a prompt never
hides a host that is waiting** — that half comes from the kernel, not from the wording.

Three ops start and end them, and two more curate what the node *remembers* about them — see
"The fleet book" above. There is no `fleet.answer`:

```jsonc
{ "t":"manage", "op":"fleet.run", "node":"01J…", "cohort":"01JT…",
  "command":"pacman -Syu && reboot", "cwd":null, "cols":100, "rows":30 }  // cols/rows both or neither
{ "t":"manage", "op":"fleet.run", "node":"01J…", "cohort":"01JT…",
  "args":["pacman","-Syu"] }                                      // what an older client sends
{ "t":"manage", "op":"fleet.stop",   "at":"01J…/fleet:01JX…" }    // hang it up
{ "t":"manage", "op":"fleet.forget", "at":"01J…/fleet:01JX…" }    // move a FINISHED run into the history
{ "t":"manage", "op":"fleet.run", …, "tags":["nightly"] }        // tags, as `pane.tags` takes them
{ "t":"manage", "op":"fleet.run", "node":"01J…", "cohort":"01JT…",
  "shell":true, "cwd":"~/dev/kampr" }                             // an agent's shell, at its prompt
```

**`command` and `args` are two different things and both are live.** `command` is the line the
operator typed, handed to the host's own login shell as `<shell> -c <line>` — non-login and
non-interactive — so `&&`, `|`, `;`, quotes, globs, `~` and redirection all mean there what they
mean in their terminal. `args` is an argv, `exec`ed with nothing in front of it, which is what
`fleet.run` has always meant and what every client built before this one sends. A node given both
takes `command`, because only a client that knows the field sends it; a node given neither refuses
with a message naming both.

**Additive in both directions.** A client too old to know `command` goes on sending `args` and goes
on getting the behaviour it was built against. A *node* too old to know it — a mesh peer running an
older build — refuses the op with "fleet.run needs `args`", which the operator reads, rather than
running half of something.

`kampr_fleet::env` reads the operator's `PATH` **once** per node process, from `$SHELL -lic` and
failing that `$SHELL -lc`, and puts it in the child's environment; the per-run shell reads no
profile at all. See [`13-fleet-runs.md`](./13-fleet-runs.md) for why the reading is interactive and
why the run is not.

The client assigns `cohort`, because a run spans hosts and no single node can name one. Setting the
geometry here is the one place Kampr chooses a pane's size, and it is allowed because the pane is
Kampr's own — a native session the node started, with no desk attached (see rule 3 in `AGENTS.md`).

A run is kept by a keeper of its own (`docs/17` §2), so it **survives a node restart**: the next node
lists the same `fleet:<ULID>` pane with the same cohort, command and `started_unix`, its state read
again within a poll, its screen rebuilt from the log. Nothing on the wire changed for this; a fleet
pane still carries no `provider`/`session_id` fields, because it is not one the native ops address.

`workspace` and `tab` on a pane are **labels for a human**; `workspace_id` and `tab_id` are what a
`manage` op's `at` takes. A pane id carries its workspace (`w3:p2` → `w3`) but never its tab, so
without `tab_id` a client cannot address `tab.rename`, `tab.close` or `tab.focus` at all.

A `manage` message may carry an opaque **`rid`**, and the node echoes it verbatim on the
`managed` ack. It is additive and optional, and it is the only thing on an ack that names the *ask*:
`id` names what an op created, so an op that creates nothing — a resize, a release — acks with
nothing tying it to the thing that sent it. A hub relaying several clients' ops down one link needs
it, and so does any client that must know whether *its* op was the one refused: both clients send
one with every `match` claim, because a claim taken for granted is a hold that was never taken
(ADR 0013). A node that receives no `rid` sends none.

A refused op is acknowledged too: `{"t":"managed","op":…,"ok":false,"code":…,"message":…}`, followed
by the ordinary `error` frame. A client waiting on an ack must therefore watch `ok`, not just arrival.
**Every** refusal is acknowledged, including the ones the node decides before it looks at the op —
a read-only device's `not_writer`, an unreadable op's `bad_request`, and a target on a node this
herd does not serve — and each carries the `rid` it was sent with. A refusal that arrived as an
`error` alone left a client's in-flight state set forever.
`layout.export` puts the exported tree on its ack as `layout`.

**Which op is answered when.** A socket goes on being read while an op runs, on the node that runs it and on a hub relaying it: keys,
frames and `ping` do not wait for an ack. `pane.size` and `pane.clear` are answered
before anything sent after them is read, because what follows is ordered against them: a release names the
lease the claim before it took, and keys typed after a clear land on the cleared screen. So are the ops
that are only this node's own files: the fleet book's, `herd.order`, `herd.tags`, `herd.visit` and `claude.hooks.*`.

Every other op of one socket runs in the order it was sent, one at a time, in one of six lines: the
`layout.*` ops, the `docker.start`, `stop`, `restart` and `remove` ops, `docker.kill`, which a stop that is
taking its time must not hold up, `git.fetch`, `pull`, `push` and `pr`, the other `git.*` ops, and the rest. Acks of
ops in different lines may come in any order, so an op whose target another line's op makes or removes is
sent after that op's ack. The four `worktree.*` ops and `docker.detail`, `shell`, `adopt` and `release` are
in no line and run beside everything. A `session.*` op's ack follows the host catching up, off its line.

A device is read again when the turn of an op it has waiting comes, and an op of one that has been revoked,
has expired or has become read-only since is refused with `revoked` or `not_writer` instead of run. A device
that only hung up has its waiting ops run. A line holds 256 ops behind the one it is running and refuses the
next with `bad_request`. An op the node broke off part way through is refused the same way, and may have done
some of it.

A hub waits ten seconds for a peer's answer, and two minutes for `worktree.*`, `layout.apply`,
`docker.stop`, `restart`, `shell`, `adopt` and `release`, and `git.stage`, `unstage`, `discard` and `apply`. It waits
ten minutes for the other `git.*` ops, which run hooks or reach a remote. A client waits longer than that and shows the op
as under way meanwhile.

**`pane.size` puts what it *measured* on its ack**, because `ok` does not answer the question the
op exists to ask. It claims the PTY, resizes, releases and then looks: on an attached pane the desk
takes the geometry straight back inside a second (#19), and an ack carrying only `ok: true` told a
client a resize had happened when it had not — [#233](#)'s shape on the one op ADR 0012 permits.

| field | on | means |
|---|---|---|
| `kept` | `once` | whether the pane really has the size it was given. `false` is routine on an attached pane |
| `measured_rows` | `once` | the PTY's own rows, read back after the release. **Absent** when herdr would not answer — a row count that is not a row count must not travel as `null` |
| `held` | every mode | whether a controller is being held open on this pane |
| `was_held` | `release`, `grow` | whether there was a hold to let go of — on a `grow`, this socket's own, let go because the view no longer needs it |
| `cols`, `rows` | `once`, `hold`, `match`, `grow` | what was asked for, echoed beside what was measured; on a `grow`, the size the pane was taken to, or the size it already had when nothing was claimed |
| `matched` | `match`, `grow` | this hold is owned by the socket that asked for it and dies with it |
| `lease` | `match`, `grow` | names this hold. A client need not keep it — the node scopes that socket's own `release` for it — but a **hub** must, because the hold lives on the peer and the hub is the only thing that can let go of *that* hold rather than whatever is standing |
| `found_cols`, `found_rows` | `match`, `grow` | the pane's own geometry, which the release will put back. **Absent** when the node has nothing honest to put back — columns are proved by a wrap and nothing else (#84, #221), so a pane that has never wrapped keeps the viewer's size until something deliberate moves it |

All additive: a client that has never heard of them is left exactly where it was, which is what
every build before this one does. Columns are reported by nothing anywhere (#221), so `kept` turns
on the rows — the half herdr answers honestly (#84) — and is the only evidence the width went with
them.

**`fleet.run` and `native.create` ack the pane they made.** They are the two creating ops herdr never
sees, so their `id` is this node's own pane id; every other creating op's comes out of the record
herdr echoed.

Every `manage` op is acknowledged with `{"t":"managed","op":…,"ok":true,"id":"<new id, when one was created>"}`
and the resulting structure change arrives as an ordinary `herd.patch`. `id` is a **node-qualified
container id** — a workspace, tab or pane — for every op that creates one. The two exceptions are
`session.create` and `session.stop`, whose `id` is the bare session **name**: a session is named
rather than addressed, and dressing its name up as `<node_id>/<name>` produced something shaped
exactly like a pane id that no client can watch. Clients must not
optimistically mutate their herd model — wait for the patch, so the node stays authoritative.

A `session.create` or `session.stop` ack is a promise that the **host already agrees**: the node
waits for `herdr session list` to show the change, and reconciles the herd, before acking. Both ops
finish before the state they changed is visible — `server.stop` answers `ok` 52 to 303 ms before the
session stops being listed as running (#241) — so a client refreshing `caps` on its own ack used to
be handed back the state it was trying to change. It may now refresh on the ack and trust the answer,
and the session's node has appeared in, or gone from, the herd by the time the ack lands.

**A `manage` op on a node whose herdr is stopped starts it.** Every other op needs the socket, so
one that finds it dead asks herdr which session owns this node's socket — the list carries it
whether or not anything is running (#326) — starts that server, waits for it to *answer a call*
rather than merely accept a connection, and then does what it was sent to do. `default` is a
session name like any other for this purpose: `herdr server --session default` binds the default
socket rather than making a namesake beside it (#324). Racing is safe rather than negotiated: a
second server for a session already running exits 1 and changes nothing (#243, #325), so two
clients tapping at once cost one dead child process.

Nothing else in a node ever starts herdr. Watching, polling, reconnecting and the herd sweep all
find the same stopped server and leave it stopped — an operator who is not using herdr on a host is
not asking for one. This is what makes a rarely-visited machine usable from a phone: the node
answers, the herd is one offline node with no panes, and the first `workspace.create` brings the
machine up. A client should therefore keep offering `node`-scoped ops on a **local** node that is
offline. A **peer** that is offline is a different question — the mesh link may be what is down,
and nothing in the herd tells the two apart.

`readonly` devices are refused every `manage` op with `not_writer`.

**Content-Security-Policy.** The node serves a strict CSP with **no external origins** — everything a
client needs must be bundled. It includes `'wasm-unsafe-eval'` (required by Skiko/wasm, and strictly
weaker than `'unsafe-eval'`) and `worker-src 'self' blob:`.

### Installing `kampr mcp` into Claude
```jsonc
{ "t": "manage", "op": "mcp.install", "node": "01J…", "rid": 7 }
// → { "t": "managed", "op": "mcp.install", "ok": true, "installed": false }   // false: it was already there
```
Runs `claude mcp add --scope user kampr -- <this node's kampr> mcp` on that node as the node's
user, with Claude found on the login shell's `PATH`. Off the loop and slow (seconds), relayed to
the peer that owns `node`. A failure is a refused ack whose `message` is Claude's own. docs/28.

### Capability discovery

`served` says whether this node is *serving* that session as a node of its own. A session can be
running and unserved — an operator may restrict the set — and a client must not offer to open a
pane on a session that will never appear in the herd.

```jsonc
{ "t": "caps", "node": "01J...",
  "agent_kinds": ["claude", "codex", "gemini", "…"],   // herdr's server.agent_manifests and native_agents, not hardcoded
  "native_agents": ["claude", "codex"],                 // what agent.start can run as a Kampr session here
  "sessions": [ { "name": "default", "running": true,  "served": true },
                { "name": "agents",  "running": false, "served": false } ] }
```

### A note on splits

A `pane.split` at a native session (docs/17) starts another session in the first one's `cwd` —
`command` or `args` as `native.create` takes them, a login shell otherwise — and keeps the two side
by side in the node's own tree; it answers `{ "pane": { "pane_id" } }` as herdr's split does, and
nothing is asked first because no desk changes shape.

A `pane.split` at a herdr pane changes the Herdr layout, so it changes pane geometry **for everyone**. That is
correct for an explicit action and does not conflict with "looking at a pane never reshapes it" — that
invariant is about side effects of *viewing*, not about refusing to act. Say what it will do before
doing it.

Kampr's own **split view is a different thing entirely**: a client-side mosaic of independent
`observe` streams that may come from different sessions on different nodes. The Herdr TUI cannot do
that, because a TUI client attaches to exactly one server. It needs no protocol support beyond
watching several panes at once. A divider dragged in it is that device's own drawing and is sent
nowhere, and the phone's map of a tab is the same watches again, asking for no scrollback.


## The mesh

Additive to v1 in the strictest sense: **the mesh introduces no new client-facing message.** A
client sees one herd with more nodes in it, and every node in that herd is addressed exactly as a
local one — `"<node_id>/<pane_id>"` was already the id, so the routing was already in the ids.

### The shape, and why

- **Peers dial outbound to a hub.** Only the hub needs an address, so a laptop behind NAT joins
  with no port forwarding and an operator points one reverse proxy at one hostname. A peer that
  cannot be reached inbound is fully usable.
- **Hub is a role, not a build.** `[mesh] accept = true` — **off by default** — is the entire difference.
  Any node can hold peers, dial hubs, or both; a hub may itself be a peer of another hub.
- **The link carries this protocol, backwards.** After the handshake the *hub* is the client: it
  sends `watch` / `unwatch` / `input` / `answer` / `manage` / `ping` and receives `hello` / `herd` /
  `styles` / `grid.*` / `scrollback` / `pending` / `convo.*` / `claude.hooks` / `managed` / `pong`. The peer serves it with the
  same session code that serves a browser, so every rule below — the role gate, the bounded queue,
  the purge policy, the audit line — applies at the mesh hop because it is the same code.

### `GET /mesh` — the peer transport

A WebSocket, subject to no device token and no `Origin` check, because the credential is inside it.
Mesh authentication is a **mutual ed25519 handshake** and is a separate credential space from
anything a browser holds: a compromised viewer session has a bearer token, and the mesh handshake
never asks for one.

```jsonc
// peer → hub, first message on the socket
{ "t": "mesh.hello", "protocol": 1, "node_id": "01J...", "node_name": "laptop",
  "build": "0.1.21", "key": "<hex ed25519 public key>", "nonce": "<hex 32 bytes>",
  "join": "K7QF-9M2X" }        // only on the connection that enrols this node; omitted after
// hub → peer
{ "t": "mesh.challenge", "protocol": 1, "node_id": "01J...", "node_name": "front",
  "build": "0.1.21", "key": "<hex>", "nonce": "<hex 32 bytes>" }
// peer → hub
{ "t": "mesh.auth", "sig": "<hex ed25519 signature>" }
// hub → peer, then the v1 stream begins
{ "t": "mesh.accepted", "sig": "<hex>", "enrolled": false }
// or, and then the socket closes
{ "t": "mesh.refused", "code": "unenrolled", "reason": "…" }
```

Both signatures cover the same transcript, each under its own role label:

```
peer\n                       (or "hub\n")
KAMPR-MESH/1
hub-key=<hex>
peer-key=<hex>
hub-nonce=<hex>
peer-nonce=<hex>
hub-node=<id>
peer-node=<id>
```

Both keys bound in means a signature cannot be replayed at a third node; both nonces bound in means
it cannot be replayed at the same one; the version bound in means a later protocol cannot be
negotiated down to this one; and the role label means a signature made as a peer can never be
presented as a hub's. Refusal codes: `unenrolled` · `revoked` · `bad_signature` · `bad_join_code` ·
`wrong_hub` · `wrong_node` · `protocol`.

**A node id is bound to the key that enrolled with it.** `node_id` and `node_name` are the peer's
own words about itself — the handshake authenticates a *key* and proves nothing about either — and
the hub routes watches, keystrokes and manage traffic on the id. So the enrolment row records what
the connection that spent the join code claimed, an ordinary reconnect writes neither back, and a
`hello` is refused `wrong_node` when its `node_id` differs from the enrolled row's, when another
enrolled node holds it, or when it is the hub's own. A node that changes its id has to be revoked
and given a fresh code, exactly as one that regenerates its key does. Both fields are bounded and
checked before the challenge: an id is 1–64 characters of `[A-Za-z0-9._-]` — never a `/`, which
separates a node from its pane — and a name is 1–64 characters with no control characters.

**Order matters and is deliberate.** The hub verifies the signature *before* it consults enrolment,
so a stranger learns nothing about whether a key would have been accepted; and it signs only after
it has decided to accept, so a stranger never collects a hub signature over a transcript it chose.
The peer checks its pin *before* it signs, so a stranger answering at the hub's address does not
collect a peer signature either.

**Why not mTLS or Noise.** mTLS is the obvious answer and it does not survive the deployment: a
reverse proxy terminates TLS, so a client certificate never reaches the node, and the whole point
is to sit behind one. Noise would add end-to-end confidentiality through that proxy, which is worth
having when the proxy is on another host — but it needs a second key type alongside the ed25519
identity that already exists, and TLS to the proxy plus a loopback hop is the documented topology.
So: TLS supplies confidentiality, ed25519 supplies mutual authentication, and the transcript is a
signature over a challenge in the same shape as SSH's `publickey` auth. If the proxy hop is ever
untrusted, Noise_IK under this same handshake is the upgrade, not a redesign.

### Enrolment and revocation

- `kampr mesh invite` on the hub mints a **single-use join code**, short-lived, rate limited, and
  in a different table from device pairing codes — one enrols a browser, the other enrols a node,
  and neither is redeemable for the other.
- `kampr mesh join --hub <url> --code <code> [--fingerprint <fp>]` on the peer. The hub's key is
  **pinned**; a different node answering at that address afterwards is refused with `wrong_hub`.
  With `--fingerprint` the pin is confirmed before this node signs anything; without it, it is
  trust on first sight and the CLI says so.
- **What `--fingerprint` protects, and what it does not.** It protects this node's *signature*:
  the pin is checked against `mesh.challenge` before `mesh.auth` is sent, so a stranger answering
  at the hub's address never collects one. It does **not** protect the join code, which travels in
  `mesh.hello` — the first message on the socket, sent before any challenge can arrive — so an
  impostor answering at that address has harvested a live single-use code by the time the
  fingerprint is compared. The message order is deliberate and is not changing: what covers the
  code is TLS, so join over `wss://`, and treat a `wrong_hub` refusal as a code to re-mint rather
  than as a typo.
- `GET /api/mesh` lists peers and hubs with fingerprint, `online`, `rtt_ms` and build.
  `POST /api/mesh/{id}/revoke`, or `kampr mesh revoke`, cuts one off — and ends the link that is
  already open rather than waiting for the next handshake.
- A hub also gets a **device row** on each peer, so it appears in that peer's device list and is
  revocable there. No token is ever minted against it, so nothing can present it as a bearer.

### Relay, and backpressure per hop

The hub keeps **one** `watch` per pane per link however many clients are looking at it, and a
**shadow** of that pane's cell grid — the last state the peer published, not a second emulator.
There is still exactly one emulator per pane and it runs on the node that owns it.

The shadow is what makes the backpressure rule hold at this hop without a second mechanism:

- **Peer → hub.** The peer's outbox is the ordinary bounded client queue. A hub that falls behind
  has that pane's queued patches dropped and gets one `grid.reset`. Frames are already coalesced to
  grid state by Herdr, so a reset costs one full grid (~4 KB) and never a backlog.
- **Hub → client.** Same rule, same code, and the reset is served **from the shadow** — so a purge
  costs no round trip to the peer at all, and a second client joining a peer pane renders
  immediately from memory.
- **Hub fan-out.** A client that overruns the hub's per-pane channel has *its own* queued grid
  frames dropped and rejoins at one `grid.reset` from the shadow. Everything else stays queued in
  order: a `convo.turn` dropped here is gone for good, because the pane's own node recorded it as
  delivered when it handed it to the hub. A client that is not draining the frames it cannot drop
  has that pane's stream ended with `stream_unavailable` rather than held without limit — the depth
  is a window, not a promise, and raising it would only widen it.

**A reflowed watch is relayed as a view of its own.** A `watch` with `reflow` on a peer's pane is
asked of the peer as a watch of the pane id with `~<cols>` appended, and the peer serves that id
exactly as it serves a reflowed watch of the pane, addressing every frame to it. So each width is
one more pane on the link: one `watch` per width however many of the hub's clients ask for it, its
own shadow and stitched history, and the pane's own grid untouched for every client that asked for
no width. The hub carries the peer's `reflow` label on each `grid.reset` and hands `find`,
`convo.load`, `convo.sub` and `convo.find` about that client's watch to the view's id, so history
and search count rows of the re-laid width; everything the peer says under the view's id reaches
the client as the pane it watched. Input, sizing and every other verb still name the pane.

```
hub  → peer  { "t":"watch", "pane":"01JNODE/n:01k8…~40", "scrollback":true, "conversation":true }
peer → hub   { "t":"grid.reset", "pane":"01JNODE/n:01k8…~40", "cols":40, …, "reflow":"on" }
hub  → phone { "t":"grid.reset", "pane":"01JNODE/n:01k8…",    "cols":40, …, "reflow":"on" }
```

A node answers the `~` form for a hub only, and says it can with `caps.reflow` on its `hello`. A peer
whose `hello` does not claim it is asked for the pane itself, and the hub labels every reset of that
watch `"unsupported"`: an older node would answer the view's id with `unknown_pane`.

Nothing at either hop may purge a `scrollback`: history is append-only, keyed on absolute row
index, and no later reset repairs a hole in it. `pending` is likewise a fact about the pane rather
than a repaintable frame. Only `grid.reset` and `grid.patch` are droppable, exactly as on a local
pane.

Scrollback is stitched at the hub by absolute index. If a peer's ring restarted — a gap it could
not bridge, or a width change — the hub **discards what it held** and advances `from_top` rather
than splicing two stretches that are not adjacent, and sets `capped`. That is the same honesty rule
the node applies locally, applied a second time.

### Version skew and latency

`rtt_ms` on a `kind: "peer"` node is the **mesh link's own measured round trip**, from the hub's
`ping` to the peer's `pong`, plus that node's own herdr round trip. On a `kind: "local"` node it is
the herdr socket ping. So a peer on a slow link reads as slow, and a client that renders `rtt_ms`
shows the number that explains it.

`build` on each node is that node's kampr build. Two nodes in one herd may be running different
releases; a client can only say so if each node names its own, and this is that field.

`update` is the release that supersedes that node's `build`, as a version rather than a flag — a
boolean says a machine is stale without saying what it is stale against. **It is absent whenever
there is nothing to say**, and a client renders all of those cases identically, which is not at
all:

- the node is on the latest release;
- the node could not reach GitHub, so it does not know;
- the node's build is not a version this can compare (a working copy between two tags);
- its operator set `[update] check = false`, and the node never asked.

**Each node answers for itself; a hub never judges a peer.** Only the node knows what it is
running, and only its own config can say whether it may ask GitHub at all — a hub that filled the
field in for a silent peer would be publishing a judgement produced by a request that peer's
operator declined. A hub re-publishes a peer's entry verbatim, so `update` travels the mesh on the
same path as `build`.

The check runs at most once a day, and its cadence is held on disk (`update.json` in the state
directory) rather than in the process, so a node under a supervisor that is restarting in a loop
is not a request in a loop. A failed check is retried in an hour, keeps the last good answer, and
never surfaces as `detail` — an unreachable GitHub is not a fault of the node.

A change to `build` or `update` is an ordinary `herd.patch`, because the check lands long after
the `herd` a client was greeted with.

**Nothing on this protocol installs anything.** There is no message that updates a node, and no way
for a hub to push a binary to a peer — `kampr update`, typed on the machine itself, is the only
path. A node that can type into every terminal on its host does not replace its own binary unasked,
and a hub that could push binaries would turn one compromised machine into code execution on every
machine the operator owns, which is a far larger blast radius than the pane access this protocol
already grants.

### When a peer drops

Its node flips to `online: false` with a `detail` saying so, delivered as an ordinary `herd.patch`.
**Its panes stay listed** — dropping them empties a node out of the UI at the moment the user most
needs to see that it exists and is unreachable. A live watcher gets
`error{code:"node_offline"}` on the pane; a new `watch` on it gets the same. Every other node in
the herd, including the hub's own, is untouched: a link owns nothing but its own tasks.

Recovery is unattended. The peer reconnects on its own backoff, its node flips back to `online`,
and clients see a fresh `herd` and a `grid.reset` per pane.

## Notifications

Additive to v1. Everything here is HTTP rather than socket messages, because a browser hands its
push subscription to the page as JSON and a service worker — which has no socket — has to be able
to re-register one on its own (`pushsubscriptionchange`).

A client shows nothing at all unless `hello.caps.push` is true. See `docs/16-notifications.md`.

```jsonc
// What this device may do, and what it has already asked for.
GET  /api/push
//   -> { "available": true, "key": "BMd9…", "secure_context": true, "unlocks": ["passkeys"],
//        "subscribed": false,
//        "endpoints": [ { "kind": "webpush", "endpoint": "https://…" } ],
//        "rules": [ { "pane_id": "01J.../w3:p2", "muted": true, "snooze_until": null } ] }

// The browser's own PushSubscription.toJSON(), plus a `kind`. `kind` is "webpush" from a browser
// and "unifiedpush" from an Android distributor — a label for the device list, never a branch:
// UnifiedPush 3.0 is RFC 8291, so both are delivered to identically.
POST /api/push/subscribe
//   { "endpoint": "https://…", "kind": "webpush", "keys": { "p256dh": "…", "auth": "…" } }
//   -> { "subscribed": true }
// The endpoint must be https and is upserted on the endpoint, not the device: a browser that
// re-subscribes gets the same endpoint back, and a stale row under another device would
// double-send. A device keeps at most 8.

POST /api/push/unsubscribe
//   { "endpoint": "https://…" }   -> { "subscribed": false, "removed": true }

// Snooze and mute, per agent and per device. `pane_id: "*"` covers every agent on this device.
// A rule that neither mutes nor snoozes deletes the row rather than storing a no-op.
POST /api/push/rules
//   { "pane_id": "01J.../w3:p2", "muted": false, "snooze_until": 1793000000 }
//   -> { "rules": [ … ] }

// Warm resume. The service worker fetches this while the notification is still being read, so
// the tap that follows opens onto data rather than a load.
GET  /api/warm?pane=01J.../w3:p2
//   -> { "t": "herd", "nodes": [ … ], "panes": [ … ], "role": "full",
//        "pending": { "t": "pending", "pane": "…", "question": "…", "options": [ … ] } }
```

**A `readonly` device may subscribe.** Being told an agent is blocked is *reading*, and it is the
whole point of a device you half-trust with a screen.

**A revoked device stops being woken immediately**, because `push_targets` is a join against live
devices in the same database — revocation is a `WHERE` clause, not a cleanup job.

### The push payload

What a service worker receives, after the browser has decrypted it. Versioned, because a service
worker outlives the page that registered it and may be older than the node sending to it.

```jsonc
{ "v": 1,
  "title": "claude · kampr needs you",
  "body": "Do you want to make this edit?",   // THE QUESTION, not just which agent
  "tag": "kampr.blocked",                     // one tag: the newest replaces, never stacks
  "count": 1,
  "pane": "01J.../w3:p2",                     // null on a batch — a tap opens the triage list
  "panes": [ { "pane": "01J.../w3:p2", "node": "01J...", "agent": "claude",
               "label": "kampr", "title": "Fix the push names",
               "detail": "Do you want to make this edit?" } ] }
```

**`kind: "approval"` (v5)** carries agent approvals (docs/28): each `panes[i].pane` is an approval
id, `agent` the grant, `node` the node's name and `detail` the summary. When exactly one is
outstanding, the top-level `approval` is its id and `pane` is absent. Sent only to `full` devices
whose subscription declared v5. Its Allow and Deny open the app at `/?approval=<id>&decision=…`,
and the app answers.

**A batch is newest first and titled by its newest**: `Fix the push names and 2 others finished`,
then one line per agent in the body, at most six and then `and N more`. An agent is named by its
session's `title` where it has one — the same title the herd carries — and by `agent · label`
otherwise, because every pane opened from a home directory has `~` for a workspace.

**Simultaneous blocks are one notification.** A 900 ms window opens at the first block; everything
inside it lands in one payload, split per subscription so a device that muted one of three agents
sees the other two rather than the whole batch or nothing.

**The body carries the question because the node already has it.** It is extracted for the
`pending` message off the screen (probe #42), so a notification that only named the agent would be
withholding what the node holds. On Android the OS may hold the app long enough that a tap arrives
before the socket is up, which is exactly when a body that says something useful earns its keep.

## Auth

The WebSocket carries a device token as a `Sec-WebSocket-Protocol` subprotocol of the exact form
**`kampr.token.<token>`**, echoed back verbatim by the server. The
node resolves it to a device and a role before `hello`. A client that sends any other subprotocol
spelling fails the handshake. An optional `?session=<label>` on `/ws` names the socket's session:
`kampr mcp` sends the directory its agent runs in, and approvals that socket asks for carry it
(control characters dropped, at most 120 characters). `readonly` devices get every server → client
message and are refused `input` / `answer` with `not_writer`. HTTP endpoints for enrolment
(`/auth/pair`, `/auth/webauthn/*`) are specified alongside the auth work, not here.

A pairing code is **not on its own a credential once any device is enrolled.** `kampr setup` prints
it into a Herdr popup pane, and a `readonly` device receives every frame of every pane — so a code
minted for the console stays inert until an operator arms it from that console, for a short window.
The keypress is the channel a watching device does not have. A code handed back over an
authenticated `POST /api/pair` was never on a screen and is armed as it is minted.
