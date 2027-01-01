# Kampr

Remote access to your herd: a Rust node beside [herdr](https://herdr.dev/) on each machine, and a
Compose Multiplatform client that reaches it from a phone or a browser.

`CLAUDE.md` is a symlink to this file. `client/` and the crates with traps of their own (`kampr-core`,
`-node`, `-herdr`, `-fleet`, `-journal`) carry an `AGENTS.md` beside their code. **Reviewing rather
than building? Read [`.claude/skills/kampr-review/SKILL.md`](./.claude/skills/kampr-review/SKILL.md)
first.** Several deliberate conventions here look like defects without it.

## Check your work

- `make test-fast` runs the ~1,500 tests that need no herdr, in about 20 s. Use it as the inner loop.
- `make check` is the gate: fmt, clippy, every test including the live herdr suites, the client
  and packaging. CI runs the same targets, so green here means green there.

## Where to look

| Question | Read |
|---|---|
| How does it work, and why that way? | [`ARCHITECTURE.md`](./ARCHITECTURE.md), [`docs/adr/`](./docs/adr/) |
| What does herdr actually do? | `scripts/probe <words or #>`. The [probe log](./docs/03-probe-log.md) is 600 KB; search it, never read it whole |
| Wire protocol / threat model | [`docs/04`](./docs/04-wire-protocol.md) / [`docs/08`](./docs/08-threat-model.md) |
| Build broken? Shipping? | [`docs/09-toolchain.md`](./docs/09-toolchain.md) / [`docs/07-android-release.md`](./docs/07-android-release.md) |
| Mesh, notifications, passkeys | [`docs/15`](./docs/15-mesh-deployment.md), [`docs/16`](./docs/16-notifications.md), [`docs/10`](./docs/10-passkeys.md) |
| Terminal client, harness transcripts, fleet runs, agent status | [`docs/11`](./docs/11-cli-briefs.md), [`docs/12`](./docs/12-harness-briefs.md), [`docs/13`](./docs/13-fleet-runs.md), [`docs/14`](./docs/14-agent-status.md) |
| Native sessions, muffit sessions, Docker containers | [`docs/17`](./docs/17-native-sessions.md), [`docs/18`](./docs/18-muffit.md), [`docs/19`](./docs/19-docker.md) |
| What Claude reports without its terminal, and the plan for a pane that needs none | [`docs/20`](./docs/20-conversation-parity.md), [`docs/21`](./docs/21-conversation-sources.md) |
| `OSC 7501` status records and `OSC 7577` program resume (Rex's protocols) | [`docs/24`](./docs/24-program-status.md), [`docs/25`](./docs/25-program-resume.md) |
| What to send a program for a wheel, drag or click, decided by the modes it set rather than its name | [`docs/26`](./docs/26-pane-modes.md) |
| What the terminal client draws and sends of the wire, against the web client, and its keys | [`docs/27`](./docs/27-tui-parity.md) |
| An MCP server so agents run things on other nodes without ssh, and the grants and approvals that govern it (built) | [`docs/28`](./docs/28-mcp.md) |
| Mounting a node's files on the machine an agent runs on (ideas, parked) | [`docs/29`](./docs/29-mounts.md) |
| Running agents in a container with no LAN and no credentials until granted, and what persists (design, parked) | [`docs/39`](./docs/39-sandboxes.md) |
| Ended sessions kept on disk and searchable, list filters and focus, tags (built) | [`docs/30`](./docs/30-history-and-filters.md) |
| Reaching a dev server on another machine's localhost from a phone through the hub (built) | [`docs/31`](./docs/31-forwarded-ports.md) |
| What every agent did while nobody was looking, and the summary a small model writes on request (built) | [`docs/35`](./docs/35-while-away.md) |
| Pictures a program draws in a Kampr session (kitty graphics), on every client (built) | [`docs/32`](./docs/32-terminal-images.md) |
| Staging, committing, pushing and pull requests from a client, and sending review comments to an agent (built) | [`docs/33`](./docs/33-git-and-review.md) |
| Pull requests across every GitHub login in the herd, and what is worth a notification (list built) | [`docs/37`](./docs/37-pull-requests.md) |
| Rules: when something happens, notify, run a command or prompt an agent; what can be listened to (built) | [`docs/38`](./docs/38-automations.md) |
| What happens when a program in a pane copies, and what a tap, long press or double click takes (built) | [`docs/34`](./docs/34-clipboard.md) |

`docs/01`, `02`, `05` and `06` are history, not status.

## The rules

1. **The probe log is the only source of facts about herdr.** If a fact isn't there, probe it and
   append a row ([`probe-herdr` skill](./.claude/skills/probe-herdr/SKILL.md)). Never renumber a
   row. A guard test enforces this.
2. **Measure, don't reason.** Reproduce in a harness first, then revert the fix and watch the test
   fail. If a test still passes with the defect restored, delete it (#191).
3. **Nothing reshapes or focuses a pane because somebody looked at it.** Only a person's explicit
   request may take a found pane's PTY. [ADR 0015](./docs/adr/0015-what-may-write-to-a-pane.md) is
   the whole rule, and a guard test fails on a new `Controller::claim` caller.
4. **Bug fixes and logic changes are TDD**, at integration level where one exists
   (`crates/kampr-node/tests/it/live.rs` drives a real herdr).
5. **Zero comments by default.** Comment only a non-obvious *why*: a constraint, a workaround, an
   invariant or a probe citation. Don't add docstrings that restate the code.
