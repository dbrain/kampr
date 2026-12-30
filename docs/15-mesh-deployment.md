# One hostname, every host

The deployment this was built for: **Nginx Proxy Manager points at one Kampr node, and that node
serves the panes of every machine you own.** Nothing but the hub needs an address, a certificate,
or a hole in a firewall.

```
  phone / laptop browser
        │  https://kampr.example.com          (one hostname, one certificate)
        ▼
  Nginx Proxy Manager        ── TLS terminates here
        │  http://127.0.0.1:8790              (loopback, same host)
        ▼
  kampr node  "front"  ── hub role ──────────────┐
        │ herdr sessions on this host            │  /mesh, peers dial IN
        ▼                                        │
   panes on front                    ┌───────────┴───────────┐
                                     │                       │
                              kampr node "laptop"     kampr node "workshop"
                              (NAT, no inbound)       (NAT, no inbound)
                                     │                       │
                              panes on laptop         panes on workshop
```

The peers dial **outbound**. That is the whole trick: a laptop on a café network, a machine behind
CGNAT, a box on a friend's LAN — each opens a WebSocket *to* the hub and serves it from there. You
never forward a port to a laptop, and the proxy has exactly one upstream.

---

## 1. The hub

```bash
kampr init --bind 127.0.0.1:8790 --origin https://kampr.example.com
```

Two things matter here and both are easy to get wrong.

**`--bind 127.0.0.1`.** With a proxy in front, the node should not also be reachable directly. If it
is, an attacker who can reach it can forge the `X-Forwarded-For` header that the rate limiter keys
on. Bind loopback when the proxy is on the same host. If NPM runs in Docker, loopback inside the
container is not your host — bind the Docker bridge address (commonly `172.17.0.1:8790`) or the
host's LAN address, and firewall the port to the bridge.

**`--origin https://kampr.example.com`.** The node's same-origin allowlist is derived from this,
never from the request's own `Host` — reflecting `Host` would let a DNS-rebinding attacker satisfy
the check with their own header. Get it wrong and every browser WebSocket upgrade is refused with
`cross-origin request refused`. It is also the WebAuthn RP ID, and a passkey does not survive a
change of origin, so set it **before** enrolling one.

Then, in `config.toml`:

```toml
[server]
bind = "127.0.0.1:8790"
origin = "https://kampr.example.com"
# Opt-in, never inferred: the addresses the proxy connects from, and nothing else. The node reads
# X-Forwarded-For only from these. Anyone else who can reach the node could forge it, and a
# forged one hands an attacker a fresh rate-limit bucket per guess.
trust_proxy = ["127.0.0.1"]

[mesh]
# The hub role, and the one line here the hub cannot skip. Off by default — enrolment decides who
# may join, this decides whether the door exists at all — so without it `kampr mesh invite`
# refuses and `POST /api/mesh/invite` answers 409.
accept = true
```

Those comments are yours, not the tool's: re-running `kampr init` rewrites `config.toml` through
the TOML serialiser and every comment in it goes. The *values* survive — `--force` carries the
identity, the bind, the origin, `trust_proxy`, `extra_origins`, `[mesh]` and `[[ssh]]` forward and prints what
it keeps — but the annotations do not.

Then `kampr service install`, which writes the user unit **and** turns on lingering for your user.
That second half is not optional: a `systemd --user` manager is torn down when your last session
ends and is not started at boot without it, so a unit installed on a non-lingering user dies at
logout and does not come back after a reboot. If the install cannot do it — no privilege, no
logind — it prints `loginctl enable-linger <you>` as a required next step, and `kampr doctor`
fails on the `linger` check until you run it.

Then pair your phone as usual.

---

## 2. Nginx Proxy Manager

New **Proxy Host**:

| Field | Value |
|---|---|
| Domain Names | `kampr.example.com` |
| Scheme | `http` |
| Forward Hostname / IP | `127.0.0.1` (or the bridge/LAN address — see above) |
| Forward Port | `8790` |
| **Websockets Support** | **ON** |
| Block Common Exploits | on |
| Cache Assets | **off** |

**SSL** tab: request a Let's Encrypt certificate, **Force SSL** on, **HTTP/2** on, HSTS optional
(the node sets it itself only when it terminates TLS, which here it does not).

### The two things people get wrong

**1. Websockets Support.** This toggle is what adds

```nginx
proxy_http_version 1.1;
proxy_set_header Upgrade $http_upgrade;
proxy_set_header Connection $http_connection;
```

Without it the upgrade never happens: `/ws` and `/mesh` answer with a plain HTTP response, the
browser reports a failed WebSocket, and the logs show nothing interesting because nothing went
wrong at the HTTP layer. If you hand-write the config instead of using the toggle, note that
`Connection` must be `upgrade` **for upgrade requests only** — hardcoding `Connection "upgrade"` on
every request breaks keep-alive for the plain HTTP endpoints.

**2. The idle timeout.** NPM's default `proxy_read_timeout` is 60 seconds. A watched pane that
produces no output for a minute — which is most panes, most of the time — has its socket cut, and
the client reconnects in a visible flicker. Add this in **Advanced → Custom Nginx Configuration**:

```nginx
location /ws {
    proxy_pass $forward_scheme://$server:$port;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
}

location /mesh {
    proxy_pass $forward_scheme://$server:$port;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
}
```

When the Proxy Host is saved, `kampr doctor` on the node will tell you whether any of this
actually worked: its `origin` check fetches `{origin}/api/node` and compares the node id it gets
back against this node's own. A port open at the hostname proves nothing — a wrong Forward Port, a
Docker-bridge address that is not your host, and NPM's own default page all leave 443 listening —
so that one request is the difference between "the DNS is right" and "the proxy leads here".

`/mesh` is the peer transport and needs exactly the same treatment as `/ws`. It is on the same
hostname on purpose: one proxy host, one certificate, one thing to get right.

A mesh link pings every five seconds, so it survives a 60 s timeout on its own — but a *client*
socket watching a quiet pane does not, and both deserve the same setting.

### Three things about that block that are not optional

**`X-Forwarded-For $remote_addr` is the line that keeps `trust_proxy` honest.** nginx passes a
client request header straight through when the config does not set it, and the node reads
`X-Forwarded-For` and nothing else — never `X-Real-IP`. Without that line, a request arriving from
the internet with its own `X-Forwarded-For: 203.0.113.7` is recorded and rate-limited as
`203.0.113.7`, which hands every attacker a fresh bucket per guess: exactly the forgery the
warning at the top of §1 is about, re-opened by the snippet meant to fix a timeout. The whole block
above was run against a real nginx replicating what NPM generates: with these two lines the node's
audit log records `peer 127.0.0.1`, without them it records `peer 203.0.113.7` — the value the
client chose — and either way the upgrade itself returns `101 Switching Protocols`.

Use `$remote_addr`, **not** `$proxy_add_x_forwarded_for`. Appending preserves the forged value and
leaves the node to guess which entry is real; replacing is what makes the header un-forgeable, and
replacing is what NPM's own `proxy.conf` does for `location /`. Matching it is the point.

**`proxy_pass` must name the same upstream the Proxy Host form does.** `$forward_scheme`,
`$server` and `$port` are set by NPM at server scope, so the block above follows the form
automatically. If you write a literal address instead, write the *same* one you put in the form —
a hardcoded `http://127.0.0.1:8790` inside an NPM Docker container is the container's own
loopback, not your host, so `/ws` and `/mesh` break while every other path keeps working. That
failure looks like "the page loads and the terminal never connects".

**A custom `location` bypasses everything attached to the Proxy Host.** Block Common Exploits, an
Access List, HTTP basic auth: those are configured on `location /`, and these two blocks are not
`location /`. The two endpoints that carry the terminal and the mesh are therefore the two with no
NPM-level protection in front of them — which is fine, because the node authenticates both itself,
but it is not what an access list on the Proxy Host looks like it is doing. If you rely on an
access list, repeat its `allow`/`deny` lines inside both blocks.

---

## 3. Join the other hosts

Each peer is a Kampr node in its own right, so start by giving it a config and an identity:

```bash
kampr init --name laptop
```

The defaults are correct for a peer — loopback bind, no origin, no certificate, and no `[mesh]`
section to write, because `accept = false` is already the default and a peer dials out rather than
accepting anything. `kampr mesh join` opens the same device database `init` creates, so without
this step it fails with *"run `kampr init` first"*.

Then, on the hub:

```console
$ kampr mesh invite
Join code for a node, valid 10 minutes, one node:

  kampr mesh join --hub https://kampr.example.com --code K7QF-9M2X \
      --fingerprint 3f8a-91cd-04b2-77e1

  hub          front (01JB2K…)
  fingerprint  3f8a-91cd-04b2-77e1
```

On each peer, run exactly that. The code is single use and short lived; the ed25519 key is the
credential from then on, so a peer reconnects unattended forever after. `--fingerprint` is checked
**before** the peer signs anything, which is what turns a first connection from trust-on-first-use
into a confirmed one — the hub's fingerprint is also printed by `kampr status` on the hub.

```console
$ kampr mesh join --hub https://kampr.example.com --code K7QF-9M2X --fingerprint 3f8a-91cd-04b2-77e1
dialling wss://kampr.example.com/mesh …

joined front (01JB2K…)
  url          wss://kampr.example.com/mesh
  fingerprint  3f8a-91cd-04b2-77e1

`kampr serve` keeps the link up from here, and reconnects on its own.
```

The peer needs **no** `origin`, no certificate, no open port, and no reachable address — it does
need the `kampr init` above, because the mesh key and the peer's device database live in the
directories `init` creates. It needs to be able to make an outbound HTTPS connection, which is the
same thing as being able to browse.

Check it from the hub:

```console
$ kampr mesh list
  peers
    laptop               91cd-3f8a-77e1-04b2 enrolled
    workshop             c40a-1188-9e33-2b5d enrolled
```

And in any client: one herd, with `front`, `laptop` and `workshop` in it, each with its own
`rtt_ms`, its own herdr version, and its own kampr build.

### A child node over a command's stdio

A node can also host a node it spawns, with no join code and no network: `kampr serve --peer-stdio`
speaks the mesh as newline-delimited JSON on its own stdin and stdout, binds no port and logs to
stderr. The host mints the child's key and node id, enrols the key as a peer before spawning, hands
the identity and its own public key over in `KAMPR_PEER_STDIO`, and runs the hub side of the same
handshake over the pipes; the child refuses any host but the one whose key it was handed. The host
publishes everything the link's own node advertises with `parent` set to itself, and a hub above it
receives the child as it receives any node its peers relay, `parent` and all. This is how a host
adopts a Docker container ([docs/19](./19-docker.md)); the machinery is
`kampr_node::child`, and it does not know what the command is.

### A machine reached over ssh

A machine with no way to dial a hub, or one nobody wants a service on, can be run from a node that
can ssh to it:

```console
$ kampr ssh add dan@workshop
asking dan@workshop …
added workshop (dan@workshop), which runs kampr 0.1.166
```

It needs kampr on that machine (install it there first; nothing is copied) and a login that asks
nothing: a key that works without your shell's ssh agent, and a host key already accepted by the user
the node runs as. A node run as a service does not have the agent your shell has, so a key only the
agent holds works for you and not for it; `kampr ssh add` and `kampr doctor` say so where they can
tell (under systemd, run from a shell with an agent). A login that does not
have `~/.local/bin` on its `PATH` needs `--path '~/.local/bin/kampr'`. The entry is config, and a
running node takes a change to it within seconds:

```toml
[[ssh]]
name = "workshop"          # what the herd calls it
target = "dan@workshop"    # as after `ssh`: user@host, or a Host from ~/.ssh/config
# path = "~/.local/bin/kampr"
# program = "/usr/bin/ssh"
```

`kampr ssh list` prints the entries, `kampr ssh remove workshop` drops one (nothing on the machine
changes, and its sessions stay), and `kampr doctor` asks every machine. The machine appears as a
child of the node that runs it, marked `over ssh`, and is reached through any hub above that node.

The node runs your own `ssh` with your own `~/.ssh/config`, less what an unattended link must not
have: it is in batch mode, with no terminal, no forwards (your agent's among them) and no shared
connection. The command it runs is `kampr hosted`, which greets on a line of its own on stdout; only
then is the child's identity written to its stdin, as one line, because ssh carries no environment and an argv is public. After that it is
the link of the section above. ssh's keepalives end a dead link in 45 seconds, and it is tried again
with backoff, up to 30 seconds, which only a link that stood for ten seconds starts again. A refusal
only a person can lift (the login, the host key, no kampr, a kampr too old, a node already there) is tried every five minutes instead, so the far side's
fail2ban does not ban the hub. A changed entry is tried at once. The reason is what the machine's
row says.

**One node per machine.** If the machine's own `kampr serve` is running, `kampr hosted` refuses and
says to `mesh join` that node instead; if it starts later, the hosted one makes way within five
seconds. It knows that node by the default config (or `KAMPR_CONFIG_DIR`) and the address it binds,
so a service run from another config directory is not seen. The hosted node keeps its own identity,
key and device store under `hosted/` in the machine's config and state directories and writes nothing
to the machine's own, but it does take the machine's own settings (its herdr, its session root, its
`[claude]` limits), with one change: `[native] resume = "auto"` is `"ask"` there, since every
reconnect is a node start. It listens on the hook socket the machine's own node would, so Claude's
installed hooks reach whichever of the two is running. A second hub, or a second entry for the same
machine, is refused. The same hub coming back ends a child left behind by a link that froze and takes its place.

**Sessions outlive the link.** They belong to their keepers, and the next `kampr hosted` finds them.
On a systemd machine that also needs lingering, or the user manager and the session directory go with
the last login: `kampr ssh add` and `kampr doctor` say so, with the `loginctl enable-linger` to run.

---

## 4. Cutting a node off

```bash
kampr mesh revoke laptop        # by name, node id, fingerprint or key
```

The live link drops within seconds — a revocation has to bite on the connection that is already
open, not at the next handshake. `kampr mesh forget` removes the row entirely.

A key, a fingerprint and a node id name exactly one node. A **name** does not have to: a peer picks
the name it enrols under, so two can answer to `laptop` — and rather than cut off whichever the
table reached first, `revoke` prints both and cuts off neither. Name one by its fingerprint when it
does.

A forgotten peer leaves the herd, and comes back only with a join code.

A machine run over ssh, or an adopted container, is enrolled by the node that runs it, so that node
remembers what was done to its key: revoked or forgotten, it is not run again, across restarts and
reconnects. `kampr mesh forget` on a machine run over ssh also drops its `[[ssh]]` entry and prints the
`kampr ssh add` that brings it back; a revoked one stays listed as revoked until `kampr ssh remove` and
`kampr ssh add`. A container that was revoked or forgotten comes back by releasing it and adopting it
again. Either comes back with a new key. On the machine itself, `kampr mesh revoke` on the hub (with
`--config-dir` and `--state-dir` at its `hosted/` directories) keeps the hub out until `kampr mesh forget`
there.

From the other side, a peer can cut the hub off too: the hub holds a device row on each peer
(`mesh:…`, visible in that peer's device list), and revoking it refuses the hub even though its key
is still enrolled.

---

## 5. What this costs

Frames cross two hops, so a peer pane's echo latency is the local ~27 ms plus the WAN round trip to
the hub plus the round trip from the hub to you. A 40 ms link makes a peer pane feel like SSH to
that host, because that is what it is. The client is *told* the number — `rtt_ms` per node — so a
slow peer looks slow rather than silently lagging.

Bandwidth does not scale with viewers: the hub holds one `watch` per pane however many clients are
looking at it, and Herdr coalesces bursts to grid state, so a reconnect costs one full grid of
about 4 KB rather than a replay.

---

## 6. Tier 0 mesh, without a proxy

The mesh does not require any of the above. `kampr mesh join --hub http://192.168.1.24:8790` works
on a LAN, dials `ws://`, and is authenticated exactly the same way — the ed25519 handshake does not
care what carried it. What you lose is confidentiality **and integrity**: the handshake proves who
opened the link, but nothing signs the frames after it, so anyone on the path can read the herd and
inject `input` into its panes. The hub should be on a network you trust. That is why `mesh join`
and the node refuse `ws://` to anything but a loopback, private (RFC 1918, CGNAT, ULA) or `.local`
address unless you pass `--insecure`. The node's own persistent "unencrypted" banner already says
so for browsers, and the same reasoning applies here.

## 7. Threat notes

- **TLS terminates at the proxy.** The proxy → node hop is plaintext HTTP. That is fine when they
  share a host and loopback; it is not fine across a network. If the proxy is elsewhere, give the
  node its own certificate (`[server.tls]`) and point the proxy at `https://` — **or carry the
  loopback hop inside an ssh tunnel**, which keeps both ends on `127.0.0.1` and needs no second
  certificate. A reverse forward started *from the node* is the arrangement that survives the proxy
  rebooting:

  ```ini
  [Service]
  ExecStart=/usr/bin/ssh -N -R 127.0.0.1:8790:127.0.0.1:8790 \
      -o BatchMode=yes -o ExitOnForwardFailure=yes \
      -o ServerAliveInterval=30 -o ServerAliveCountMax=3 \
      -o StrictHostKeyChecking=yes you@proxy-host
  Restart=always
  RestartSec=10
  ```

  `ExitOnForwardFailure` is what makes the retry honest: without it ssh stays connected having
  silently failed to bind the remote port, and the proxy 502s at a tunnel that looks up. `--bind
  127.0.0.1` and `trust_proxy = ["127.0.0.1"]` stay exactly as §1 describes, because the far end of the
  tunnel *is* loopback on the node's host. Note that `kampr doctor`'s `tls` check will say "only a
  proxy on this machine can reach it", which is true of the tunnel's mouth rather than of the
  proxy — and its `origin` check covers the whole chain, tunnel included, because it fetches
  `{origin}/api/node` and that request goes out to the proxy and back.
- **Mesh authentication is not encryption.** The ed25519 handshake proves *who*, and TLS provides
  *secrecy*. On a link where you do not trust the transport, do not rely on the handshake to hide
  anything.
- **`trust_proxy` is a promise you are making**, not a fact the node can check. It says "a
  connection from these addresses is the proxy". If one of them stops being only the proxy, take it
  out.
- **A join code is a credential for ten minutes.** It enrols exactly one node and dies. A leaked
  code that is still live enrols an attacker's node as a *peer*, which means the hub can watch its
  panes — not the other way round. Revoke it and re-invite.

## 8. Exposing to the internet

Everything above puts the node's own authentication on the internet: a stranger can reach
`/auth/pair`, `/mesh`, the passkey ceremony and the static app, and each of those is a lever
(docs/08 §7.7). Two ways to take them away.

**A VPN is the lower-exposure choice.** Tailscale, WireGuard or anything like it keeps every port off
the internet, and nothing below is needed. Use the gate when a VPN is not an option, such as a work
laptop you may not install one on.

### The gate

The gate is a lock in Caddy, in front of Kampr and independent of it. Caddy answers 404 to any
request that does not carry a 256-bit secret, so a stranger never reaches a Kampr route at all.
Someone who steals a Kampr token still needs the gate secret. The secret travels two ways:

- **as a header**, `X-Kampr-Gate`, from the Android app, from `kampr` itself and from mesh peers. A WebSocket sends it
  once, on the upgrade;
- **as a cookie**, `kampr_gate`, from browsers, which cannot put a header on a WebSocket. Opening
  the unlock link `https://kampr.example.com/_gate/<secret>` once sets it for a year and redirects
  to `/`. The cookie is `Secure; HttpOnly; SameSite=Lax`.

Caddy strips both before proxying, so the node never sees the secret.

**The terminal client** takes the unlock link where it takes an address: `kampr connect <unlock
link> --code <code>`, or `--gate <secret>` beside the plain address, keeps the secret beside the token in `client.toml` and sends it on every
request. On a mesh peer it uses the secret its node joined with, so `kampr connect --code <code>` is
enough. After a rotation, the unlock link typed into the "pair with" prompt is all it needs.

**The unlock link takes a tail.** `/_gate/<secret>/<path>` sets the same cookie and redirects to
`/<path>`, query string included. The cookie belongs to one host, so this is how a forwarded port
([docs/31](./31-forwarded-ports.md)) unlocks its own host and lands on its ticket in one step. A
tail that starts with `/` or `\` does not redirect, because a browser would read it as another site.

**Forwarded ports get a site of their own,** `*.kampr.example.com`, gated exactly like the main
one: no cookie or header, no response. It proxies to the same node with the request's own `Host`,
which is how the hub tells one forward from another, and flushes at once so a dev server's event
stream and WebSockets are not held in Caddy's buffer.

**The gate keeps out the internet, not the office.** It is a bearer secret. A corporate proxy that
inspects TLS sees it, just as it sees everything else you do over that connection, your Kampr
token included. Even so, it is the only option here that needs nothing installed on the laptop.

### Setting it up

On the hub:

```bash
kampr gate
```

This creates the secret if there is none, keeps it in `<config dir>/gate` (0600), and prints
everything below with your origin and upstream filled in. `--upstream host:port` names the
node's address as Caddy reaches it, when the bind address is not that.

- **The unlock link**, as text and as a QR code. Open it once in every browser and on every phone. It
  is the secret, so share it like a password. The site block keeps the unlock request out of Caddy's
  access log, but a `log` that records request headers also records `X-Kampr-Gate`: give it a
  `format filter` that deletes `request>headers>X-Kampr-Gate`. Caddy already redacts `Cookie`.
- **The global options block**, which goes at the very top of the Caddyfile:

  ```caddyfile
  {
  	servers {
  		timeouts {
  			read_header 10s
  		}
  	}
  }
  ```

  Without it, a client that sends its headers one byte at a time holds a connection open forever.
  There is deliberately no `read_body`: Caddy applies it to the whole request, so it would cut
  every upload that takes longer. The node gives up on a body that stops arriving by itself.
- **The forward site block**, `*.<host>`, when the origin is a hostname rather than an address.
  It needs a **DNS-only** wildcard record `*.<host>` pointing where `<host>` points: Caddy
  terminates TLS, so a proxying DNS service in front would break it. Caddy can only get a wildcard
  certificate through a DNS challenge, so it needs its DNS provider's module (`acme_dns`).
- **The site block.** It holds no secret: Caddy reads `{$KAMPR_GATE}` from its environment when it
  loads the Caddyfile. If that variable is unset, Caddy refuses to load the Caddyfile at all, so a
  container started without it serves nothing rather than gating on an empty secret.
- **The `.env` line** `KAMPR_GATE=<secret>`, for the `.env` beside `docker-compose.yml`, and the
  compose fragment that hands it to the Caddy service:

  ```yaml
  services:
    caddy:
      env_file: .env
  ```

Then `docker compose up -d caddy`. Kampr never touches the Caddy host or its container.

**Rotation** is `kampr gate rotate`. It writes a new secret and prints the new `.env` line. Then
recreate the container with `docker compose up -d caddy`. A reload is not enough, because a
container's environment is fixed when it starts. After that, every device and every mesh peer needs
the new unlock link.

### `trust_proxy` with Caddy on another machine

`trust_proxy` is a list of the addresses the proxy connects from. When Caddy runs in Docker on
another machine, the node sees the **Docker host's LAN address**, not the container's, so that is
what goes in the list:

```toml
[server]
trust_proxy = ["192.168.1.6"]
```

Anything else that can reach the node's port can forge `X-Forwarded-For`, so list only Caddy's
host. `kampr doctor` prints the address it saw on the last proxied request.

**Two proxies in a row** (a public Caddy hopping to a private one, say) both go in the list. Each
appends the address it was reached from, and the node reads the header from the right, skipping
every address the list names; the first one it does not name is the client. The inner proxy must
itself trust the outer one (Caddy's `trusted_proxies`), or it replaces the header instead of
extending it and every internet client arrives as the outer proxy.

### The mesh over the internet

- **`/mesh` only on the hub.** A peer dials out, so it needs no public route of its own.
- **Over `wss://`, with `--fingerprint`.** Without a fingerprint, the hub's key is pinned on trust at
  first sight. Over the internet, read the fingerprint off `kampr mesh invite` and pass it:

  ```bash
  kampr mesh join --hub https://kampr.example.com --code … --fingerprint … \
      --gate https://kampr.example.com/_gate/<secret>
  ```

  `--gate` takes the secret or the unlock link, and the peer sends it on every dial.
- **`KAMPR_REQUIRE_SIGNATURE=1`** when you install on a host outside your network. The installer
  then refuses to proceed unless `cosign` is present and the release signature checks. By default, a
  missing `cosign` is reported, not fatal.
