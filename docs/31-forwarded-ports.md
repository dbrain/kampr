# Forwarded ports

**Status: built, and on every client (the terminal client: docs/27).** A dev server you start on a machine in the herd usually
listens on that machine's `localhost`, which nothing else can reach, and the phone you test from is
often off the LAN. Kampr already holds an outbound link from every node to the hub, so the hub serves
each such port at a name of its own and carries the traffic down that link.

## 1. What the operator sees

- **A row in the pane's actions.** A pane whose processes listen on a TCP port has an `Open :<port>` row
  behind its ⋯.
- **A Ports list per machine.** One step down from the machine menu, behind a Ports row with
  the count: every port it listens on that answers HTTP, lowest first, with the command behind each, plus the
  machine's addresses.
- **Printed localhost links.** A `http://localhost:<port>` link printed in a pane on another machine
  opens through the forward instead of failing. So does a link to any machine's own LAN address
  (`vite --host` prints one), wherever it was printed.

Tapping any of these opens `https://<port>-<machine>.kampr.oldug.com/` in the browser, on the path,
query and fragment the link named, and the dev server answers as if the phone were on that machine. WebSockets cross too, so hot reload works.

Nothing is forwarded until somebody taps. Listing a port opens nothing.

## 2. The name

`<port>-<machine>.<forward domain>`, so `5173-threnody.kampr.oldug.com`.

- **The forward domain** is `[forward] domain` in the hub's config. It defaults to the host of the
  node's origin when that is a hostname rather than an IP address or `localhost`. Forwarding is off
  when there is no such host.
- **`<machine>`** is the node's name, lowercased and reduced to `[a-z0-9-]`. Named herdr sessions
  on one machine share their machine's name. When two machines reduce to the same name, each label
  gets the first six characters of its node id.
- **One origin per port**, so two dev servers' cookies and storage never mix.
- **The passkey RP ID is `kampr.oldug.com`,** and a page on a subdomain may ask for an assertion
  against it. webauthn-rs checks the origin exactly (`kampr-auth/src/passkey.rs` sets no
  subdomain allowance), so the node refuses that assertion. Keep it that way.

### DNS and certificates

- **Cloudflare:** an `A` record for `*.kampr` pointing at the public address, **DNS only**, because
  the public Caddy terminates TLS. Explicit records always win over a wildcard.
- **LAN:** nothing to add. The router does not know `*.kampr.oldug.com`, so it resolves the public
  address, and the hairpin reaches the public Caddy (.145), which gates and hops to .6 like any
  outside request.
- **Certificates:** both Caddies get a `*.kampr.oldug.com` site, and Caddy obtains its wildcard
  through the Cloudflare DNS-01 challenge it already uses for `*.oldug.com`.

## 3. Auth: three locks

1. **The gate (Caddy).** A forward host is gated exactly like `kampr.oldug.com`: no `kampr_gate`
   cookie, no response. That cookie belongs to one host, so the unlock path learns a tail:
   `/_gate/<secret>/<path>` sets the cookie and redirects to `/<path>`. A cookie for the whole
   domain was rejected, because every other service under it would receive the secret.
2. **A forward ticket (the hub).** Only a device that may write can open a forward.
   `POST /api/forward {node, port, path}` takes the bearer token and answers with a URL that carries a
   one-shot ticket. The ticket is valid for 60 s and bound to the forward's host and the path to land
   on. The path stays on the hub rather than in the URL, because Caddy decodes the unlock tail. The hub keeps the
   gate secret (`<config dir>/gate`), so when it has one, the URL goes through the unlock tail:
   `https://5173-threnody.kampr.oldug.com/_gate/<secret>/_kampr/open?t=<ticket>`. Clients need no
   gate logic of their own.
3. **A forward session (the hub).** `/_kampr/open` redeems the ticket, sets `kampr_fwd`
   (host-only, `Max-Age=86400; Secure; HttpOnly; SameSite=Lax`) and redirects to the ticket's path, `/`
   when none was asked for. It is always a path on this host: `//host` goes out as `/.//host`, and
   anything that does not start with `/` or holds a control character is refused at the mint. The cookie
   is sealed, not remembered: an HMAC-SHA256 over the host, machine, port, issue time and the
   *digest* of the device token, so a restarted hub still honours it and the cookie is not a bearer
   credential. Every proxied request authenticates the device token behind it again, so **revoking
   the token or device, or demoting it, stops the forward on its next request**. A seal lasts 24 h;
   once it is 12 h old the next response carries a fresh one. However often it is renewed, a
   session ends 7 days after the tap that opened it, so a stolen cookie cannot be kept alive
   forever. Tapping the row again starts a new one.

   The keys live in `<state dir>/forward-keys.json` (0600). A new one signs every 24 h and a
   retired one is dropped once nothing it signed can still be live, 48 h after it was made, so a
   key lifted from a backup is worth nothing two days on. Deleting the file and restarting the hub
   ends every open forward at once.

The hub strips `kampr_fwd` before the request goes down the link. The dev server never sees a
Kampr credential, and Caddy has already removed the gate cookie.

### What this does not protect against

- **A forwarded page is same-site with `kampr.oldug.com` and every `*.oldug.com` service.** It can
  send them requests that carry their `SameSite=Lax` cookies, and it can set cookies scoped to the
  parent domain. Kampr itself is unaffected: none of its credentials are ambient (`http.rs`
  `same_origin`), and a tossed `kampr_gate` sits beside the real one without replacing it.
- **Whoever opened the forward has the dev server's full power,** admin routes included. That is
  the operator's own shell reaching their own port. There is no allowlist of ports, because the
  device can already run `curl localhost:<port>` in a terminal.

## 4. Transport

The hub routes on `Host` before anything else. A forward host never reaches `/ws`, `/api` or the
app's CSP, and a Kampr host never reaches a forward.

On the link, a forward is a **byte stream, not an HTTP exchange**. A peer advertises
`caps.forward` to its hub.

| Frame | Direction | Meaning |
|---|---|---|
| `fwd.open {rid, node, port, window}` | hub → peer | connect to `127.0.0.1:<port>` on `node` (then `[::1]`, then each of its `addrs`), or relay further down |
| `fwd.ok {rid}` | peer → hub | connected; the peer may now send `window` chunks |
| `fwd.error {rid, code}` | peer → hub | `refused` (nothing listening), `read_only`, `busy`, `not_found` |
| `fwd.data {rid, b64}` | both | bytes, at most `ATT_CHUNK_BYTES` decoded, sent only against credit |
| `fwd.more {rid, n}` | both | credit for `n` more chunks, granted once a chunk has been written on |
| `fwd.end {rid}` | both | this side will send no more (half-close) |
| `fwd.stop {rid}` | both | abort |

The hub runs a hyper HTTP/1.1 client over the stream, opening one stream per request, so
keep-alive, chunked bodies and `Upgrade` (WebSockets) need no special cases. A node between the hub
and the target relays the stream the way `relay_transfer.rs` relays attachments. When the port is on
the hub itself, the hub connects directly.

Request rewrites on the hub:

- `Host: localhost:<port>`. Vite and webpack-dev-server reject hosts they do not know by default.
- `X-Forwarded-Host` and `X-Forwarded-Proto: https`, for servers that build absolute URLs.
- `Origin` is rewritten to `http://localhost:<port>` when present.
- The response's `Location` drops a `http(s)://localhost:<port>` or `http(s)://127.0.0.1:<port>`
  prefix.

**A dev server on HTTPS** (`vite --https`, mkcert, Next's `--experimental-https`). The first
request to a port asks it a plain `HEAD /`. A TLS server answers with an alert, a bare close or
Go's "HTTP request to an HTTPS server" 400, and from then on the hub speaks TLS to it, taking
whatever certificate it shows. The mesh link already proves which machine is on the far end. The
answer is kept per machine and port until a request fails, so a server restarted the other way is
asked again. `Origin` is rewritten with the scheme the server speaks.

## 5. Discovery and addresses

- **Listening ports, per machine.** Linux reads `/proc/net/tcp{,6}` for `LISTEN` sockets bound to
  loopback, a wildcard address or one of the machine's own `addrs`, then maps each socket inode to a pid through `/proc/<pid>/fd`.
  macOS uses `libproc`. A node puts `ports: [{port, pid?, command?}]` on its own `NodeEntry`, and
  the port numbers on the `PaneEntry` of the pane whose process tree owns the pid. Both are
  additive fields. The node scans every 3 s and republishes only on change.
- **Only ports somebody chose.** A machine listens on far more than its dev servers. Left out:
  ports in the kernel's ephemeral range (`ip_local_port_range`, `net.inet.ip.portrange` on
  macOS), where everything that binds port 0 lands (an agent's MCP socket, Gradle and other
  build daemons); the node's own ports; and ports below 1024 whose owner the node may not see
  (sshd, cups, a resolver). A container's published port has no visible owner either, but sits
  above 1024 and stays.
- **Only ports that speak HTTP are offered.** The node asks each port a plain `HEAD /` once per
  process holding it. An answer starting `HTTP/` or a TLS alert is `web: true`; any other answer
  (Postgres, Redis, an ssh banner) is `web: false`; a close with nothing said is tried once more
  with a TLS handshake. A port silent for 2 s (a dev server still building its first page) stays
  unjudged and offered. A `web: false` port is no pane's and is left off the Ports list, but stays
  on `NodeEntry` and in `kampr_nodes`, marked "not HTTP", for an agent that wants the database.
- **Addresses, per machine.** `addrs` on `NodeEntry` lists the machine's non-loopback,
  non-link-local IP addresses. `kampr_nodes` in `kampr mcp` reports them with the ports, so an
  agent testing across devices knows where each machine is.
- **Printed URLs, per pane.** A link whose host is `localhost`, `127.0.0.1` or `0.0.0.0` opens
  through the forward to the pane's machine, and one whose host is in a machine's `addrs` to that
  machine, unless the client is itself on it. The forward dials loopback there first and then the
  machine's own addresses, so a server bound only to its LAN address is reached too.
- **`caps.forward`** in `hello` tells a client that the node it is connected to serves forwards.
