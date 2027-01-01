# Sandboxes (design, parked)

**Status: nothing built, nothing measured.** Written 2027-01-01 to think about. What other products
do is from their documentation, not from running them.

The goal: start a terminal or an agent that behaves as if it were on a spare machine with internet and
nothing else. It can't reach the LAN, holds no credentials, and can't touch the host's files, until
somebody grants it a specific thing, once, for a while or for good.

**These are guard rails, not a security boundary.** They stop an agent doing something unwanted by
accident: pushing to `main`, deleting the wrong tree, restarting the wrong machine. They do not stop one
that is trying to get out, whether by itself or through instructions planted in a web page. The
interface should say so.

## What we settled

| | Decision | Why |
|---|---|---|
| Isolation | An ordinary container per project | A VM per sandbox costs memory these machines don't have spare |
| Docker inside | The sandbox's own daemon, never the host's socket | `docker compose up` has to work, and a stray prune must not touch the host's containers |
| Internet | Open | Searching and installing packages shouldn't need asking |
| LAN | Blocked, opened per address and port | |
| Credentials | None, added by a grant | |
| Git | `origin` is a repo the host holds | It is the one place a push can be checked before it leaves |
| Files | Its own clone | The host's checkout, and anything untracked in it, stays out of reach |

## Shape

```
 host node                                   sandbox (one container per project)
 ├─ grants and cards  ◄── request_access ──  ├─ a Kampr node, adopted (docs/19)
 ├─ git origin (bare repo) ◄── fetch/push ─  ├─ the clone, at the same path as on the host
 └─ state directory ──── mounted ─────────►  ├─ claude, codex, shells
                                             ├─ dockerd, started when first needed
                                             └─ firewall: internet yes, private ranges no
```

- **Launching** is a "Sandbox" choice when starting a session. The first use in a project creates the
  container; later sessions join it.
- **Adoption already does the plumbing.** The node inside is linked over the `docker exec` pipe, so
  panes, conversations and diffs work without the sandbox having a route to the host.
- **Firewall:** rules on the container's outward interface drop private, link-local and CGNAT ranges,
  for the sandbox and for containers it starts. IPv6 is off, or a LAN's global addresses get through.
  The host's own LAN address is a private address, so it is covered too.
- **Claude's own permission prompts** can then be off, leaving only the questions in §Access.

### Memory

- One container per project, shared by every session in it.
- `dockerd` starts on first use, and an idle sandbox stops.
- A memory and swap limit per sandbox, so a runaway build dies inside it.
- The real cost is duplicates: a second Postgres, a second language server. A grant to one port on the
  host can replace the first.

## What persists

The container is disposable: updating the image recreates it. So everything worth keeping lives in
mounts, under Kampr's state directory on the host where it can be read and backed up.

| What | Proposal |
|---|---|
| **Claude's memories** | The host's own memory directory for this project, mounted writable, so either side learns from the other |
| **`CLAUDE.md`, rules, skills, agents** from `~/.claude` | Mounted read-only |
| **`settings.json`, hooks, MCP servers** | **Not shared.** Written by Kampr for the sandbox |
| **Login** | The sandbox's own, signed in once and kept |
| **Transcripts** | Kept per project on the host, so history, search and `claude --resume` outlive the container |
| **The clone** | Kept until removed by hand |
| **Docker images and volumes** | A volume per project, never shared: two daemons can't use one data directory |
| **Package caches** | A volume per project. Sharing one across projects saves disk but lets one break another |
| **Kampr's state in the sandbox** | Kept. Adoption puts it at `/.kampr` in the container today, which a recreate loses |
| **Grants** | On the host, never inside |

Details that decide whether this works:

- **`CLAUDE_CONFIG_DIR` points at the mounted directory.** Without it `~/.claude.json` sits beside the
  directory rather than in it, and is lost on a rebuild
  ([Claude's dev container docs](https://code.claude.com/docs/en/devcontainer)). Claude's memory docs
  warn that `~/.claude/CLAUDE.md` can stop loading when it is set, so mount that file inside the
  configured directory.
- **The clone sits at the same absolute path as on the host.** Claude names a project's directory, its
  memories included, after the repository's path
  ([memory docs](https://code.claude.com/docs/en/memory)). The same path means the same name, and paths
  quoted in memories stay true.
- **Sharing `settings.json` has already failed once**: on a sandbox sharing the host's, the hooks
  stopped working, because hooks name commands that exist on only one side.
- **Claude's login is a real credential inside the sandbox**, and the one exception to holding none. A
  separate sign-in means it can be revoked alone. Copying the host's login instead risks each side
  refreshing it out from under the other; that is unproven.
- **Codex** needs the same treatment for `CODEX_HOME`, and other agents for their own directories.

**Memories cut both ways.** They can hold host names, addresses and habits from unsandboxed work, and
what a sandboxed agent writes will be believed by an unsandboxed one later. The alternatives are
mounting them read-only, or giving the sandbox its own copy with changes offered back as a diff.
Shared and writable suits guard rails; a stricter sandbox should use the diff.

## Access

The agent asks with a `request_access` tool, or a wrapper asks for it when something is refused. The
card on the phone offers once, an hour, always for this project, or no. docs/28's cards, rules and
audit are the starting point.

| Grant | What it does |
|---|---|
| A LAN address and port | Opens the firewall to it |
| A credential | Puts a narrow, preferably short-lived token in the sandbox and removes it at the end |
| A host directory | Mounts it. A running container can't gain a mount, so this restarts the sandbox or copies |
| Git, per repository | Below |

Removing a token from the sandbox doesn't revoke a copy of it, so anything important should also expire
or be revoked where it was issued.

### Git

| Level | A push |
|---|---|
| Read only (default) | Is refused |
| Ask first | Waits on the host with its diff on the phone, and goes out on approval |
| Draft PRs only | Goes out to `agent/*`, with pull requests opened as drafts. `main`, tags, deletes and force pushes are refused |
| Full write | Goes out, for that repository only |

- GitHub's permissions can't say "drafts only", so the host enforces it. The real token stays there.
- Pull requests are a few tools (open a draft, describe, comment, read reviews), not `gh`, whose
  GraphQL is hard to filter. Marking ready and merging stay with the operator.
- **A draft branch can still run CI**, perhaps with the repository's secrets. Changes under
  `.github/workflows` always ask, and a repository whose CI holds secrets should stay on ask first.
- docs/33 already has the diff, push and pull request screens.

## Other things to decide or not forget

- **Files git doesn't track.** A clone has no `.env`, local config or uncommitted work. Kampr should
  list what was left behind and offer to copy chosen files, because `.env` is often the credential
  being kept out.
- **Getting work back.** Pushing to the host-held `origin` puts commits on the host, where they can be
  fetched into the real checkout. Uncommitted work needs a diff to apply.
- **Commit identity.** Name and email are copied in. Signing keys are not, so commits are unsigned
  unless the host signs them on the way out.
- **Toolchains.** Use the repository's dev container or Dockerfile if it has one, otherwise a stock
  image. Either way Kampr adds the daemon, firewall and agent.
- **Dev servers** in the sandbox, and in containers it starts, should appear in forwarded ports
  (docs/31).
- **The node inside is less trusted than its host.** It must not answer its own requests, and Kampr's
  MCP inside must not reach other machines, or the sandbox is one `kampr_run` from being pointless.
- **Names that lead home.** A public name that resolves to the router's outside address may loop back
  to a service on the LAN, past the firewall. Block those addresses too.
- **`--privileged`** is the simple way to run Docker inside, and gives root in the sandbox the host's
  devices. Sysbox or a rootless daemon avoids that, with more to install or more that doesn't work.
- **Macs** run containers in Docker's existing VM, so no second VM, but the firewall and mounts need
  trying there.
- **Cleaning up.** Show each sandbox's disk use. Removing one should say what goes and what stays.

## Why not an existing product

| | |
|---|---|
| [Docker Sandboxes](https://docs.docker.com/sandboxes/security/) | The closest: own Docker daemon, clone mode, host-held credentials and [approvals](https://docs.docker.com/ai-governance/local/approvals/). Each is a microVM, which rules it out on memory. Linux support is [Ubuntu only](https://docs.docker.com/sandboxes-cli/install/) |
| [NVIDIA OpenShell](https://github.com/NVIDIA/OpenShell) | Open source, can use plain containers, and has approvals and host-held credentials. It blocks every unlisted site, and its docs don't mention Docker inside. Worth copying: [the agent proposes the rule it needs](https://docs.nvidia.com/openshell/latest/how-it-works/policies/advisor) |
| [Claude Code's sandbox](https://code.claude.com/docs/en/sandboxing) | Limits files and domains for a process. Not a separate machine with its own Docker |
| Dev containers | The same base as this, without grants, cards or git rules |

If memory stops being the constraint, Docker Sandboxes deserves another look before building more.

## Order

1. **The container:** image, firewall, persistence, and the "Sandbox" choice. Measure idle memory with
   and without `dockerd`, prove the LAN is blocked from a nested container, and recreate the container
   without losing memories, login or history.
2. **Git:** the host-held `origin`, read only and ask first, then drafts only.
3. **Access:** `request_access`, cards, LAN grants and expiry.
4. **Credentials:** GitHub first, then whatever turns out to be asked for.

The first is useful alone: read-only git, no LAN, and work brought back by hand.

## Questions for the operator

1. Memories: shared and writable, read-only, or changes offered back as a diff?
2. One sandbox per project, or also throwaway ones that keep nothing?
3. Is a separate Claude sign-in per machine fine, shared by that machine's sandboxes, or one each?
4. Should some projects start in a sandbox by default?
