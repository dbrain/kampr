# Notifications

Phase 8. What a Kampr node sends, what a client may receive, and — where it cannot — what would
change that.

Every number here was measured on 2026-08-20 against **herdr 0.8.2, protocol 20**, in throwaway
named sessions torn down afterwards. Claims without a measurement behind them say so.

## Four kinds, four slots

**What is in the `blocked`, `done`, `adoption` and `approval` sets is decided by rules** (docs/38), whose built-in ones put them all there. A
fifth kind, `rule` (payload v7), is what a rule says about anything else: no set, a tag of its own for each thing, and buttons that post to `/api/act`. It is not kept for a
desktop that connects later.

A node sends four kinds of notification, and they are deliberately **not** one.

| Kind | The event | Tag / Android channel | Interrupts | The body says |
|---|---|---|---|---|
| `blocked` | An agent is waiting on a person | `kampr.blocked`, `IMPORTANCE_HIGH` | Yes — heads-up | The question |
| `done` | An agent finished while nobody was looking | `kampr.done`, `IMPORTANCE_DEFAULT` | A sound, no heads-up | Where it ran |
| `adoption` | A container a host adopted cannot come back ([docs/19](./19-docker.md)) | `kampr.adoption`, `IMPORTANCE_DEFAULT` | A sound, no heads-up | Why, in a sentence |
| `approval` | An agent grant is waiting on the operator ([docs/28](./28-mcp.md)) | `kampr.approval`, `IMPORTANCE_DEFAULT` | A sound for the first ask, none for the asks after it while it is still showing; Allow and Deny | What the agent wants to run or type, and which agent session asked |

**Why not one notification for both.** One tag is one slot: whatever arrives last under it is the
only thing on the screen. An agent finishing while another is asking a question is the ordinary
case, so a shared tag would take a live question off the phone — the "silently unsays the rest"
failure below, arriving from a new direction. They also differ in what they are worth interrupting
for, and an Android channel's importance is fixed per channel: sharing one means either a question
that does not buzz or a finish that does. Two slots also let somebody silence finishes at the OS
level without silencing questions.

Everything else is the same machinery run twice: the same set-not-edge payload, the same 900 ms
collection window, the same per-target split, the same falling edge. `kampr_push::Kind` carries
which, and `watch_herd` makes one pass over the herd keeping **two baselines** — so a change one
kind could not queue never advances the other's, and a rebuild that moved one set never wakes
devices about the other.

### What `done` is, and what takes it down

`done` is herdr's own state for a pane that finished `working`→`idle` **while unfocused** (#357) —
the operator's unread flag. Kampr reads it and never creates it; every read leaves it standing and
only focus destroys it (#357, #396), which is the operator's press and never Kampr's (rule 3).

It therefore comes down two ways, and they end in the same place:

- **Focused at the desk.** herdr's `done` collapses, the pane leaves the herd's done set, and the
  node sends the falling edge — the `count: 0` payload that takes the notification down.
- **Read on any Kampr client.** A pane on the screen is read: open full screen or in a mosaic
  cell in the app (on a phone, only the mosaic cell showing), or anywhere in the TUI's visible tab.
  The client sends `done.read` with the `updated_at` that client saw. herdr's marker is left alone — clearing it
  would take a focus op — and the node keeps the read in its own ledger (`crates/kampr-node/src/reads.rs`,
  `<state>/reads.json`) and publishes the pane as `idle` from then on. To the push watcher that is
  the same falling edge as a focus at the desk, so the phone is sent the resync that takes the
  pane off it; to every other client it is a pane with nothing to read.

The read is keyed by `updated_at`, so the next finish is unread again. It is overlaid **after**
`Stamps` on every rebuild: a pane no transcript stamps arrives with no `updated_at`, and a read
matched against none is matched by id alone, so overlaid first it would stay read through every
later finish. It is bounded by recency (256) rather than pruned against the herd, because a herd
rebuilt while herdr is unreachable has no panes and forgetting every read then would buzz the
phone about all of them when it came back.

The ledger lives on the node the client is talking to, which is the hub for every client that goes
through one — and the hub is what sends the pushes, over a herd that includes every peer's panes.
A client connected straight to a peer tells that peer, and the peer's herd reaches the hub with
the pane already `idle`, so the hub's pushes clear too. The other direction does not hold: a read
told to the hub stays on the hub, and a client connected straight to the peer still sees `done`.

The client still keeps its own copy in `SeenDone`. It is what a node too old for the verb gets,
and it is how a read made offline reaches the node: a pane this device has read that the herd
still calls `done` is told again, once per connection. `AppState.reconcileNotifications` takes its
own notification down from `Herd.unreadDone` without waiting for the round trip.

**A batch is newest first, and titled by its newest** — `Fix the push names and 2 others
finished` — because the collapsed notification is its title, and "6 agents finished" is a title
nobody opens. Each agent is named by its session title where it has one, then gets one line of the
body: name, then where it ran.

**The body is where it ran, and that is a deliberate ceiling.** The honest analogue of the
question would be the agent's closing message, and resolving that means locating and parsing the
transcript — 1.99 s on a 30.7 MB one (#409) — inside a 900 ms window, for every pane that finished
at once. The working directory is already in the herd model, tells three simultaneous agents apart
and is not a guess.

### The compatibility gate

An installed client older than payload **v3** has one notification slot and posts whatever arrives
into it, whatever tag it carries. Sending it a `done` would overwrite a live question, which is the
one degradation this feature may not cause — and old APKs are on real phones.

So a subscription records the payload version its client declared (`v` on
`POST /api/push/subscribe`, `push_subscriptions.payload_version`, defaulting to
`ASSUMED_PAYLOAD_VERSION` = 2 for every row written before the column existed), and
`Store::push_targets` takes the version a kind needs. `Kind::Done` needs 3; `Kind::Adoption` needs
4, because an Android build before it reads a kind it does not know as the blocked one;
`Kind::Approval` needs 5, for the same reason and for its buttons, and goes to `full` devices only;
`Kind::Blocked` needs nothing, because every client that ever subscribed was built for it. **An old
client is never sent a `done` or an `adoption` at all**, rather than sent one it renders wrongly.

**v6 added `answer`, and no kind asks for it.** It is a field an older client does not read, and one
that ignores it does what it always did: the tap, and an approval's Allow and Deny, open the app.

### `adoption`, the one that is not about an agent

The third set is every container entry in the herd carrying `adopt_error`, keyed
`<host node>/docker:<name>`, so the hub tells its devices about a peer's container too. It rides the
same machinery: a container entering the set buzzes once, a retry failing again with another
sentence is no change, and recovering sends the quiet resync that takes it down (`Adoptions
recovered` at `count: 0`). Its payload has no `pane`, so a tap opens the herd, where the container's
row carries an `adoption failing` badge and its sheet the sentence. A client takes it down itself
when the herd has no failing adoption left, as it does the other two. Muting is per key like a
pane's, so the only rule that reaches it today is muting everything.

The number is clamped rather than trusted: it is a claim a device makes about itself, and the only
thing it may do is *withhold* a kind.

**A client re-announces itself on connect.** A browser or phone that subscribed under an older
build has an older number on file, and nothing on screen would say why the new kind never arrives —
the #233 shape. `AppState.announcePush` re-POSTs the subscription this device already holds every
time it connects; the node upserts on the endpoint, so it is idempotent, and a device with no
subscription says nothing. `PushPlatform.enrolment()` reads the existing subscription without
prompting for anything (it replaced `currentEndpoint()`, which had no callers).

## The event this rests on

`pane.agent_status_changed` is the only signal that says an agent needs you. It was not
subscribed, and the reason was real: **herdr rejects a subscription to it without a `pane_id`, and
one invalid entry rejects the whole `events.subscribe` call** (probe #54). A node has many panes,
so one subscription for the session is not available; the list has to name every pane.

It now does. `kampr-core` subscribes to the session-wide topology kinds **plus one status entry
per agent pane**, and rebuilds the list whenever the agent-pane set moves. Three rules make that
safe:

- **Events poke the poll; they never replace it.** Every event ends in the same `session.snapshot`
  refresh the 3-second timer would have done, so a missed event costs one interval and never
  correctness. That is what makes a subscription safe to lose and safe to rebuild.
- **A resubscribe is debounced.** A workspace opening ten agent panes moves the set ten times.
  `resubscribe_min` (500 ms) collapses that into one socket and one subscribe.
- **A stale pane id is fatal, and expected.** A pane that closed between the snapshot and the
  subscribe answers `pane_not_found` and takes the whole call with it (probe #107) — the same
  all-or-nothing rule as a missing `pane_id`, at a different stage. It is a race, not a fault: the
  next pass re-derives the set from a fresh snapshot. An *existing* subscription survives its pane
  closing (probe #107), so only the initial call is exposed.

**Measured, against a real `claude` driven to a real permission prompt:** the event beat the
3-second poll by **1.38 s / 2.21 s / 2.58 s / 2.67 s / 2.84 s** over five runs — mean **2.33 s**.
That is the interval the whole triage story used to spend waiting.

## Server

| Piece | Where |
|---|---|
| VAPID keypair | `crates/kampr-push/src/vapid.rs`, generated at `kampr init`, `<state>/vapid.pem` at 0600 |
| Subscriptions and rules | `crates/kampr-auth/src/push.rs`, in the device database |
| Notification shape and batching | `crates/kampr-push/src/{note,batch}.rs` |
| Delivery | `crates/kampr-push/src/send.rs` — `web-push` builds and encrypts, `reqwest` posts |
| The pane watcher, both kinds | `crates/kampr-node/src/push.rs` |

**The subscription store is the device store**, deliberately. A push subscription is a standing
invitation to wake a phone and is exactly as sensitive as the bearer token beside it, so revoking
a device has to end it. `Store::push_targets` is a join against live devices — revocation is a
`WHERE` clause, not a cleanup job somebody has to remember to run.

**Rotating the VAPID key invalidates every subscription already issued**, because a browser stores
the public half inside the subscription it hands back. So it is written once, at `kampr init`, and
loaded thereafter — including on a Tier 0 node, which cannot use it yet but will if it ever climbs
the ladder.

**The question is in the body.** The node already extracts it for the `pending` message (off the
screen, because Claude publishes nothing about a pending request until after it is answered —
probe #42), so a notification that only named the agent would be withholding what it has. Collie's
own architecture doc calls this its known gap. It earns its keep most on Android, where the OS may
hold the app long enough that a tap arrives before the tunnel is up: the body is all there is
until then.

**Simultaneous blocks are one notification.** A 900 ms collection window opens at the first change;
everything that lands inside it goes into one payload, split per subscription so a device that
muted one of three agents sees the other two rather than the whole batch or nothing. Three
notifications racing at a phone is how the feature gets turned off.

## The payload is the set, not the edge

One tag per kind, one notification id per kind: whatever arrives last **of that kind** is the only
thing on the screen for it. So a payload that names less than everything of its kind **silently
unsays the rest** — and for as long as the node sent only rising edges, it did, twice:

- A second agent blocking replaced the first one's notification and took it off the phone.
- A prompt answered anywhere else — at the desk, in the TUI, on another phone — sat there until
  somebody tapped it, because a falling edge was not an event anybody sent.

`kampr_push::Change` carries the whole outstanding set, plus `fresh` and `cleared` — which decide
only *whether it buzzes* and *who has to be told*. `watch_herd` emits on both edges and skips a
herd rebuild that did not move the set, which is also what keeps the per-pane `pending` read off
the three-second poll.

| The device's set | What it gets | Urgency |
|---|---|---|
| Gained a pane | The whole set, alerting | `high` |
| Shrank, still non-empty | The whole set, `alert: false` | `normal` |
| Emptied | `count: 0` — the payload that takes the prompt down | `normal` |
| Did not move | Nothing. A wake-up that repeats the screen buys nothing | — |

**A resync corrects a prompt; it never conjures one.** Both clients check whether one is showing
first: somebody who swiped the notification away has already dealt with it, and posting a quieter
copy of what they dismissed is the app arguing with them.

**The clear degrades rather than breaking.** It was version 3 and additive: a client that
predates it reads `title` and `body` and shows the clear as an ordinary notification, which under
the same tag *replaces* the stale prompt instead of leaving it. The degradation is a notification
to dismiss, never a prompt that lies. Old Android APKs are the reason this matters — they are on
real phones and they only ever read three fields.

**The service worker shows the clear before closing it.** A browser is entitled to post its own
"this site has been updated in the background" when a push displays nothing, and that notice is
worse than the one it replaces because nobody here wrote it. Showing under the same tag replaces
whatever is there, so the close that follows removes one entry rather than two. *Which* browsers
do this, and after how many silent pushes, is **not measured on this rig** — the mitigation is
unconditional precisely because the answer is unknown.

**And the client takes its own prompt down.** A notification is a summary of the moment it was
sent; a running client sees the herd first-hand and is fresher than any push. `AppState` reconciles
on every herd update, guarded on `known` — an unloaded herd has no blocked panes either, and
reconciling against it would take down the very notification whose tap opened the app. It only ever
*removes*: rewriting a shrunken summary would mean reproducing the node's title and body shaping in
every client, and the resync push already does that from the one place that holds the questions.

## Answering from the notification

A `blocked` or `approval` payload about **one** agent may carry

```jsonc
"answer": { "id": "toolu_01…", "options": [ { "key": "1", "label": "Allow" }, { "key": "3", "label": "Deny" } ] }
```

and a client that knows the field answers there, without opening the app. An option with
`"text": true` takes typed words.

**Only a question the agent put to the node itself.** `crates/kampr-node/src/asking.rs` builds it
from a hook, muffit or a headless Claude, and publishes it on the pane as `ask`, which is how a hub
says a peer's question whole. A question read off a screen or a transcript never has one: those
words are the node's reading of a drawing, and a press on a wrong reading answers something nobody
asked. They open the app, as before.

**The body is the whole question, or there is nothing to press.** What each source says, and what it
offers, is one table in `asking/tests.rs`:

| Question | Body | In place |
|---|---|---|
| A tool's permission | `Bash: rm -rf build`, then the model's description on its own line | Allow, Deny |
| A question with one answer | `Fruit: Which fruit?` | Its answers, and typed words where it takes them |
| Several answers, or several questions in one request | The first question | — |
| A plan, a form, an agent asking for a grant | What it is, and the plan's text | — |
| An approval (docs/28) | What the agent wants to run or type | Allow, Deny |

The command comes first because the description is the model's account of it: a body that read
`List files` over an `rm` is the failure this order exists to prevent. "Always allow" is never
offered. Text over 900 bytes is cut and loses its answers. An `Allow` on a tool that edits a file
names the file and not the change, which is what the card in the app says too.

**A press names the question.** `POST /api/answer {pane, id, key, text?}` and
`POST /api/approve {id, decision}` take the device's own token (and the gate header), refuse any
device but a `full` one, and are audited with `"notification": true`. The id has to be the question
standing now, so a notification left on a phone from an hour ago is answered with `409` and "that
question has already been answered", never applied to the next one. A hub relays the press as the
`pane.answer` manage op, which an agent's grant may not use. **A press that was not taken says so**
in a notification of its own, `Not answered: …`, beside whatever is asked by then.

A pane that asks a second question without leaving `blocked` buzzes again, because the baseline is
the pane and its question. A question learnt a moment after the pane blocked updates the
notification quietly.

| Client | In place | Words |
|---|---|---|
| Android | Up to three actions. Android 12 and later asks for the unlock first; before that the app refuses while the phone is locked | `RemoteInput` |
| Web | As many buttons as the browser draws (`Notification.maxActions`) | No browser offers it: the body opens the app |
| Linux desktop | Every answer the server draws | Where the server has `inline-reply` (KDE) |
| macOS, Windows desktop | None: the tray balloon has no buttons | — |

A batch of several agents carries no `answer`: it opens the list.

## The desktop app raises its own

There is no push service to wake a desktop app, and it holds a socket anyway. A client whose
`hello` has `caps.notices` sends `{"t":"notices.watch"}` and gets each payload above as
`{"t":"notice","note":{…}}`: first all four sets as they stand, none alerting, then each change.
They follow the device's own mutes and snoozes, and work with push off or on a Tier 0 origin, since
nothing leaves the socket. `notices.unwatch` stops them. `crates/kampr-node/src/push/desks.rs`.

`LiveNotices` decides what is worth showing. What stood before the app opened is not news; what
arrived while the socket was away is, once it is back. A pane on screen in a focused window is not
told of. On Linux it is `org.freedesktop.Notifications` over the session bus (`BusShade`); on macOS
and Windows it is the tray icon's balloon (`TrayShade`), whose click opens what the newest was about
and which cannot be taken down. Both switches are on the Notifications screen: notifying is on by
default, and staying in the tray once the window is closed is off. With it off, closing the window
ends the notifications too.

## Tiers — what is possible where

Web Push needs a **secure context**, and plain HTTP on a LAN IP is not one (findings §3.7). This
is not a Kampr limitation and no amount of client code routes around it.

| Tier | Origin | `security.push` | `caps.push` | What the client shows |
|---|---|---|---|---|
| 0 | `http://192.168.1.24:8790` | `false` | `false` | Nothing. `unlocks` says a hostname and a certificate would add it |
| 0 (loopback) | `http://127.0.0.1:8790` | `true` | `true` | Everything — a loopback IP **is** a secure context, which is why this is testable with no domain |
| 1–3 | `https://kampr.home.example.com` | `true` | `true` | Everything |

`security.push` says whether the *origin* allows it. `caps.push` says whether this *node* can
actually do it — secure context **and** a VAPID key **and** `push.enabled`. A client hides the
control on either.

## Client

- **Service worker** at `/sw.js`, scope `/`. Five jobs and no others: show the push, open the
  right pane on a tap, answer the question on a press of its button, warm a small cache on the way
  to them, and serve those two warm URLs back to the page. It deliberately does **not** proxy the app's own fetches — the wasm bundle is
  served immutable and the browser already caches it.
- **The token reaches the worker over `postMessage` and is kept in IndexedDB.** A service worker
  cannot read `localStorage` and outlives every page. A cookie would have taken fewer lines and
  added a CSRF surface to a node that has none.
- **Warm resume**: on push the worker fetches `/api/node` and `/api/warm?pane=…` — the herd plus
  that pane's outstanding question, a few kilobytes — so the tap opens onto data. It is not the
  grid: reproducing the wire's per-connection style interning outside a live socket would be a
  second encoder, and the socket delivers the real one within a second of the tap.
- **Deep link**: one pane opens that pane in its conversation view — the view a question can be
  answered from without leasing a terminal, and the view a finished agent's work is read in. A
  batch opens the triage list, because picking one of three for the user is picking wrong two
  times in three. On Android the `PendingIntent` request code is the notification id, or two
  intents differing only in their extras would be the same intent to the system and the second
  notification would deep-link to the first one's pane.
- **Triage list**: `KamprStore.triage()` — blocked panes, newest first, above the herd on every
  breakpoint. `KamprStore.blocked()` had no callers until now.
- **iOS**: Web Push works **only** for a Home Screen web app. A Safari tab can neither subscribe
  nor be told why by the push API, so `PushCapability.NeedsHomeScreen` is detected from
  `navigator.standalone` and the screen prompts for Add to Home Screen rather than offering a
  button that fails inside the permission call. `index.html` carries the `apple-mobile-web-app-*`
  meta tags, without which Add to Home Screen produces a bookmark that can never be notified.

`sw.js`, `index.html` and `manifest.webmanifest` are served `no-store`. Everything else in the
bundle is content-hashed and immutable — but an immutable service worker is one that never
updates, and the browser would keep running it against a new node forever.

## Android, natively — UnifiedPush

**Decision: UnifiedPush, not FCM.** One sentence: a Kampr node is already a server the user runs,
and UnifiedPush 3.0 carries the same RFC 8291 encryption and VAPID that the browser does — so the
node's sender is *unchanged*, there is no Google project, no `google-services.json`, and no
per-app secret in the node's config, which is the whole point for the people who self-host a
terminal bridge.

**The server half is done and needs nothing further.** A distributor's endpoint is a Web Push
endpoint: `POST /api/push/subscribe` with `kind: "unifiedpush"` stores it, and `kampr-push` sends
to it byte for byte identically. `kind` is a label for the device list, never a branch.

**The client half needs infrastructure the user installs**, which is why it is documented rather
than assumed:

1. Install a UnifiedPush distributor on the phone — [ntfy](https://ntfy.sh) is the usual choice
   and can point at a self-hosted ntfy server, or Sunup for a pure-FOSS one.
2. In the Kampr Android app, register with the distributor (`org.unifiedpush.android:connector`,
   `UnifiedPush.register(context, instance)`).
3. On `onNewEndpoint`, POST the endpoint and the connector's own P-256/auth keys to
   `/api/push/subscribe` with `kind: "unifiedpush"` — the same body the browser sends.
4. On `onMessage`, the payload is the same JSON `kampr-push` produces, already decrypted by the
   connector. Read `kind` to pick the slot (absent means `blocked`: a node that sends no kind only
   ever sent one), render it, and open `pane` on a tap — or, on `count: 0`, cancel that kind's
   notification instead of rendering anything.

Until a distributor is installed there is nothing to register with, and the app says so rather
than failing quietly. `createPushPlatform()` on Android returns `NoPush` today.

`PushCapability.Unsupported` is also what the desktop JVM build reports, on the grounds that a
desktop Kampr is already on the screen the herd is running on.

## `notification.show` — the reverse direction

Probe #50: the node can raise a toast on the **desktop**. One place it is not noise:

- **A pairing confirmation.** When a device redeems a code, the operator watching the console sees
  it happen on the same screen the code was printed on. A pairing nobody expected is exactly the
  one worth noticing, and this is the only channel that reaches a person who is not holding the
  phone.

There was a second: a **"Tell the desk"** button on a pane header, which announced that a remote
device was about to type into a terminal somebody might be sitting at. It is gone. On a node run
as a service — a headless herdr, which is what the plugin and the systemd unit both produce — it
could only ever answer `no_foreground_client`, so the button's every outcome was "No desk". And
the job it was invented for is now done passively and better by **watcher presence**, which shows
that another client has the pane open without anyone pressing anything. The `notify` client
message and its `notified` reply went with it.

Three rules, in `crates/kampr-node/src/toast.rs`:

- **Always attributed.** The node prefixes what raised it. An unattributed toast on an operator's
  desktop is a phishing surface.
- **Rate limited** (5 s). Anything that can put arbitrary text on someone's screen as fast as it
  likes is a denial of service against the person.
- **Control characters are stripped, not escaped.** The text is rendered by a TUI.

**It is answered honestly.** `notification.show` returns `{shown, reason}`, and on a herdr with no
attached client it returns `shown: false, reason: "no_foreground_client"` (probe #77).

## What is not proved

- **Answering from a real phone, browser or desktop.** The routes and the ids are tested against a
  real node, the worker in Node, and the Linux shade over a private bus with a stand-in server. No
  Android device has pressed an action, no KDE or GNOME desktop has drawn one, and the tray balloon
  has never run on macOS or Windows.
- **Whether a browser lets a notification's button be pressed on a locked phone.** The worker cannot
  ask, so docs/08 assumes it does.

- **A real phone.** Everything here was measured on a desktop browser against a loopback origin.
  The Android emulator has no distributor, and no physical device was available.
- **iOS.** The Home Screen detection and the A2HS prompt are written against the documented
  behaviour and have not been run on an iPhone. Nothing else in this repo can be, either.
- **A public push endpoint under load.** One subscription, one node, one LAN.
- **What a browser does with a push that displays nothing.** The `quench` idiom in `sw.js` is
  written so the answer does not matter; the answer itself is unmeasured.
- **The Android resync and clear on a real device.** `AgentNotificationTest` asserts every path
  against a real `NotificationManager` — including that a finished agent does not displace a
  question, and that the two channels carry different importances — but instrumented tests need a
  device and none was available, the same gap as everything else in this section.
- **A `done` notification arriving on any real client.** The chain is proved at both ends — a real
  herdr driven to `done` reaches the node's herd model (`live.rs`), and that model produces a
  `done` change and a delivered push (`push.rs`, against a real HTTP push service) — but no
  browser or phone has shown one.
