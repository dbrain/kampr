# 38. Automations

*Something happens* → *do something else*. One framework for both halves: whatever can happen is announced with the
fields it can be filtered on, a rule binds it to one or more actions, and notifications are one of the actions.

## 1. What there was

There was no event bus. Notifications were four hardcoded kinds, each fed by its own differ over the herd model
(docs/16). What can happen was found by reading every place that notices something:

| Something | Known today by | On the hub for every machine | Fields it carries | Used now |
|---|---|---|---|---|
| An agent blocks or finishes | herd diff | yes | machine, directory, workspace, agent, tags, title | yes, as a set |
| A command exits (`fleet.run`) | herd, until it is forgotten | yes | exit code, signal, command, who started it | yes |
| A machine drops or comes back | herd diff | the hub is what notices | name, tags | yes, after two minutes |
| A container crashes, turns unhealthy or cannot be re-adopted | docker, then herd | yes | name, image, project, service, exit code | yes |
| A pull request asks, answers, moves or fails | docs/37's read | yes, through each machine's `gh` | §3 | yes |
| A script says so | nothing did | needed a way across | its own | yes, `kampr fire` |
| An agent asks for a grant | approvals | the node it dialled | grant, action | yes, as a set |
| A session opens or closes | herd diff | yes | as the pane | yes |
| Ports listening, an update out | herd diff | yes | as the pane or machine | later, one differ arm each |
| Worktrees, commits, pushes, copies, uploads | an ack and the audit log | only what this hub relayed | path, branch, sha | later, needs a message from peers |
| Claude's hooks | the node beside it | no | tool, error kind | later, and noisy |
| Words in a terminal's output | nothing | no | none | not planned: a rule's own output matches it |

What can be done, and how ready it was:

| Action | Before | What it needed |
|---|---|---|
| Notify | set-shaped, words fixed by kind | a kind whose words, tap target and buttons come from the payload |
| Run a command on a machine | `fleet.run`, callable without a client | nothing |
| Prompt an agent that is already open | tangled in the client's socket; its result went only there | `pane.say`, run where the pane is and answered with what the box did |
| Every other manage op (close, containers, worktrees, git) | callable without a client | an entry in the action list when something wants it |

## 2. The pieces

- A **trigger** is announced by the hub: `{name, source, label, fields}`. Clients draw what they are told, so a new one needs
  no client release.
- A **fact** is one time it happened: the trigger, a key that makes it once-only, a title, a link, and its field values.
- A **rule** is triggers, conditions that must all hold, and actions done in order.
- **Automatic or asked** is the rule's own setting. `tap` sends a notification with a Run button and waits in the list; `auto` just
  does it.

Rules live on the hub in `autos.json`. A node that is nobody's hub has its own.

## 3. Triggers and fields

Every fact has `machine`. Agent and pane facts add `machine_tags`, `agent`, `workspace`, `cwd`, `tags`, `title`, `pane`.

| Trigger | When | Its own fields |
|---|---|---|
| `agent.blocked` | an agent needs you | |
| `agent.done` | an agent finished | |
| `agent.asks` | an agent's grant waits for you to allow something (docs/28) | `agent` (the grant), `session`, `action`, `cwd`, `asks` |
| `session.opened` | a session has been there for five seconds, or an agent is in it sooner | `kind` (terminal, command), `command`, `started_by`, `rule` |
| `session.closed` | one that was opened has been gone for ten seconds from a machine that is still there | the same, as they last were |
| `run.finished` | a command ended | `command`, `ok` (yes, no), `exit`, `rule` |
| `machine.offline`, `machine.online` | gone for two minutes, and back after that | `tags` |
| `container.crashed`, `container.unhealthy` | | `container`, `image`, `project`, `service` |
| `container.adoption` | an adopted container cannot come back | `container` |
| `pr.asked` | you are asked by name | the pull request's |
| `pr.dismissed` | your review was dismissed | the pull request's |
| `pr.replied` | a person commented on or reviewed yours | the pull request's, and `how` (approved, changes, replied) |
| `pr.pushed` | new commits on one you reviewed or commented on | the pull request's |
| `pr.closed` | one you acted on was merged or closed | the pull request's |
| `pr.checks` | checks settled on one of yours | the pull request's |
| `fired` | `kampr fire <name> key=value …` on any machine | `name`, and whatever was given |

A pull request's fields are `repo`, `org`, `number`, `url`, `title`, `author`, `author_is` (person, bot), `who`, `login`, `state`,
`review`, `checks`, `branch`, `fork` (yes, no) and `marked`: whether docs/37's list would mark it, which is what keeps notifications calm.

A condition is `{field, is, value}` with `is` one of `is`, `not`, `has`, `like`. Values compare without case; a comma-separated `value` is any of
them; `like` takes `*`. A list field (`tags`) matches if any member does. A field a fact does not have fails `is`, `has` and `like`.

## 4. Wire

All on the hub (`node` is the connected node's id), offered by `hello.caps["autos"]`.

```jsonc
{ "t":"manage", "op":"auto.list", "node":"01JHUB", "rid":"…" }
{ "t":"managed", "op":"auto.list", "ok":true, "autos": {
  "paused": false,
  "triggers": [{ "name":"pr.asked", "source":"pr", "label":"You're asked for a review",
                 "fields":[{ "name":"repo", "label":"Repository" },
                           { "name":"marked", "label":"Marked in the list", "values":["yes","no"] }] }],
  "actions": [{ "name":"notify", "label":"Notify me" }, { "name":"run", "label":"Run a command" },
              { "name":"prompt", "label":"Prompt an agent" }],
  "fills": ["url","repo", …],          // the fields a command or a prompt may take (§7)
  "rules": [{ "id":"prs", "name":"Pull requests that need you", "on":["pr.asked","pr.dismissed","pr.replied"],
              "when":[{ "field":"marked", "is":"is", "value":"yes" }],
              "do":[{ "act":"notify" }],
              "enabled":true, "builtin":true, "start":"auto", "most":20 }],
  "queue": […], "starters": […],      // below
  "waiting": [{ "id":"01J…", "rule":"01J…", "name":"Review it", "says":"sam asked for your review", "title":"klaxon#228 …", "at":1798597119,
                "does":"Run llm-pr-review https://… on claude-sandbox", "url":"https://…" }],
  "log": [{ "at":1798597119, "rule":"01J…", "name":"Review it", "title":"klaxon#228 …",
            "outcome":"done",             // done | failed | unknown | skipped | dismissed
            "why":"…", "pane":"01J…/f:3", "url":"https://…" }] } }
```

A rule's fields for **when and how many** apply to what it runs, prompts or notifies:

| Field | Default | Means |
|---|---|---|
| `wait` | 0 | seconds of quiet first. It happening again about the same thing starts the wait again, and it is done once, for the newest. If by then it is no longer so (the machine is back, the agent has been answered), nothing is done. At most a day |
| `at_once` | 1 | how many of its runs and prompts may be going together. 1 is one after another, 0 is any number |
| `most` | 20 | runs and prompts a day |

A run is going until its command ends, or an agent in it has finished or gone idle; a prompt, until that agent next has. What cannot go yet is in
`queue`, which a restart keeps. So is what is for a machine that is offline: it goes when the machine is back, and after a day is put in `waiting`
to be tried by hand. `why` is `wait` (until `due`), `turn`, `offline` (with `on`, the machine's name) or `paused`:

```jsonc
"queue": [{ "id":"01J…", "rule":"01J…", "name":"Review it", "says":"…", "title":"…", "at":1798597119, "does":"…",
            "why":"offline", "on":"claude-sandbox", "url":"https://…" }]
```

`auto.run` on one of these does it now, out of turn. `auto.dismiss` drops it. `auto.now` for a machine that is offline is queued for it too. A press on something in `waiting` that has to wait its turn or for its machine answers
`queued` with that same word, and no `pane`. A `wait` is refused on a rule that only notifies about the *standing* triggers of §5, which are what is so now.
Dropping, switching off or changing a rule does the same to what it has queued.

`starters` are rules to begin from: `[{ "label":"Review what I'm asked to", "rule":{…} }]`. Each is a whole rule but for a `node` or `pane` that is empty,
which the person fills in before it can be kept.

A rule's other fields: `"once": true` removes it after it has fired once, `"until": <unix>` removes it then, `"about"` is the key of the one thing it is
for, and `"start"` is `auto` or `tap`. Actions:

```jsonc
{ "act":"notify" }
{ "act":"run", "node":"01J…", "args":["llm-pr-review","{url}"], "cwd":"~/src/klaxon" }   // cwd optional
{ "act":"prompt", "pane":"01J…/n:4", "text":"{url} has new commits. Review what changed." }
```

| Op | Carries | Answers |
|---|---|---|
| `auto.set` | `rule`: the whole rule; no `id` makes one | `id` |
| `auto.drop` | `id` | a built-in one is switched off instead |
| `auto.pause` | `mode`: `on` or `off` | |
| `auto.about` | `key`: a pull request's address, a pane's or machine's id, or `<machine>/docker:<name>` | `about`: `{source, title, fields:{…}, rules:[ids]}` |
| `auto.try` | `rule` | `would`: `[{title, at, does}]`, from what has happened lately. Does nothing |
| `auto.now` | `rule` or `id`, and `key` | does its actions now, about that thing; `pane` if one was started |
| `auto.run` | `id` of something waiting or queued | the same, or `queued` |
| `auto.dismiss` | `id` of something waiting or queued | |

`auto.about`'s `rules` are the ones that name a trigger of that source and whose conditions do not rule the thing out. `source` is `agent`, `machine`,
`container` or `pr`. `auto.list`, `auto.about` and `auto.try` are reads. The rest need a full device: an agent's grant never covers them.

`pane.say {at, text, id}` runs on the machine the pane is on and answers `{"state":"submitted" | "queued" | "unconfirmed"}`, or a refusal
with the reason.

### Notifications

Payload version 7 adds `kind: "rule"`. Its `tag` is its own, `kampr.rule.<hash>`, so two pull requests are two notifications and news about the same
one replaces the last. It adds `"url"` (https only, opened in the browser), `"screen"` (`automations` or `pulls`) and
`"act": {"id":"01J…", "choices":[{"key":"run","label":"Run"},{"key":"dismiss","label":"Not now"}]}`. A press is
`POST /api/act {id, key}`, full devices only, `409` when it is no longer waiting. `count: 0` with that tag takes it down.
A tap goes to `pane`, else `url`, else `screen`.

## 5. Notifications are rules

| Built-in rule | On |
|---|---|
| An agent needs you | `agent.blocked` |
| An agent asks permission | `agent.asks` |
| An agent finished | `agent.done` |
| A container can't come back | `container.adoption` |
| Pull requests that need you | `pr.asked`, `pr.dismissed`, `pr.replied` where `marked` is yes |

The agent and container ones are *standing*: what a phone shows is the set of them now, and one answered at the desk leaves the shade (docs/16). So `notify` on one decides **who is in the
set**, and docs/16's machinery is unchanged behind it. On anything else `notify` sends a `rule` notification.
Device mutes still apply after rules. A rule can stop an approval being *told*, never answer one: with the built-in rule off the agent still waits, and its card is still in the app.

## 6. Pull requests with nobody watching

Every minute the hub asks each chosen machine whether GitHub's notifications feed has moved (`prs.news`). An unchanged feed is a `304`, which GitHub does not count
against the limit. The full read of docs/37 follows only a change, or ten minutes without one, since failing checks are not in the feed. Nothing is polled unless an enabled rule
listens to a `pr.` trigger and there is a device to tell or a command to run.

What is already there when an account is first read is remembered and not fired, and nothing older than three days ever is.

## 7. Safety

- **Somebody else's text.** `{field}` in `args` is filled in as one argument and never reaches a shell. In a prompt or an argument only fields that cannot carry prose may be
  used: `url`, `repo`, `org`, `number`, `branch`, `author`, `who`, `login`, `machine`, `pane`, `container`, `name`, `exit`, `cwd`. A title is not one.
  A value that begins with `-` is refused, so a branch cannot be an option.
- **Once.** The key is written down before anything starts. A restart does not repeat it. What did not start waits in the list to be tried again, and an outcome nobody could learn is `unknown` and is not.
- **No loops.** What a rule started does not start another, unless that rule has a condition on `rule`.
- **Bounds.** A rule runs or prompts `most` times a day, 20 unless it says, and one switch stops every rule but the built-in ones.
- **On the record.** Each action is in the audit log under the rule's name.
- **A prompt is only typed into a box that is free**: an agent there, no question up and nothing half-written, looked at as the write's turn comes. A working agent with an empty box
  queues it. A pane herdr runs has no box Kampr can read, so there it must also be idle, and the answer is `unconfirmed`.
