# 37. Pull requests

**Status: the reads, the hub's list and both clients are built (§1–§6). Notifications (§7) and
automations (§8) are designed and not built.**

One screen of the pull requests that concern the person whose herd this is: theirs that somebody has
answered, the ones waiting on their review, and the ones they looked at that have moved since. It is read with the `gh` each
machine is already logged in to. No token leaves its machine and the hub never holds one.

## 1. What GitHub does

Measured on 2026-12-30 with `gh` 2.108.0 and three logins on three machines.

- **An organisation behind SAML says nothing when a token has not been let in.** A search leaves its
  pull requests out with no error, and so does one that names it (`org:…`). Only asking for the organisation itself
  answers `403`. An empty list and a blocked one look the same.
- **Two lists tell them apart.** REST's `user/orgs` names every organisation the login is in. GraphQL's
  `viewer.organizations` leaves out the ones the token may not read. What is in the first and not the second needs SSO.
- **The same login sees different things on different machines**, so a machine is chosen by login and
  organisation, not by login.
- **One machine can hold several tokens for one login**: `GITHUB_TOKEN` in the environment, and another in the
  keyring. `gh auth status --json hosts` lists each with its `tokenSource`.
- **Four searches of thirty in one query is too heavy** for a large organisation: GitHub answered with a page of HTML.
  One search to a request works. The limit is about ten seconds, and `reviewDecision` is what uses it: fifty rows
  took 7 to 10 s with it and failed once in three, and 2 s without it and the checks. A row that is only a team's has neither.
- **A dismissed review is not a request.** A push that dismisses somebody's approval does not ask them again, so
  `review-requested:@me` never finds it.
- **The timeline leaves out some reviews.** One that only answers in code comment threads is in a pull request's
  `reviews` and not in its `timelineItems`. Reviews are read from there and put in order by time.
- **Marking a branch ready asks its code owners**, and whoever did it can be one of them.
- **Named is not always personal.** One repository asks seven people by name on every pull request.

## 2. The machine's ops

Both are `manage` ops that change nothing. They are named in `NodeEntry.ops` where `gh` is installed, and `[git] gh = "off"`
turns them off with the rest.

```jsonc
{ "t": "manage", "op": "prs.logins", "node": "01J…" }
{ "t": "managed", "op": "prs.logins", "ok": true, "logins": [{
    "id": "github.com/dbrain#keyring",      // names this token to prs.read, and nothing else
    "host": "github.com", "login": "dbrain",
    "orgs": ["iflix"], "blocked": ["megaport"],
    "trouble": "…"                          // the token no longer works; orgs and blocked are empty
}] }

{ "t": "manage", "op": "prs.read", "node": "01J…", "args": ["github.com/dbrain#keyring"] }
{ "t": "managed", "op": "prs.read", "ok": true, "reads": [{ "id": "…", "team": 169, "prs": [ … ], "trouble": "…" }] }
```

`prs.read` answers with facts and not judgements: each pull request, which searches found it, and its last thirty
events in order. The hub decides what they mean, so a phone, a terminal and a notification agree.

The searches are open ones by the login; open ones asking for its review by name; open ones asking for it or its teams;
and those it commented on or reviewed, updated in the last 14 days.

## 3. The hub's list

`hello.caps["prs.list"]` says the node a client is connected to answers this. Its `node` is that node's own id.

```jsonc
{ "t": "manage", "op": "prs.list", "node": "01JHUB", "mode": "fresh", "rid": "…" }   // mode is optional
{ "t": "managed", "op": "prs.list", "ok": true, "rid": "…", "pulls": {
  "at": 1798597119,                       // when GitHub was asked, unix seconds
  "prs": [{
    "url": "https://github.com/megaport/klaxon/pull/228",
    "host": "github.com", "repo": "megaport/klaxon", "number": 228,
    "title": "PLAT-4003: feat(rules) decode OSPF state change traps",
    "author": "SKKapalavai", "login": "dbrain",
    "state": "open",                      // open | draft | merged | closed
    "updated": 1798085400,
    "group": "needs",                     // needs | mine | changed | team | bots | old
    "why": "dismissed",                   // see below
    "who": "SKKapalavai", "when": 1798009260,
    "others": 6,                          // how many more were asked by name
    "review": "required",                 // approved | changes | required, or absent
    "checks": "pass",                     // pass | fail | pending, or absent
    "bot": { "who": "copilot-pull-request-reviewer", "when": 1798000000 },   // the newest, on one's own
    "loud": true                          // worth interrupting somebody for, by the settings
  }],
  "more": { "team": 119 },                // how many of a group were not sent
  "accounts": [{ "host": "github.com", "login": "dbrain", "node": "01J…",    // the machine that read it
                 "blocked": ["megaport"], "trouble": "…" }],
  "notify": { "megaport": "named", "megaport/klaxon": "list" } } }
```

Rows are in the order to draw them. `why` is one of `dismissed`, `asked`, `team`, `approved`, `changes`, `replied`, `pushed`,
`merged`, `closed` or `waiting`, and is open to more: a client draws one it does not know as the word itself.

**Choosing machines.** For each login the hub takes the fewest tokens that between them read every organisation any of
them can. `blocked` is what is left that none can. A token that fails to read is left out and the rest chosen
again, once. Logins are asked for every 30 minutes.

**Cost.** GitHub is asked only when a client asks, and an answer under a minute old is given again. `mode: "fresh"` asks
regardless. A client asks as the screen opens and every two minutes while it is shown. Everybody asking at once waits on one read.

**The rules.** A *person* is any account that is not a bot. *Your last act* is your newest commit, comment, review,
merge or close.

| Group | What is in it | `loud` |
|---|---|---|
| `needs` | your review was dismissed and you have not given another; or you are asked by name | unless it already has its approvals, or it was your own push that asked |
| `mine` | open and by you | when a person commented or reviewed after your last act |
| `changed` | you acted on it, and a person pushed, commented, merged or closed after that; one that is over is there for three days | never |
| `team` | only a team of yours is asked | never |
| `bots` | you are asked by name, by a bot | never |
| `old` | would be `needs` or `team`, and nothing has happened for 30 days | never |

`team`, `bots` and `old` are folded. Drafts that ask for a review are left out.

## 4. Settings and what was seen

```jsonc
{ "t": "manage", "op": "prs.notify", "node": "01JHUB", "name": "megaport/klaxon", "mode": "list" }
{ "t": "manage", "op": "prs.seen",   "node": "01JHUB", "args": ["https://github.com/…/pull/24"] }
```

`name` is a repository or an organisation, and a repository's own setting wins. No `mode` clears it.

| `mode` | Named requests, replies and dismissed reviews | The rest |
|---|---|---|
| `named` (the default) | loud | listed |
| `list` | listed | listed |
| `muted` | hidden | hidden |

`name` is kept and answered in lower case, and compared without case. It carries no host. Both ops take effect on the
answer already held, so a client asks again without `fresh`.

`prs.seen` marks a pull request as it stands. It leaves `changed` and stops being `loud` until something else happens. A client
sends it when a row is opened. Both are kept by the hub in `prs.json`, so every device agrees, and both need a device that may write.

## 5. In the clients

- **Way in:** "Pull requests" in the app's search and in the go-to box, and `prefix ctrl+p` in the terminal.
- A loud row carries a mark. A row says why it is there: "your review was dismissed · 22 Dec", "you and 6 others asked".
- Opening a row opens its page on GitHub and marks it seen.
- The setting for a repository or its organisation is on its rows.
- A blocked organisation is a line of its own: "megaport needs SSO on every machine logged in as dbrain".
- The last answer is kept and drawn while the next is asked for.

## 6. What it does not do

- It cannot act on GitHub: no approving, merging or commenting.
- It does not know which machine has a repository checked out, so a row does not lead to its diff in Kampr.
- A pull request you were only mentioned on is not in `changed`.

## 7. Notifications and automations

[docs/38](./38-automations.md). A row that would be marked is a notification by a built-in rule, and any other rule can listen for the same things.
`prs.news` (`args`: an etag or a dash, a space, and an id from `prs.logins`) answers `news`, each `id` with an `etag` where its notifications feed has moved. It is how the hub knows when to read
again with nobody watching.
