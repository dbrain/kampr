# 37. Pull requests

**Status: built, on the node, the hub and both clients.** Notifications and what a pull request can set off are docs/38.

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
again, once. A machine is asked for its logins when it joins the herd or first has `gh`, and every 30 minutes
after. A client's `mode: "fresh"`, here or on `prs.one`, asks them all again unless that was in the last 15 seconds, so somebody who has just run `gh auth login` or `gh auth refresh`
sees it. The hub's own reads (docs/38 §6) never do. A machine that did not say is asked again after 5 minutes.

**Cost.** GitHub is asked only when a client asks, and an answer under a minute old is given again. `mode: "fresh"` asks
regardless. Everybody asking at once waits on one read.

**Kept up to date.** `hello.caps["prs.watch"]`. A client that is showing the list, and is itself on screen, sends `{ "t": "prs.watch" }`
and is sent `{ "t": "prs", "pulls": { … } }`, `pulls` as above: what the hub holds at once, then the whole list whenever it reads differently,
until `prs.unwatch` or the socket goes. So a row opened or a setting changed on one device is on the others straight away. While anybody
watches, the hub looks at each chosen login's notifications feed as the watch starts and every minute (`prs.news`, which costs nothing where it has not moved) and reads GitHub
when it has, or after 5 minutes regardless, because checks are in no feed. An agent's grant may not watch. A client whose hub has no such cap
asks as the page opens and every two minutes while it is shown, as the terminal does.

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
- **Beside Sessions and Machines** in the app, a third view, **PRs**, with the number of loud rows. It is there once a machine has a login, and
  Appearance turns it off on that device, which also stops the watch. A row there leads to the session with its branch checked out, or else to the page. The folded groups are one line each and lead there too.
- A loud row carries a mark. A row says why it is there: "your review was dismissed · 22 Dec", "you and 6 others asked".
- Opening a row opens its page on GitHub and marks it seen.
- The setting for a repository or its organisation is on its rows.
- A blocked organisation is a line of its own: "megaport needs SSO on every machine logged in as dbrain".
- The last answer is kept and drawn while the next is asked for.

## 6. What it does not do

- It cannot act on GitHub: no approving, merging or commenting.
- A pull request you were only mentioned on is not in `changed`.

## 7. Notifications and automations

[docs/38](./38-automations.md). A row that would be marked is a notification by a built-in rule, and any other rule can listen for the same things.
`prs.news` (`args`: an etag or a dash, a space, and an id from `prs.logins`) answers `news`, each `id` with an `etag` where its notifications feed has moved. It is how the hub knows when to read
again with nobody watching.

## 8. A branch's own pull request

What a branch's pull request says, beside the branch in Review changes (docs/33), and what to do about it handed to the agent working there.

**The machine with the checkout is not asked.** Its `gh` may not be let in to that organisation while another machine's is. The repository summary says
`"repo": "github.com/megaport/klaxon"`, from the remote the branch follows (lower-case host, no `.git`, no credentials; absent where the remote is not a host and a path of two parts).
The hub then picks a token that reads that organisation, as §3 does for a list.

```jsonc
{ "t":"manage", "op":"prs.one", "node":"01JHUB", "name":"github.com/megaport/klaxon", "args":["feat/ospf"], "mode":"fresh" }   // mode is optional
{ "t":"managed", "op":"prs.one", "ok":true, "pull": {       // null where the branch has none
  "at":1798597119, "url":"https://github.com/megaport/klaxon/pull/228", "number":228, "title":"…", "author":"…",
  "state":"open", "review":"changes", "checks":"fail",      // as in a row of §3
  "passed":12, "pending":1,
  "failing":[{ "name":"test / unit", "url":"https://…", "summary":"3 failed", "notes":[{ "path":"src/a.rs", "line":42, "text":"…" }] }],
  "threads":[{ "id":"PRRT_…", "path":"src/a.rs", "line":42, "from":40, "side":"new", "resolved":false, "outdated":false, "url":"https://…",
               "said":[{ "who":"sam", "bot":false, "when":1798597000, "text":"…" }] }],
  "said":[{ "who":"sam", "bot":false, "when":1798597000, "how":"changes", "text":"…", "url":"https://…" }],
  "more":{ "threads":3 } } }                                // how many of a list were not sent
```

- `threads` are in the order of the files, unresolved first. `line` is absent on one about a whole file or whose line is gone. `how` is `approved`, `changes` or `commented`; reviews with no text and
  no verdict are left out.
- An answer under 30 seconds old is given again unless `fresh`. A client asks when Review changes opens, when a pane whose branch has one is come back to, and every minute while it is on screen.
- `hello.caps["prs.one"]` offers it. A branch whose organisation no machine reads is refused with a message that says so.
- The machine's half is `prs.look` (`args`: a login's id, `owner/name`, the branch), answering `pull` as above. It is offered in `NodeEntry.ops` beside `prs.read`.

**Which session is on it.** A row of `prs.list` has `"panes": ["01J…/n:4"]`: the sessions whose directory has that pull request's branch checked out. The hub asks each machine `git.where`
(`args`: directories, answered `"where":[{ "dir":"…", "root":"…", "repo":"…", "branch":"…" }]`), no more than every 30 seconds, and leaves out a machine that does not say in time. A pull request from a fork is matched
by the fork's own name.

**Sending it to the agent.** The person picks threads, comments and failing checks (the unresolved threads and the failing checks are picked to begin with, a bot's are not) and they go as one message, by the pane's reply path,
as a review of docs/33 does and with the same rules about an agent that is waiting on an answer:

````
From pull request #228 (https://github.com/megaport/klaxon/pull/228), 3 things:

1. src/a.rs:40-42, sam wrote:
> What the comment says,
> quoted line by line.

mo answered:
> The reply.

2. sam asked for changes:
> The review's own words.

3. The check "test / unit" failed: https://…
> 3 failed
> src/a.rs:42: what it said

What the person adds, where they wrote something.
````

One thing is `1 thing`. A review with no text is `2. mo approved.`, a check with no address is `The check "lint" failed.`, and a blank line that is quoted is `>` alone. This is other people's text going to an agent, which is why somebody picks it, sees all of it and presses send: no rule can (docs/38 §7).
