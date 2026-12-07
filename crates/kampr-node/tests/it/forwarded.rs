//! Which address a request is keyed on, and when a proxy's word for it is taken.

use crate::limits::Harness;
use kampr_node::Config;
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PROXY: &str = "127.0.0.2";

async fn trusting_the_proxy() -> Harness {
    Harness::start(|c: &mut Config| c.server.trust_proxy = vec![PROXY.parse().unwrap()]).await
}

/// A wrong pairing code sent from `source`, claiming to be from `forwarded`. The status line.
async fn guess(h: &Harness, source: &str, forwarded: &str) -> String {
    let origin: SocketAddr = h
        .origin
        .trim_start_matches("http://")
        .parse()
        .expect("an address");
    let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
    socket
        .bind(SocketAddr::new(source.parse::<IpAddr>().unwrap(), 0))
        .expect("loopback has every 127/8 address on Linux");
    let mut stream = socket.connect(origin).await.expect("connect");
    let body = json!({ "code": "ZZZZ-ZZZZ", "device_name": "guess" }).to_string();
    let request = format!(
        "POST /auth/pair HTTP/1.1\r\nHost: {origin}\r\nContent-Type: application/json\r\n\
         X-Forwarded-For: {forwarded}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    String::from_utf8_lossy(&response)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

async fn limited(h: &Harness, source: &str, forwarded: impl Fn(u32) -> String) -> bool {
    for n in 0..16 {
        if guess(h, source, &forwarded(n)).await.contains("429") {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_forwarded_for_from_an_address_not_on_the_list_is_ignored() {
    let h = trusting_the_proxy().await;
    assert!(
        limited(&h, "127.0.0.1", |n| format!("10.0.0.{n}")).await,
        "a client that is not the proxy bought a fresh rate-limit bucket per forged header"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_forwarded_for_from_the_listed_proxy_is_believed() {
    let h = trusting_the_proxy().await;
    assert!(
        !limited(&h, PROXY, |n| format!("10.0.0.{n}")).await,
        "every client behind the proxy shared one bucket"
    );
    assert!(
        limited(&h, PROXY, |_| "198.51.100.7".into()).await,
        "the client the proxy named was never limited"
    );
}

const OUTER: &str = "10.0.0.145";

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn behind_two_listed_proxies_the_client_is_the_nearest_address_neither_wrote() {
    let h = Harness::start(|c: &mut Config| {
        c.server.trust_proxy = vec![PROXY.parse().unwrap(), OUTER.parse().unwrap()];
    })
    .await;
    assert!(
        !limited(&h, PROXY, |n| format!("198.51.100.{n}, {OUTER}")).await,
        "every client behind the outer proxy shared its bucket"
    );
    assert!(
        limited(&h, PROXY, |n| format!("10.9.9.{n}, 203.0.113.9, {OUTER}")).await,
        "an entry the client wrote itself, left of the one the outer proxy wrote, bought a fresh bucket"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn every_address_in_one_ipv6_slash_64_shares_a_bucket() {
    let h = trusting_the_proxy().await;
    assert!(
        limited(&h, PROXY, |n| format!("2001:db8:0:1::{:x}", n + 1)).await,
        "a client rotating through its own /64 bought a fresh bucket per address"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn the_node_remembers_which_address_its_last_proxied_request_came_from() {
    let h = Harness::start(|_| {}).await;
    guess(&h, PROXY, "198.51.100.7").await;
    let seen = Config::proxied_from(&h.node.state_dir);
    for _ in 0..50 {
        if std::fs::read_to_string(&seen).is_ok_and(|s| s.trim() == PROXY) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never named {PROXY}", seen.display());
}
