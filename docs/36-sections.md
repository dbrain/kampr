# 36. Sections, the notification slot and one header a pane

What the redesign of 0.1.199 is, on both clients. The boards are the operator's "Sections" canvas page.

## 1. What must not change
The conversation pane's text, spacing, folding, scroll-back headers and copying. Copy may be added where a block has none.
Every control the old layout had is reachable in the new one.

## 2. The list
Two views of the same sessions, the last one used remembered per device: **Sessions** and **Machines**.
The app has a third, **PRs**, which lists no sessions (docs/37 §5).
No row is ever placed by its status, in either view, on either client.
Order is creation, oldest first, then id.

**Sessions** has three sections, worked out from visits (section 3). `L` is the newest visit to anything.
1. **Regulars**: every session visited within 4 h before L, and the most recently visited others within 12 h until there are 8.
2. **Moved since you looked**: not a regular, and either not idle, or it changed after its own last visit and no more
   than 12 h before L. In the order it entered, which the device holds; creation order when it has nothing held. One that is read leaves only once another session is opened.
3. **Gone quiet**: the rest, folded with a count. Only an idle session can be here.

`crates/kampr-tui/tests/fixtures/sections.json` is the rule as cases, and both clients' tests read that one file.
With no visits at all, L is the newest change.
Membership is worked out on opening the app, on coming back to it and on opening a session, never by a timer.
Every hour here is an hour in use. A **rest** is more than 4 h between one visit and the next, and time inside one does
not count: `used(t) = t - sum(max(0, min(t, to) - from))` over the rests, and L and both windows are measured in it.
So a night away, and the first session opened after it, move nothing. Whether a session changed after its own visit is
compared in plain time.

**Machines** is the machine tree with the joined terminals / containers / background / + / … control, creation order,
and a machine's quiet sessions folded.

Marks: blocked a red dash, working a half amber dot, finished a green dot. Idle: a solid dot inside the 4 h, a ring
inside the 12 h, a speck after. Each has its words for a reader.

## 3. Visits
Kept by the hub beside machine tags, so every device agrees. Cap `herd.visits` in `hello`.
- Client to hub: `{ "t": "manage", "op": "herd.visit", "at": "<pane id>" }`, on opening a session, on focusing one on the
  wall, on leaving either, and on putting the app away with one open. So what changed while somebody watched is read.
- Hub to client: `{ "t": "visits", "at": { "<pane id>": <unix seconds> } }` after the herd on connect (all of them) and on
  each change (only what changed; a client merges). The hub stamps the time.
- The same frame carries `"rests": [[from, to], …]`, the whole list, oldest first, on connect and when it grows. The hub
  adds one as a visit ends it and keeps the newest 60. A device keeping its own visits works its own out the same way.
- A device that may not write, and an agent, record nothing. It is not audited. A pane that left the herd is forgotten. A hub without the cap leaves the device to keep its own.
`PaneEntry.created_unix`: additive, from whatever the provider knows, else when the node first saw it, kept across restarts.
Not a pane write: nothing here claims, focuses or resizes (ADR 0015).

## 4. What happened
Each node writes an agent's entry as its work stops, a stretch per ask, and keeps them over a restart. `away.digest`
merges the stretches after `since`, so any window is answered without opening a transcript. The clients keep the last
answer on the device, draw it at once and replace it in place when the new one lands.

## 5. The slot
One line of fixed height at the foot of the list: the newest change and a count of the rest. It opens the What happened
page in the pane area (whole screen on a phone), which leads with questions and approvals and their answers.
Replaces AwayNotice, TriageList, BlockedNotice and the TUI's offer line. Nothing else may push the list.

## 6. A pane has one header
One title line: mark, name, place, then what fits of tabs, ports, zoom, usage and warnings, the rest under …, then the
joined controls. No tab strip, no wall bar, 1 dp between panes, the focused one marked by its top edge. On the TUI the
name is on the shared border.

## 7. The rest of the UI
Settings, Fleet, Devices, Agents, Notifications, New session, search, container and pane menus, the rail and the TUI's
popups get the same surfaces and joined controls. The settings icon becomes a cog: it was drawn as a sun.

## 8. Going back
Revert the commits and release a higher version, but keep `crates/kampr-auth/migrations/0013_visits.sql`: a build without
it refuses a database that has run it, so a hub that has started on this cannot be put back on 0.1.198 or older.
