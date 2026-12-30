# Kampr

Remote access to a [Herdr](https://herdr.dev) agent herd from a phone, a tablet or a browser —
across every machine you own, behind real authentication, without reshaping the session you left
running at your desk.

> **Status: released, and young.** Every
> [release](https://github.com/dbrain/kampr/releases) carries static Linux and macOS binaries for
> both architectures, a checksum-verified installer, and a signed Android APK; `kampr update` takes
> the next one. What is still unproven is unproven for want of hardware rather than for want of a
> test — no passkey has ever been created on a real phone, push has been driven against a real
> browser and a real push service but never against a handset, and the mesh has never crossed a real
> WAN. [`docs/06-audit.md`](docs/06-audit.md) is the standing list. Read it before you expose this
> to anything.

- **A live terminal, not a text mirror.** Kampr streams Herdr's own rendered frames and
  reconstructs the grid exactly — truecolour, cursor, hyperlinks and all.
- **A conversation view for agents.** Claude, Codex and Antigravity transcripts render as real markdown, so a
  table is a table. This is the default view for agent panes. The reply box writes markdown too: return in a
  list or a quote carries it on.
- **Files and diffs from the machine itself.** Browse a machine's files, a repository's changes and its
  commits. A diff shows line numbers, syntax colours and the words that changed, in one column or two;
  each device remembers which.
- **A terminal font per device.** Settings → Appearance picks JetBrains Mono (the default) or Hack; the
  open terminals change under you.
- **A code font per device.** The same screen picks the face code is set in across conversations: the
  theme's own (the default), JetBrains Mono or IBM Plex Mono. Ligatures stay off, so a diff shows
  `=>` and `!=` as they were typed.
- **Looking never reshapes.** Kampr observes and types; watching a pane cannot change it, however
  small the screen. Small screens are handled with zoom, pan and the conversation view, so the desk
  you come back to is the desk you left. There is one deliberate exception, behind a panel and a
  confirmation — a pane that was *born* unusable, which happens when an agent starts a herdr
  headlessly, can be given a real width. It is the only thing that claims a PTY, it hands it back
  immediately, and it refuses to make a pane smaller than 80x24.

---

## TL;DR

Herdr **0.9.0 or newer**, running. (Upgrading an existing install? Herdr moves first and its server
restarts — [why](#updating-past-0173-herdr-moves-first-and-its-server-restarts).) Then, on the
machine it is running on:

```bash
curl -fsSL https://github.com/dbrain/kampr/releases/latest/download/install.sh -o install.sh
sh install.sh                                  # ~/.local/bin/kampr, checksum verified
kampr init --name laptop --bind 0.0.0.0:8790   # config, identity, URL, pairing code, recovery code
kampr service install                          # systemd --user unit, or a launchd agent on macOS
kampr doctor                                   # one ok/warn/fail line per thing that has to be true
```

Open the URL `kampr init` printed, on the phone, and pair with the code it printed beside it. The web
client is compiled into the binary, so a browser is the whole client and there is nothing else to
install — on Android there is a signed APK on the same release if you would rather have an app. Write
the recovery code down on paper; it is shown once.

`--bind 0.0.0.0:8790` is what makes it reachable from the phone. Leave it off and the node is
loopback-only, which is the default because anything that pairs with it can type into every terminal
on that host. It is plain HTTP on your LAN at this point, and the node says so on every screen until
you give it a hostname and a certificate.

That is one machine. Several machines behind one hostname, a certificate, passkeys and notifications
are all below, and all of them are optional.

Two notes on the installer, since it is fetching a binary that will hold your shells. It writes the
script to a file rather than piping into `sh` on purpose — a piped `curl` sends nothing into `sh`
when the URL 404s and the pipeline still exits 0. And it checks the tarball twice where it can: the
`SHA256SUMS` always, and the [cosign](https://docs.sigstore.dev/cosign/system_config/installation/)
signature beside it when a cosign is on the host. The second check is the one that matters — the
checksums come from the same server as the tarball, so they say who *served* it and never who built
it — but cosign ships on no distribution by default, so a host without one is told the signature
went unchecked rather than being stopped. A cosign that is present and *rejects* the signature is
still fatal, and so is a checksum that does not match. `KAMPR_REQUIRE_SIGNATURE=1` refuses to
install without a verified signature, if you would rather have the old behaviour.

---

## Vibe coded

Kampr was written overwhelmingly by an AI agent, in about a week, and the commit log does not hide
it. The phrase usually means generated fast and trusted blindly, so here is what was actually done
instead, all of it in this repository and all of it checkable.

[`docs/03-probe-log.md`](docs/03-probe-log.md) is 267 numbered rows today. Each one is a single claim about
Herdr or about a browser or about Google, the command that produced it, and what came back. Nothing
here is allowed to be reasoned out from another terminal multiplexer or recalled from training; if a
fact is not in that log, the rule is to go and measure it and add a row. The `#123` citations
scattered through the code point into it, and the constants that look arbitrary are mostly one of
those measurements. A fix is not accepted until the test that catches it has been run against the
*old* code and seen to fail, because a test that still passes with the defect restored is a harness
that was never the app. The integration suite drives a real Herdr binary end to end and skips loudly
rather than passing quietly when one is missing. Decisions that closed off other options are written
down in [`docs/adr/`](docs/adr/), each with what would justify revisiting it.

If the real question is whether to give this a shell on your machine, the two documents that answer
it are [`docs/08-threat-model.md`](docs/08-threat-model.md) — which is candid about what each rung
of the ladder does *not* protect against — and the probe log.

---

## The shape: one door, many rooms

There are **two roles, one binary.** Every machine that runs Herdr runs its own `kampr` node
alongside it — a node always serves the Herdr sessions on its own host, and nothing else. What
differs between them is only this: **does anything dial in, or does it dial out?**

- **The hub** — *the server you connect to.* One node, on the machine that is always on. It has the
  hostname, the certificate and the reverse proxy. Your phone talks only ever to this.
- **The peers** — *an instance on each box running Herdr.* Your laptop, the workshop machine, the
  one at your parents' house. Each dials **outbound** to the hub and serves its panes back down
  that connection.

```
  phone / laptop browser
        │  https://kampr.example.com          one hostname, one certificate
        ▼
  Nginx Proxy Manager        ── TLS terminates here
        │  http://127.0.0.1:8790
        ▼
  ┌─────────────────────┐
  │  kampr node "front" │  ← the hub. Serves front's own Herdr panes,
  │  + herdr on front   │    and relays every peer's.
  └─────────┬───────────┘
            │  /mesh — peers dial IN, over the same hostname
      ┌─────┴──────┬──────────────┐
      ▼            ▼              ▼
  kampr+herdr  kampr+herdr   kampr+herdr
   "laptop"     "workshop"     "parents"
   (NAT)        (NAT)          (NAT)
```

Peers dialling out is the whole trick. A laptop on a café network, a box behind CGNAT, a machine on
someone else's LAN — each opens a WebSocket *to* the hub. **You never forward a port to a peer, no
peer needs a certificate or a DNS name, and your proxy has exactly one upstream.** A peer needs only
to be able to make an outbound HTTPS connection, which is the same thing as being able to browse.

If you only have one machine, it is the hub and you are done after step 3 — the mesh is entirely
optional.

---

## Install

### 0. What you need

| | |
|---|---|
| Herdr | **0.9.0 or newer** (protocol 22), running, on every box. A hard floor: below it nothing on the socket reports a pane's column count, so every pane would be streamed at its layout rect, which is not its width (#68, #524) |
| OS | Linux or macOS 11+. **Windows is not supported** — the node reaches Herdr over a Unix socket and supervises itself with systemd or launchd. Use WSL2. |
| To build *from source* | Rust 1.100+ and **JDK 21 exactly** — every module pins `jvmToolchain(21)`, so a newer JDK is not a substitute. Not needed if you install a release. Full list in [`docs/09-toolchain.md`](docs/09-toolchain.md) |

Kampr access is **unrestricted command execution** on the host it runs on. Treat a paired device
the way you would treat an SSH key.

### 1. Install the binary — on every box

```bash
curl -fsSL https://github.com/dbrain/kampr/releases/latest/download/install.sh -o install.sh
sh install.sh
```

`KAMPR_PREFIX` chooses where it lands; the default is `~/.local/bin`. It picks the tarball for this
OS and architecture, checks it against the release's `SHA256SUMS`, and checks that against the
cosign bundle beside it, pinned to this repository's release workflow. It refuses rather than
half-succeeding: a checksum mismatch installs nothing, a release with no `SHA256SUMS` installs
nothing, a release with no signature installs nothing, a signature that does not verify installs
nothing, and a new binary that will not run on the host is put back (#156). A host with no `cosign`
installs and is told the signature was not checked; `KAMPR_REQUIRE_SIGNATURE=1` makes that fatal
too.

Linux binaries are statically linked against musl, so there is no glibc floor and an old Raspberry Pi
is fine. macOS needs 11.0 or newer.

**From source instead.** The node **embeds** the web client, so the bundle is staged before cargo
runs, and the order is the part that is easy to get wrong:

```bash
git clone https://github.com/dbrain/kampr && cd kampr

# Stage the web client into the node's embedded assets.
# `env -u GRADLE_HOME` matters: a system GRADLE_HOME overrides the wrapper and
# builds with the wrong Gradle. The Makefile does the same thing for the same reason.
cd client && env -u GRADLE_HOME ./gradlew :webApp:stageNodeBundle && cd ..

# KAMPR_REQUIRE_BUNDLE=1 fails the build rather than quietly producing a binary
# that serves a placeholder page instead of the client.
KAMPR_REQUIRE_BUNDLE=1 cargo build --release -p kampr-cli

install -Dm755 target/release/kampr ~/.local/bin/kampr
```

### 2. Give every node an identity

Run `init` once per box. On a **peer** (any box that is not the one you connect to):

```bash
kampr init --name laptop     # --name is what you will see in the herd
```

On the **hub** — the box with the hostname — give it its address now:

```bash
kampr init --name front --bind 127.0.0.1:8790 --origin https://kampr.example.com
```

Then, on every box, install the service:

```bash
kampr service install    # systemd --user unit, or a launchd agent on macOS
```

`install` also writes down **which `herdr` it resolved**. A node reaches Herdr two ways — the
socket, for the herd and for input, and a spawned `herdr terminal session observe`, which is the
entire grid stream — and only the socket is pinned by the unit. A `systemd --user` manager's `PATH`
is `/usr/local/bin:/usr/bin:/bin` with no `~/.local/bin` in it, so a node that resolved the binary
through `PATH` served a correct herd, accepted input, and showed a blank grid in every pane, for
ever. So `init` and `service install` both record the absolute path in `config.toml`, a bare
`binary = "herdr"` also looks in the directory kampr itself was installed to — put both binaries in
the same prefix and nothing has to be configured — and `kampr doctor` runs the binary the observer
will run, the way it will run it.

This also enables **linger** for your user, which is what lets a `systemd --user` unit keep running
after you log out and start again at boot. Without it a node simply disappears at the next reboot,
so if `kampr service install` cannot enable it — it needs a privileged bus — it prints the exact
command as *required*, not as a suggestion. `kampr doctor` fails on an installed unit whose user
does not linger, so you will not find out by surprise.

Changing `--bind` or `--origin` later is an ordinary edit — re-run `init` with the new flags and it
rewrites them in place. `--force` resets the tuning sections but keeps your identity, bind, origin,
`trust_proxy` and `[mesh]`, and prints what it keeps and what it resets before writing. Only
`--new-identity` regenerates the node id, and it tells you that doing so stops every enrolled
passkey and every mesh peer pinned to it from working.

`init` writes `~/.config/kampr/config.toml`, generates this node's ed25519 identity, and — because
it is also the first-run pairing step — prints a URL, a QR code, a **pairing code** and a
**recovery code**.

```
Kampr node laptop (01M0GMAMNNCW7P6Y7WFK3WZWMD)
  config      /home/you/.config/kampr/config.toml
  state       /home/you/.local/state/kampr
  herdr       /home/you/.local/bin/herdr — recorded in config.toml, because a service manager's PATH is not your shell's
  identity    fdb5-34de-58b3-129e
  push key    BO81QvDTOqOLDJoR1q3oaxczsUz5BU0dEmARQ0bXCn0dsoyoi3iAAvqoHabwjBt36Ck8clGFmQa4YgcVHvrwyDc

  http://127.0.0.1:8790
  bind        127.0.0.1:8790 — this machine only. A phone on the LAN cannot reach it.
                           `kampr init --bind 0.0.0.0:8790` opens it to the network.

  [a QR code for that URL]

  pairing code   J5XD-V3ZH
  valid for      10 minutes, one device

  tier 0   secure context
  passkeys no   notifications yes   install yes

  RECOVERY CODE   3DXP-LMSQ-KVDP-VZ8Y-RW5E
```

**Write the recovery code down, on paper.** It is shown once and never again — the node keeps only
a slow one-way digest, so nothing and nobody can read it back. If you lose every paired device it is
the only way back in; lose it too and the way in is a shell on that machine, or nothing.

On a **peer** you can ignore the pairing code entirely — you will reach its panes through the hub.
A peer needs no mesh configuration at all: `[mesh] accept` is **off by default**, so nothing can
dial in to a peer, which is exactly what you want on a box that only ever dials out.

### 3. Set up the hub

The two flags you gave the hub in step 2 are the two that are easiest to get wrong, so here is what
they do:

**`--bind 127.0.0.1`** — with a proxy in front, the node must not *also* be reachable directly. If
it is, anyone who can reach it can forge the `X-Forwarded-For` header the rate limiter keys on. If
Nginx Proxy Manager runs in Docker, loopback inside the container is not your host: bind the Docker
bridge address (commonly `172.17.0.1:8790`) and firewall the port to the bridge.

**`--origin`** — the same-origin allowlist is derived from this and never from the request's own
`Host`, because reflecting `Host` would let a DNS-rebinding attacker satisfy the check with their
own header. Get it wrong and every browser WebSocket upgrade is refused with
`cross-origin request refused`. It is **also the WebAuthn RP ID**, and a passkey does not survive a
change of origin — so set it before you enrol one.

Then in `~/.config/kampr/config.toml` on the hub:

```toml
[server]
bind = "127.0.0.1:8790"
origin = "https://kampr.example.com"
# The address the proxy connects from; X-Forwarded-For is believed from nothing else.
# `kampr doctor` names the address the node last saw a proxied request arrive from.
trust_proxy = ["127.0.0.1"]

[mesh]
accept = true    # REQUIRED on the hub. Off by default, and `kampr mesh invite` refuses without it.
```

Start it, and check:

```bash
systemctl --user restart kampr
kampr doctor
```

### 4. Point Nginx Proxy Manager at it

New **Proxy Host**: domain `kampr.example.com`, scheme `http`, forward to `127.0.0.1` port `8790`,
**Websockets Support ON**, Cache Assets **off**. On the **SSL** tab request a Let's Encrypt
certificate and turn **Force SSL** on.

Two things bite people here:

1. **Websockets Support** is what adds the `Upgrade`/`Connection` headers. Without it `/ws` and
   `/mesh` answer with a plain HTTP response, the browser reports a failed WebSocket, and the logs
   show nothing interesting because nothing went wrong at the HTTP layer.
2. **The idle timeout.** NPM defaults `proxy_read_timeout` to 60 seconds. A watched pane that
   produces no output for a minute — which is most panes, most of the time — has its socket cut,
   and you see a reconnect flicker. Fix it in **Advanced → Custom Nginx Configuration** with a
   `location /ws` and a `location /mesh` block raising `proxy_read_timeout`/`proxy_send_timeout` to
   `3600s`.

   **A custom `location` block replaces NPM's own headers rather than adding to them, so it must
   re-set `X-Forwarded-For` itself:**

   ```nginx
   proxy_set_header X-Forwarded-For $remote_addr;    # NOT $proxy_add_x_forwarded_for
   proxy_set_header X-Forwarded-Proto $scheme;
   ```

   Omit that line and a forged `X-Forwarded-For` from any client on the internet reaches the node
   verbatim, handing the attacker a fresh rate-limit bucket per request on the two endpoints that
   carry your terminal. `$remote_addr` **replaces** the header where `$proxy_add_x_forwarded_for`
   would append to it, and replacing is what makes it un-forgeable. Note also that a custom
   `location` bypasses NPM's Block-Common-Exploits include and any access list you set on the Proxy
   Host, for exactly those two endpoints. The full block is in
   [`docs/15-mesh-deployment.md`](docs/15-mesh-deployment.md).

### 5. Join the peers to the hub

On the **hub**:

```console
$ kampr mesh invite
Join code for a node, valid 10 minutes, one node:

  kampr mesh join --hub https://kampr.example.com --code B7RE-2WDN \
      --fingerprint fdb5-34de-58b3-129e
```

Run exactly that line on the peer. The code is single-use and short-lived; the ed25519 key is the
credential from then on, so the peer reconnects unattended forever after. `--fingerprint` is checked
**before** the peer signs anything, which is what turns a first connection from trust-on-first-use
into a confirmed one.

Check from the hub with `kampr mesh list`, and cut one off with `kampr mesh revoke laptop` — which
drops the live link within seconds rather than waiting for the next handshake.

A machine you can ssh to needs no service of its own: with kampr installed there,
`kampr ssh add user@host` on the hub runs it over your ssh
([docs/15](docs/15-mesh-deployment.md#a-machine-reached-over-ssh)).

### 6. Pair your phone

Open the hub's URL, and pair with a code from `kampr setup` (interactive) or `kampr pair`. Use
`kampr pair --readonly` for a device that should watch but never type.

```console
$ kampr setup
  1  pair a device            2  pair a read-only device
  3  list devices             4  revoke a device
  5  install the service      6  refresh
  7  new recovery code
```

Once the hub has a hostname and a certificate, **passkeys, notifications and add-to-home-screen
unlock** — none of which are possible against a bare IP, because a WebAuthn RP ID must be a
registrable domain and HTTPS on an IP address is not enough. `kampr status` tells you which tier you
are on and what is still locked.

A passkey in the **Android app** needs two things a browser does not, and a published APK cannot
carry one of them. The app has to name your hostname in its own manifest, compiled in when the APK
was built — so a build handed to strangers can never have it, and Kampr hides its passkey control on
a build that names nothing (#288). And Google's servers have to be able to fetch
`/.well-known/assetlinks.json` from your hostname over the public internet, which a hostname
resolving publicly to a private address does not satisfy however correct everything else is (#170).
**A passkey in the browser needs neither**, which is the route to use.
[`docs/10-passkeys.md`](docs/10-passkeys.md) is the whole story, including what you keep if you skip
it — which is a supported configuration and what most nodes run as.

---

## Back this up

Three files are irreplaceable, and none of them is in this repo:

| Path | What dies without it |
|---|---|
| `~/.local/state/kampr/kampr.db` | every paired device, token and passkey; every mesh enrolment; push subscriptions; per-pane preferences |
| `~/.local/state/kampr/vapid.pem` | **every push subscription — even if you restore the database.** A browser stores the VAPID public key *inside* the subscription it made, so a new key does not match an old subscription |
| `~/.config/kampr/node.key` | this node's mesh identity. Peers pin the fingerprint at join, so a new key means re-joining every one of them |

`config.toml` is worth keeping too, but it is a few lines you could retype. The three above are not.

```bash
systemctl --user stop kampr
tar czf kampr-backup-$(date +%F).tar.gz     -C ~ .config/kampr .local/state/kampr
systemctl --user start kampr
```

Stop the node first: SQLite's WAL means a live copy can be a torn one. Restore by unpacking to the
same paths on a node that is stopped, then starting it — the file modes matter (`0700` on both
directories, `0600` on the database, its two sidecars, `node.key` and `vapid.pem`), and `tar` will
preserve them if you restore as the same user. `kampr doctor` checks them and says so if they slip.

The Android release keystore is a separate irreplaceable thing with its own section in
[`docs/07-android-release.md`](docs/07-android-release.md) — losing it orphans every device that has
installed the app.

---

## Day to day

| | |
|---|---|
| `kampr status` | What this node is, whether it is reachable, which tier, how many devices |
| `kampr doctor` | One `ok`/`warn`/`fail` line per thing that has to be true, each with the command that fixes it; `--json` for scripts |
| `kampr setup` | The interactive ladder — pair, list, revoke, install the service |
| `kampr pair [--readonly]` | A pairing code, without the menu |
| `kampr recover` | Get back in when no paired device is left |
| `kampr mesh invite / join / list / revoke / forget` | Join hosts into one herd |
| `kampr ssh add / list / remove` | Machines this node runs over your own ssh, with no service of their own |
| `kampr service install / uninstall / status` | The user service that keeps the node running |
| `kampr service refresh` | Rewrite an installed launchd agent from this build's template and reload it; `kampr update` runs it |
| `kampr` | **No subcommand: open this machine's herd in the terminal.** Exactly as bare `herdr` opens a session |
| `kampr connect <url> --code <code>` | Save a herd on another machine, so a bare `kampr` opens that one. `--gate` takes the secret or unlock link of one behind `kampr gate`. On a mesh peer the URL defaults to its hub |
| `kampr --local` | Open this machine's own herd even when it is paired with its hub |
| `kampr url` | Print the node's URL |
| `kampr update [--check] [--version vX.Y.Z]` | Replace this binary with the latest release, verifying it first |

Installed as a Herdr plugin, the same actions appear in Herdr's own workspace menu (`herdr-plugin.toml`).

### The app, from a keyboard

`ctrl+K` (`⌘K` on a Mac) opens a search over every pane on every host and the app's own places —
a host name, a workspace, a tab, part of a path, an agent or a running command all find it, fuzzily.
Results are numbered: press the digit to go there, or use the arrows and enter. With nothing typed
it is the sidebar, numbered, which is the way out of a terminal without the mouse. Without a
keyboard, the search bar at the top of the herd list and the sidebar opens the same thing. Because
the palette takes `ctrl+K`, readline's kill-to-end moved to `ctrl+shift+K`, in the terminal and in
the reply box alike. On a Mac only `⌘K` is taken and `ctrl+K` is the shell's.

The same box runs commands: they are listed with their keys, and `>` in front of what you type shows
nothing else. `ctrl+shift+;` opens it that way and `ctrl+/` lists every key (`⌘` for `ctrl` on a Mac).
**Settings → Keyboard** changes them, for this device: record a new chord, clear one, reset one or
all, and take a chord from the command that has it. A chord a shell or a text field needs, or one a
browser keeps for itself, is refused with the reason. A chord whose command can do nothing on the
screen in front of you is left to whatever has the focus.

### The terminal client

`kampr` with no arguments opens the herd in the terminal you typed it in — herdr's layout and
herdr's keymap, over the mesh, across every node at once. It is the thing a herdr at the desk
structurally cannot be: a herdr TUI attaches to exactly one server, and this one shows panes from
several servers on several hosts in one window, with `⚑ blocked` one keystroke from the question an
agent is waiting on.

It finds a herd by itself, in this order: a node on this machine (it mints itself a device, named
`cli@<hostname>`, listed by `kampr setup` and revocable like any other), then a herd saved by
`kampr connect`, then it says how to pair and exits. It never prompts. **On a mesh peer, the hub
wins once it is paired**, because the hub's herd contains this machine's. Until it is, the sidebar
shows `⇄ pair with <hub>`: click it (or select it in `prefix w`) and type a code — from `kampr pair`
on the hub, from the app's **Settings → Pair a device**, or from `ctrl+b shift+A` in any kampr
already signed in to the hub. `kampr --local` opens just this machine. If the hub stops answering
for ten seconds, this machine's herd stands in (`⇄ <hub> unreachable`) and the hub takes back over
the moment a dial to it lands; if the hub turns the device away, the pair row comes back instead.
A hub on an https domain never expires a device, as a browser's never does; only a node reached by
bare IP puts one on `auth.token_days`.

`alt+g` (or `prefix g`) jumps to any pane on any node by a few letters of its title, workspace or machine, and
opens a container's panel by its name, image, compose project or service ([docs/19](./docs/19-docker.md));
with nothing typed it leads with the next pane that needs you, so `alt+g` `enter` goes there (`ctrl+b a`
does too), then the panes last visited, and `1`–`9` (or `alt+1`–`9` once something is
typed) or a click opens one. `kampr` reopens on the pane it was last showing, and remembers the
sidebar's order, in `tui.toml` beside `client.toml`. The sidebar's header switches between `grouped`
(node, workspace, pane) and `priority` (blocked first), by click or `o` in the navigator. `K` and `J` there move a machine up and down, for every client
of the hub. The wheel
scrolls kampr's own scrollback, and over a full-screen program with none, such as Claude Code,
`less` or `vim`, it scrolls the program.

An agent off screen that starts needing you, or finishes, raises a desktop notification the way
herdr's `[ui.toast]` does, and so does anything else your automations are set to tell you. kampr's own `[toast]` in `tui.toml` (`delivery = "off" | "terminal" |
"system"`, `delay_seconds`) says how; on a desk with herdr and no such section, herdr's `[ui.toast]`
is followed; with neither it is a terminal notification after a second. `KAMPR_TUI_TOAST` overrides
the delivery. `ctrl+v` sends the clipboard's picture to
the pane's agent, as `herdr --remote` does; dropping picture files, or pasting their paths, sends
those. Each lands as a file on the pane's own machine. In a conversation they are held in the reply
box as `[image 1: name]`, as many as you like, until the reply goes; one backspace takes one out.

A herdr tab is laid out the way herdr has it — every pane, at herdr's ratios, following a divider
moved at the desk — and a kampr session split with `ctrl+b -` or `ctrl+b v` starts another session
beside it, kept in one tree by its node so every client lays the two out alike. Resize mode
(`ctrl+b r`) and dragging a divider move this screen's boxes only, until the tree's keeper moves that
divider itself; a pinned mosaic, or a tab from a node too old to send a tree, is tiled by count. The mosaic
you left is back on the next open, and `ctrl+b L` keeps any number of them by name.

`ctrl+b t` picks the colours: the app's themes, dark or light, or your terminal's own.

A program that says how to bring itself back (`OSC 7577`) is listed by its node under **Resume after
reboot** once a boot or a crash has taken it, in the web client and on the terminal client's herd screen
and host menu. Each is one row with *Resume* and a dismiss; a command its row cannot show whole is opened
first. The list folds, and *Dismiss all* empties it. `[native] resume` is `"ask"`, `"auto"` or `"off"`.

With `[native] resume_shells = true` in a machine's `config.toml` (off by default, read when the node
starts), a kampr shell comes back the same way, whatever it ran: its directory, name, workspace, split and
last screen are kept on disk, and *Resume* opens a new shell there with the old screen above its prompt. A
shell you closed or left is not kept, and turning it off deletes what was.

The web and phone client draws the same tab. In its mosaic the line between two panes drags, by mouse,
finger or arrow keys, and a double click or double tap puts it back; *Save layout* keeps it, on that
device and as a share of the window, and no pane changes size. On a phone, a pane split beside others
has a map button at the end of its tab row: the tab to scale with every pane live in it, one tap from
each. A swipe along the pane's title goes to the one beside it.

The keymap is herdr's — `ctrl+b` prefix, `ctrl+b ctrl+b` for a literal, `ctrl+b [` for copy mode —
and it is the **client's**, not the node's, for the reason herdr gives for `--remote`: local muscle
memory beats remote config. `KAMPR_TUI_PREFIX=ctrl+a` moves it out of the way so `ctrl+b` reaches
the pane's own program. `KAMPR_TUI_GOTO=ctrl+k` moves `alt+g`, and `off` gives it to the pane.

Every other key moves in a `[keys]` table in `tui.toml`, read at launch, and `ctrl+b ?` shows what each
is on now:

```toml
[keys]
prefix = "ctrl+a"
direct-go-to = "ctrl+k"
close-pane = ["x", "shift+q"]
toggle-view = ""
```

A value is a chord or a list of them, pressed after the prefix (or bare, for a key of the sidebar's
navigator). `""` or `[]` unbinds. `ctrl+b :`, or `>` in the go-to box, lists the commands by the names
`[keys]` takes, with their keys, and runs one. An unknown name, a bad chord or one already taken is said
at launch and ignored. The two environment variables win over the file.

Every pane opens on its **terminal**, and `alt+v` (or a click on `conversation` in the top
row, or `ctrl+b shift+V`) swaps it for the conversation — markdown rendered as markdown, images inline where the terminal can draw them, and a reply box that
sends on enter rather than typing each character into the agent as it arrives. The choice sticks
per pane. Under 80 columns — a phone over ssh — the sidebar opens over the pane from `≡` in the top
row. Once you are in one: `ctrl+b /` searches the **whole** transcript the agent recorded,
which is not the page on screen and not the same history `find` searches; `ctrl+b y` copies the
code block you are looking at; `ctrl+b shift+O` reads the conversation a subagent is having; and
`ctrl+b shift+C` takes the half-typed line somebody left at the pane's own keyboard, because a
reply sent from here would otherwise join onto it.

Looking at a pane never reshapes it ([ADR 0002](./docs/adr/0002-kampr-never-resizes-a-pane.md)).
The one exception is deliberate: while a terminal at least desk-sized has a pane open, `kampr`
holds that pane at the view's size through `pane.size` and puts it back when it lets go
([ADR 0013](./docs/adr/0013-a-standing-intent-to-match-the-view.md)), and the pane's size menu
stops it. A pane wider than a smaller terminal is cropped and panned rather than reflowed, and
Kampr asks *your terminal* to grow instead, where your terminal supports that — ghostty and kitty
do not, konsole does ([#291](./docs/03-probe-log.md)) — with the status line saying which rung of
that ladder it used and why.

### Staying current

Each node asks GitHub once a day what the latest release is, caches the answer in its state
directory, and puts it beside its own build in the herd model. The phone's **Machines** list is
therefore the answer to the only version question a mesh actually raises — *which of my machines
are stale* — without logging into any of them:

```
front — this machine · kampr 0.1.21
back  — peer · kampr 0.1.19 · 0.1.21 available
```

A node with no route out says nothing rather than reporting an error, and the check is the
node's own: a hub never judges a peer's version, because only the peer knows what it is running
and only the peer's config can say whether it may ask at all. To turn it off entirely:

```toml
[update]
check = false
```

Taking an update is always a decision, never an event. `kampr update` replaces the binary this
command is running from, using the same download, the same SHA-256 check and the same cosign
signature check as `install.sh` — it *is* `install.sh`, embedded in the binary — and restarts the
service only when the installed unit names the binary it just replaced. It refuses rather than
half-succeeding: a checksum mismatch installs nothing, a release with no `SHA256SUMS` installs
nothing, a release whose signature cannot be checked installs nothing, `KAMPR_ALLOW_UNVERIFIED` and
`KAMPR_BASE_URL` in your shell are not inherited — by `kampr update` or by `herdr plugin install`,
which is the same installer — and a new binary that will not run on the host is put back.

```bash
kampr update --check               # say what is available, install nothing
kampr update                       # take it
kampr update --version v0.1.19     # go back to one that worked
```

**Nothing updates itself, and a hub cannot update a peer.** A process that can type into every
terminal on a host does not get to replace its own binary unasked, and a hub that could push
binaries to peers would turn one compromised machine into code execution on all of them.

#### Updating past 0.1.73: Herdr moves first, and its server restarts

**0.1.74 requires Herdr 0.9.0.** Not as a preference — below it there is no way to ask a pane how
wide it is, and the layout rect is not an answer (probe #68). On 0.8.2 this build streams a pane at
its rect: one dead column on an attached pane, and on a headless one a 47-column rect over a
93-column PTY, which loses half of every row (probe #524).

So on each machine, in this order:

```bash
herdr update                       # 0.9.0 or newer
herdr server stop && herdr         # or however you restart it — the panes end
kampr update
kampr doctor                       # `herdr` and `observe` both ok
```

**The restart is not optional, and skipping it is the quiet failure.** `herdr terminal session
observe` — the half that streams every grid — is version-locked in both directions, while the JSON
socket is happily cross-version (probe #516). So a machine whose binary moved and whose server did
not answers every question correctly and shows every pane blank, which is
[#233](docs/03-probe-log.md) exactly. `kampr doctor`'s `observe` check is what catches it.

A node that ends up on an older Herdr says so on the herd rather than only in its log, so every
client shows the reason; it keeps painting, because a pane at the wrong width still beats a blank
one. Fix it and the panes come right on their own.

### Check the pipeline end to end

```bash
herdr --session probe                          # a throwaway session in one terminal
HERDR_SESSION=probe cargo run -p kampr-spike   # in another
```

Reconstructs the pane's grid from the frame stream alone and diffs it against Herdr's own
`pane.read visible`. It should print `PERFECT MATCH`.

---

## Repo layout

| Path | |
|---|---|
| `crates/kampr-herdr` | Herdr socket client, snapshot model, `observe` supervisor, scrollback |
| `crates/kampr-term` | VT emulation → cell grid, dirty rows, OSC 8 |
| `crates/kampr-core` | Provider seam, pane registry, one emulator per pane, wire encoding |
| `crates/kampr-node` | axum server, `/ws`, herd model, `manage` ops |
| `crates/kampr-mesh` | Peer transport, node-to-node handshake, hub relay |
| `crates/kampr-auth` | Tiers, devices, tokens, passkeys, audit log |
| `crates/kampr-copy` | A file or directory as a sealed tar, and landing it only once the seal agrees |
| `crates/kampr-journal` | Claude, Codex and Antigravity (`agy`) transcript adapters |
| `crates/kampr-push` | VAPID, subscriptions, batching |
| `crates/kampr-cli` | The `kampr` binary |
| `crates/kampr-spike` | End-to-end fidelity check against Herdr's own grid |
| `client/shared` | Theme tokens, WS client, herd model, navigation |
| `client/terminal` | Cell renderer, zoom and pan, key row, input capture |
| `client/conversation` | Markdown, tables, tool cards, diffs |
| `client/mosaic` | Panes from several machines in one window |
| `client/{android,desktop,web}App` | Composition roots |
| `packaging/` | Install script, plugin dispatcher, systemd unit, launchd agent |

## The reasoning

| | |
|---|---|
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | Why Kampr is shaped the way it is |
| [`docs/adr/`](docs/adr/) | Decision records, each with what would justify revisiting it |
| [`docs/01-implementation-findings.md`](docs/01-implementation-findings.md) | What Herdr exposes, and what is therefore possible |
| [`docs/03-probe-log.md`](docs/03-probe-log.md) | Every claim about Herdr, traced to the command that proved it |
| [`docs/04-wire-protocol.md`](docs/04-wire-protocol.md) | The node ↔ client contract |
| [`docs/06-audit.md`](docs/06-audit.md) | **What is broken, incomplete and missing** |
| [`docs/15-mesh-deployment.md`](docs/15-mesh-deployment.md) | One hostname, every host — the full proxy and mesh guide |
| [`docs/09-toolchain.md`](docs/09-toolchain.md) | Every version this builds with, and which ones bite |
| [`docs/07-android-release.md`](docs/07-android-release.md) | Signing, release and kobup publish |
| [`docs/16-notifications.md`](docs/16-notifications.md) | Push, from `agent_status` to a phone |
| [`docs/08-threat-model.md`](docs/08-threat-model.md) | Assets, adversaries and the residual risks |
| [`docs/10-passkeys.md`](docs/10-passkeys.md) | What passkeys need, what Android needs on top, and what you keep without them |
| [`docs/02-roadmap.md`](docs/02-roadmap.md) | The plan, and where each phase actually stands |

## Licence

MIT.
