# Copying: from a pane to this device, and from a pane by a tap

## 1. A program that copies

A `/copy` in Claude, a yank in vim, anything that writes `OSC 52`, runs on the pane's machine. The
device looking at the pane is somewhere else, and that is the clipboard that was meant.

```jsonc
node -> client  { "t": "clipboard", "pane": "01J/w1:p1", "text": "the whole answer\n", "bytes": 17 }
```

**Who takes it.** One device: of those watching the pane, the one that last did something there
(opened it, typed, pasted, answered). A pane nobody is looking at copies to nobody, so a program in
the background cannot replace what is on a clipboard. A client also drops one that arrives while its
page is hidden. An agent's device never counts. A hub is one watcher to the node that owns the pane
and settles between its own clients by the same rule.

**What passes.**

- Only a write to the clipboard (`c`, `s` or no selection named). The primary selection is what a
  program makes of every mouse drag.
- A read (`?`) is never answered: nothing in a pane learns what is on a device's clipboard.
- Text up to 1 MiB. Over that, `text` is left out and the client says how large it was.
- Only what is written from now on. A log replayed after a restart copies nothing again.

**Where it is read.**

| Pane | Route |
|---|---|
| A Kampr session | `OSC 52` off the session's own output, any program |
| Claude in a herdr pane | herdr keeps `OSC 52` for its own client (#453, #730). Claude also writes the text to a file and names the file in its transcript (#731), so while somebody watches the pane the node follows the transcript and reads that file. The count Claude gives has to match, because the file is one per user and another Claude may have replaced it |
| Anything else in a herdr pane | Not possible until herdr passes it on |

**What each client does.**

| Client | |
|---|---|
| Android, desktop | written at once, "Copied from devbox" for a moment |
| Web | the same where the browser allows it. One that wants a press first, or a page over plain http, is offered as "devbox copied 1.2 KB" with **Copy** beside it for 20 s |
| Terminal | `OSC 52` to the terminal it runs in, "copied from devbox" in the notice line |

Off per device: Appearance → Clipboard in the app, `clipboard = false` in `tui.toml`.

## 2. Taking a token by a press

A press on a line takes the useful thing under it: an address with its port, a path with its line, a
bare filename, a hash, a branch, an id, an image and its tag, a `key=value`'s value, a quoted name.
Steps narrower and wider stand either side of it (`192.168.1.6` in `192.168.1.6/24`; the quoted
string, the command after a prompt, the whole line), and a token wrapped over several rows is one token.

`Tokens.kt` and `crates/kampr-tui/src/token.rs` are the same rules in two languages.
`crates/kampr-tui/tests/fixtures/tokens.txt` is real output with what each press takes, and both are
tested against it: add the line that went wrong there first.

| Press | Takes |
|---|---|
| Tap | offers Copy with `−` and `+` for the steps, and Open where there is something to open. Text that can only be copied never takes the tap: the keyboard still comes up and a program that takes clicks still gets one. A word of a sentence and a key to press (`shift+tab`) are not offered, and nothing copy-only is at an agent's reply box or below it, where a tap is to type |
| Long press | selects the token, with `−`, `+` and handles. The token stays whole until the finger leaves it |
| Double click, app or terminal client | selects and copies the token; each further click takes one step more |
| Tap in a conversation | copies a name in backticks, or an address, hash or id in the text. A path or a link opens, as before |

A handle's 44 dp box is outside the selection, follows the finger by how far it moved, and scrolls the pane when
held past its edge.
