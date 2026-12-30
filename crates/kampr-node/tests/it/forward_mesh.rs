//! A dev server on a peer's loopback, reached through the hub at a host of its own (docs/31): the
//! real hub router, a real `Peers` link and the peer's real session on the far end.

use crate::attachment::Harness;
use crate::mesh_files::Herd;
use crate::raw::{self, Reply};
use futures_util::{SinkExt, StreamExt};
use kampr_auth::Role;
use kampr_node::forward::seal::{Claims, Seal};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

const DOMAIN: &str = "kampr.test";
const GATE: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

const BIG: usize = 3 * 1024 * 1024 + 17;

/// Answers every request with what it was sent, `/big` with BIG bytes, and echoes a WebSocket.
async fn dev_server() -> u16 {
    dev_server_on(std::net::Ipv4Addr::LOCALHOST.into()).await
}

async fn dev_server_on(ip: std::net::IpAddr) -> u16 {
    let listener = TcpListener::bind((ip, 0)).await.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(answer(stream));
        }
    });
    port
}

async fn answer(stream: TcpStream) {
    let mut peeked = vec![0u8; 8192];
    let head = loop {
        let Ok(n) = stream.peek(&mut peeked).await else {
            return;
        };
        let text = String::from_utf8_lossy(&peeked[..n]).to_string();
        if text.contains("\r\n\r\n") || n == 0 {
            break text;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    };
    if head.to_ascii_lowercase().contains("upgrade: websocket") {
        let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
            return;
        };
        while let Some(Ok(message)) = ws.next().await {
            if let Message::Text(text) = message {
                let _ = ws.send(Message::text(format!("echo {text}"))).await;
            }
        }
        return;
    }
    let mut stream = stream;
    let mut raw = vec![0u8; head.find("\r\n\r\n").map_or(0, |at| at + 4)];
    let _ = stream.read_exact(&mut raw).await;
    let mut lines = head.lines();
    let path = lines
        .next()
        .unwrap_or_default()
        .split(' ')
        .nth(1)
        .unwrap_or_default()
        .to_string();
    let header = |name: &str| {
        head.lines().find_map(|l| {
            l.split_once(':')
                .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_string())
        })
    };
    let body = match path.as_str() {
        "/big" => crate::streaming::pattern(BIG),
        "/moved" => Vec::new(),
        _ => json!({ "path": path, "host": header("host"), "origin": header("origin"), "cookie": header("cookie"), "forwarded_host": header("x-forwarded-host") }).to_string().into_bytes(),
    };
    let port = stream.local_addr().map(|a| a.port()).unwrap_or_default();
    let status = if path == "/moved" {
        format!("302 Found\r\nLocation: http://localhost:{port}/next")
    } else {
        "200 OK".to_string()
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.write_all(&body).await;
}

/// A dev server started with `--https`: a certificate of its own for `localhost`, signed by nobody.
async fn tls_dev_server() -> u16 {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("a certificate");
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(certified.signing_key.serialize_der().into());
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports TLS 1.2 and 1.3")
        .with_no_client_auth()
        .with_single_cert(vec![certified.cert.der().clone()], key)
        .expect("a server config");
    let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(stream).await else {
                    return;
                };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match tls.read(&mut byte).await {
                        Ok(1) => head.push(byte[0]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let path = head.split(' ').nth(1).unwrap_or_default().to_string();
                let origin = head.lines().find_map(|l| {
                    l.split_once(':')
                        .filter(|(n, _)| n.eq_ignore_ascii_case("origin"))
                        .map(|(_, v)| v.trim().to_string())
                });
                let body = json!({ "path": path, "tls": true, "origin": origin }).to_string();
                let status = match path.as_str() {
                    "/moved" => format!("302 Found\r\nLocation: https://localhost:{port}/next"),
                    _ => "200 OK".to_string(),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tls.write_all(reply.as_bytes()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    port
}

fn hub_config(config: &mut kampr_node::Config) {
    config.forward.domain = Some(DOMAIN.into());
    std::fs::create_dir_all(&config.config_dir).expect("a config dir");
    std::fs::write(std::path::Path::new(&config.config_dir).join("gate"), GATE).expect("a gate");
}

async fn herd() -> Herd {
    Herd::start_both(Role::Full, hub_config, |_| {}, |out| out).await
}

trait Hub {
    fn hub(&self) -> &Harness;
}

impl Hub for Herd {
    fn hub(&self) -> &Harness {
        &self.c.h
    }
}

impl Hub for Harness {
    fn hub(&self) -> &Harness {
        self
    }
}

/// One request at the hub's own socket, naming `host` the way a proxy in front of it would.
async fn at(
    herd: &impl Hub,
    host: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut stream = TcpStream::connect(herd.hub().origin.trim_start_matches("http://"))
        .await
        .expect("connect");
    let extra: String = headers.iter().map(|(n, v)| format!("{n}: {v}\r\n")).collect();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read");
    raw::parse(&raw)
}

async fn mint(herd: &impl Hub, token: &str, node: &str, port: u16) -> Reply {
    ask(herd, token, json!({ "node": node, "port": port })).await
}

async fn ask(herd: &impl Hub, token: &str, body: Value) -> Reply {
    let bearer = format!("Bearer {token}");
    raw::send(
        &herd.hub().origin,
        "POST",
        "/api/forward",
        &[("Authorization", &bearer), ("Content-Type", "application/json")],
        body.to_string().as_bytes(),
    )
    .await
}

struct Opened {
    host: String,
    cookie: String,
}

/// Walks the URL a mint named the way a browser would, after Caddy has taken the gate tail off.
async fn walk(herd: &impl Hub, minted: &Reply, headers: &[(&str, &str)]) -> (String, Reply) {
    assert_eq!(minted.status, 200, "{}", minted.text());
    let url = minted.json()["url"].as_str().expect("a url").to_string();
    let rest = url.strip_prefix("http://").expect("the origin's scheme");
    let (authority, path) = rest.split_once('/').expect("a path");
    let host = authority.split(':').next().expect("a host").to_string();
    let gated = format!("_gate/{GATE}/");
    let path = path
        .strip_prefix(&gated)
        .unwrap_or_else(|| panic!("the gate tail leads: {url}"));
    let landed = at(herd, &host, "GET", &format!("/{path}"), headers, "").await;
    assert_eq!(landed.status, 303, "{}", landed.text());
    (host, landed)
}

async fn open(herd: &impl Hub, token: &str, node: &str, port: u16) -> Opened {
    let minted = mint(herd, token, node, port).await;
    let (host, landed) = walk(herd, &minted, &[]).await;
    assert_eq!(landed.header("location"), Some("/"));
    let set = landed.header("set-cookie").expect("a session cookie").to_string();
    for attribute in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/", "Max-Age=86400"] {
        assert!(set.contains(attribute), "{set}");
    }
    assert!(!set.to_ascii_lowercase().contains("domain="), "host-only: {set}");
    Opened {
        host,
        cookie: set.split(';').next().expect("a pair").to_string(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peers_loopback_port_answers_at_its_own_host_through_the_hub() {
    let herd = herd().await;
    let port = dev_server().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let opened = open(&herd, &token, &herd.peer_id(), port).await;
    assert_eq!(opened.host, format!("{port}-peer.{DOMAIN}"));

    let cookies = format!("theirs=1; {}", opened.cookie);
    let reply = at(
        &herd,
        &opened.host,
        "GET",
        "/api/node?x=1",
        &[
            ("Cookie", &cookies),
            ("Origin", &format!("https://{}", opened.host)),
        ],
        "",
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let seen = reply.json();
    assert_eq!(
        seen["path"], "/api/node?x=1",
        "a forward host never reaches Kampr's own routes: {seen}"
    );
    assert_eq!(seen["host"], format!("localhost:{port}"));
    assert_eq!(seen["origin"], format!("http://localhost:{port}"));
    assert_eq!(seen["forwarded_host"], opened.host.as_str());
    assert_eq!(
        seen["cookie"], "theirs=1",
        "the session cookie stays on the hub: {seen}"
    );
    assert!(
        reply.header("content-security-policy").is_none(),
        "Kampr's CSP is not the dev server's"
    );

    let big = at(
        &herd,
        &opened.host,
        "GET",
        "/big",
        &[("Cookie", &opened.cookie)],
        "",
    )
    .await;
    assert_eq!(big.status, 200);
    assert!(
        big.body == crate::streaming::pattern(BIG),
        "{} bytes came back",
        big.body.len()
    );

    let moved = at(
        &herd,
        &opened.host,
        "GET",
        "/moved",
        &[("Cookie", &opened.cookie)],
        "",
    )
    .await;
    assert_eq!(moved.header("location"), Some("/next"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_lands_on_the_path_it_named_and_on_no_other_host() {
    let herd = herd().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let hub = herd.c.h.node.node_id().to_string();
    let cases = [
        ("/somedir", "/somedir", None),
        ("/somedir/?a=1&t=x#top", "/somedir/?a=1&t=x", Some("top")),
        (
            "/a%20b/%C3%A9%2Fc%3F?q=%26+%23",
            "/a%20b/%C3%A9%2Fc%3F?q=%26+%23",
            None,
        ),
        ("/?q=1", "/?q=1", None),
        ("/#/route?x=1", "/", Some("/route?x=1")),
        ("/café?q=é", "/caf%C3%A9?q=%C3%A9", None),
        ("//evil.example/x", "//evil.example/x", None),
        ("/\\evil.example/x", "//evil.example/x", None),
        (
            "/x?next=https://evil.example/",
            "/x?next=https://evil.example/",
            None,
        ),
    ];
    for node in [herd.peer_id(), hub] {
        let port = dev_server().await;
        let mut cookie = None;
        for (asked, reached, fragment) in cases {
            let minted = ask(
                &herd,
                &token,
                json!({ "node": node, "port": port, "path": asked }),
            )
            .await;
            let held: Vec<(&str, &str)> = cookie.as_deref().map(|c| ("Cookie", c)).into_iter().collect();
            let (host, landed) = walk(&herd, &minted, &held).await;
            let base = url::Url::parse(&format!("https://{host}/_kampr/open")).expect("a base");
            let went = base
                .join(landed.header("location").expect("a location"))
                .expect("a url");
            assert_eq!(went.host_str(), Some(host.as_str()), "{asked}");
            assert_eq!(went.fragment(), fragment, "{asked}");
            let set = landed.header("set-cookie").expect("a session cookie");
            let session = set.split(';').next().expect("a pair").to_string();
            let sent = &went[url::Position::BeforePath..url::Position::AfterQuery];
            let reply = at(&herd, &host, "GET", sent, &[("Cookie", &session)], "").await;
            assert_eq!(reply.json()["path"], reached, "{asked}");
            cookie = Some(session);
        }
    }
    for refused in [
        "",
        "somedir",
        "https://evil.example/",
        "\\\\evil.example",
        "/\t/evil.example",
        "/a\r\nSet-Cookie: a=b",
    ] {
        let body = json!({ "node": herd.peer_id(), "port": 5173, "path": refused });
        let reply = ask(&herd, &token, body).await;
        assert_eq!(reply.status, 400, "{refused:?}: {}", reply.text());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dev_server_that_speaks_https_is_reached_over_tls() {
    let herd = herd().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let hub = herd.c.h.node.node_id().to_string();
    for node in [herd.peer_id(), hub] {
        let port = tls_dev_server().await;
        let opened = open(&herd, &token, &node, port).await;
        for _ in 0..2 {
            let reply = at(
                &herd,
                &opened.host,
                "GET",
                "/page",
                &[
                    ("Cookie", &opened.cookie),
                    ("Origin", &format!("https://{}", opened.host)),
                ],
                "",
            )
            .await;
            assert_eq!(reply.status, 200, "{node}: {}", reply.text());
            let seen = reply.json();
            assert_eq!(seen["tls"], true, "{seen}");
            assert_eq!(seen["path"], "/page");
            assert_eq!(seen["origin"], format!("https://localhost:{port}"));
        }
        let moved = at(
            &herd,
            &opened.host,
            "GET",
            "/moved",
            &[("Cookie", &opened.cookie)],
            "",
        )
        .await;
        assert_eq!(moved.header("location"), Some("/next"), "{node}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_websocket_crosses_a_forward_both_ways() {
    let herd = herd().await;
    let port = dev_server().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let opened = open(&herd, &token, &herd.peer_id(), port).await;
    let stream = TcpStream::connect(herd.c.h.origin.trim_start_matches("http://"))
        .await
        .expect("connect");
    let mut request = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        format!("ws://{}/hmr", opened.host),
    )
    .unwrap();
    request
        .headers_mut()
        .insert("cookie", opened.cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::client_async(request, stream)
        .await
        .expect("an upgrade through the forward");
    for word in ["one", "two"] {
        ws.send(Message::text(word)).await.expect("sent");
        let back = tokio::time::timeout(std::time::Duration::from_secs(10), ws.next())
            .await
            .expect("an answer")
            .expect("open")
            .expect("a frame");
        assert_eq!(back.into_text().expect("text").as_str(), format!("echo {word}"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hubs_own_port_is_forwarded_without_a_link() {
    let herd = herd().await;
    let port = dev_server().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let hub = herd.c.h.node.node_id().to_string();
    let opened = open(&herd, &token, &hub, port).await;
    let reply = at(
        &herd,
        &opened.host,
        "GET",
        "/here",
        &[("Cookie", &opened.cookie)],
        "",
    )
    .await;
    assert_eq!(reply.json()["path"], "/here");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_bound_only_to_its_machines_lan_address_is_reached() {
    let herd = herd().await;
    let lan = *kampr_proc::addresses().first().expect("a LAN address");
    let port = dev_server_on(lan).await;
    let token = herd.c.h.token_for(Role::Full).await;
    let hub = herd.c.h.node.node_id().to_string();
    for node in [herd.peer_id(), hub] {
        let opened = open(&herd, &token, &node, port).await;
        let reply = at(
            &herd,
            &opened.host,
            "GET",
            "/lan",
            &[("Cookie", &opened.cookie)],
            "",
        )
        .await;
        assert_eq!(reply.status, 200, "{node}: {}", reply.text());
        assert_eq!(reply.json()["path"], "/lan", "{node}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_crosses_without_a_session_and_a_ticket_opens_once() {
    let herd = herd().await;
    let port = dev_server().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let host = format!("{port}-peer.{DOMAIN}");
    let bare = at(&herd, &host, "GET", "/", &[], "").await;
    assert_eq!(bare.status, 401, "{}", bare.text());
    let forged = at(&herd, &host, "GET", "/", &[("Cookie", "kampr_fwd=forged")], "").await;
    assert_eq!(forged.status, 401);

    let url = mint(&herd, &token, &herd.peer_id(), port).await.json()["url"]
        .as_str()
        .unwrap()
        .to_string();
    let open_path = url
        .split_once(&format!("_gate/{GATE}"))
        .expect("a tail")
        .1
        .to_string();
    let elsewhere = at(
        &herd,
        &format!("{}-peer.{DOMAIN}", port.wrapping_add(1)),
        "GET",
        &open_path,
        &[],
        "",
    )
    .await;
    assert_eq!(
        elsewhere.status, 401,
        "a ticket opens only the host it was minted for"
    );
    let first = at(&herd, &host, "GET", &open_path, &[], "").await;
    assert_eq!(first.status, 401, "a ticket tried on the wrong host is spent");

    let url = mint(&herd, &token, &herd.peer_id(), port).await.json()["url"]
        .as_str()
        .unwrap()
        .to_string();
    let open_path = url
        .split_once(&format!("_gate/{GATE}"))
        .expect("a tail")
        .1
        .to_string();
    assert_eq!(at(&herd, &host, "GET", &open_path, &[], "").await.status, 303);
    assert_eq!(
        at(&herd, &host, "GET", &open_path, &[], "").await.status,
        401,
        "one shot"
    );
}

/// Cookies sealed with the hub's own keys and dated in the past, since a test cannot wait 12 h.
#[tokio::test(flavor = "multi_thread")]
async fn a_half_spent_session_is_renewed_until_a_week_after_it_was_opened() {
    const HOUR: i64 = 60 * 60;
    let h = Harness::start_with(hub_config).await;
    let port = dev_server().await;
    let token = h.token_for(Role::Full).await;
    let hub = h.node.node_id().to_string();
    let opened = open(&h, &token, &hub, port).await;
    let now = kampr_auth::now();
    let cases = [
        ("half spent", now - 13 * HOUR, now - 13 * HOUR, 200, true),
        ("fresh", now - HOUR, now - HOUR, 200, false),
        (
            "opened a week ago",
            now - 7 * 24 * HOUR,
            now - 13 * HOUR,
            401,
            false,
        ),
    ];
    let mut sealed = Vec::new();
    let h = h
        .restart_with(|config| {
            hub_config(config);
            let seal = Seal::load(Some(
                &std::path::Path::new(&config.state_dir).join("forward-keys.json"),
            ));
            for (_, first, issued, _, _) in cases {
                let claims = Claims {
                    token_digest: kampr_auth::secret::digest(&token),
                    host: opened.host.clone(),
                    machine: hub.clone(),
                    port,
                    issued,
                    opened: first,
                };
                sealed.push(seal.sign(&claims).expect("sealed"));
            }
        })
        .await;
    for ((name, _, _, status, renews), cookie) in cases.into_iter().zip(sealed) {
        let cookie = format!("kampr_fwd={cookie}");
        let reply = at(&h, &opened.host, "GET", "/", &[("Cookie", &cookie)], "").await;
        assert_eq!(reply.status, status, "{name}: {}", reply.text());
        let set = reply.header("set-cookie").map(str::to_string);
        assert_eq!(set.is_some(), renews, "{name}: {set:?}");
        let Some(set) = set else { continue };
        assert!(set.contains("Max-Age=86400") && set.contains("HttpOnly"), "{set}");
        let fresh = set.split(';').next().expect("a pair").to_string();
        let again = at(&h, &opened.host, "GET", "/", &[("Cookie", &fresh)], "").await;
        assert_eq!(again.status, 200, "{name}: the renewed cookie");
        assert!(
            again.header("set-cookie").is_none(),
            "{name}: renewed once, not every request"
        );
    }
}

/// A release restarts the hub, and a phone that had a forward open must not have to tap it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_forward_outlives_a_hub_restart_and_opens_only_its_own_host() {
    let h = Harness::start_with(hub_config).await;
    let port = dev_server().await;
    let token = h.token_for(Role::Full).await;
    let hub = h.node.node_id().to_string();
    let opened = open(&h, &token, &hub, port).await;
    let h = h.restart_with(hub_config).await;
    assert_eq!(h.node.node_id(), hub, "the same hub");
    let reply = at(
        &h,
        &opened.host,
        "GET",
        "/after",
        &[("Cookie", &opened.cookie)],
        "",
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["path"], "/after");

    let other = format!(
        "{}-{}",
        port.wrapping_add(1),
        opened.host.split_once('-').expect("a label").1
    );
    let elsewhere = at(&h, &other, "GET", "/", &[("Cookie", &opened.cookie)], "").await;
    assert_eq!(
        elsewhere.status, 401,
        "a session opens only the host it was opened on"
    );

    let (pair, mac) = opened.cookie.rsplit_once('.').expect("a signed cookie");
    let flipped = if mac.starts_with('A') { "B" } else { "A" };
    let forged = format!("{pair}.{flipped}{}", &mac[1..]);
    let reply = at(&h, &opened.host, "GET", "/", &[("Cookie", &forged)], "").await;
    assert_eq!(reply.status, 401, "a cookie whose signature does not match");
}

#[tokio::test(flavor = "multi_thread")]
async fn revoking_the_device_ends_its_forward_on_the_next_request() {
    let herd = herd().await;
    let port = dev_server().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let opened = open(&herd, &token, &herd.peer_id(), port).await;
    assert_eq!(
        at(&herd, &opened.host, "GET", "/", &[("Cookie", &opened.cookie)], "")
            .await
            .status,
        200
    );
    assert!(
        herd.c
            .h
            .node
            .auth
            .store()
            .revoke_token(&token, kampr_auth::now())
            .await
            .expect("revoked")
    );
    assert_eq!(
        at(&herd, &opened.host, "GET", "/", &[("Cookie", &opened.cookie)], "")
            .await
            .status,
        401
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn minting_refuses_what_it_cannot_honour() {
    let herd = herd().await;
    let port = dev_server().await;
    let full = herd.c.h.token_for(Role::Full).await;
    let readonly = herd.c.h.token_for(Role::Readonly).await;
    let cases: [(&str, &str, u16, u16); 4] = [
        ("read-only device", &readonly, port, 403),
        ("unknown node", &full, port, 404),
        ("port zero", &full, 0, 400),
        ("a peer's port", &full, port, 200),
    ];
    for (name, token, port, status) in cases {
        let node = if name == "unknown node" {
            "01NOSUCHNODE".to_string()
        } else {
            herd.peer_id()
        };
        let reply = mint(&herd, token, &node, port).await;
        assert_eq!(reply.status, status, "{name}: {}", reply.text());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_with_no_forward_domain_mints_nothing() {
    let herd = Herd::start_both(Role::Full, |_| {}, |_| {}, |out| out).await;
    let token = herd.c.h.token_for(Role::Full).await;
    assert_eq!(mint(&herd, &token, &herd.peer_id(), 5173).await.status, 409);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_nothing_listens_on_is_a_bad_gateway() {
    let herd = herd().await;
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let token = herd.c.h.token_for(Role::Full).await;
    let opened = open(&herd, &token, &herd.peer_id(), free).await;
    let reply = at(&herd, &opened.host, "GET", "/", &[("Cookie", &opened.cookie)], "").await;
    assert_eq!(reply.status, 502, "{}", reply.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_says_the_hub_serves_forwards() {
    let herd = herd().await;
    let token = herd.c.h.token_for(Role::Full).await;
    let mut client = crate::paste_mesh::connect_at(&herd, token, "/ws").await;
    let hello: Value = client.reply("hello").await;
    assert_eq!(hello["caps"]["forward"], true, "{hello}");
}
