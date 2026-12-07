//! What a connection that never finishes its request costs the node.

use crate::limits::Harness;
use kampr_node::http;
use kampr_node::serving::{Serving, serve};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const SHORT: Serving = Serving {
    header_read: Duration::from_millis(300),
    body_idle: Duration::from_millis(300),
    connections: 2,
};

async fn served(serving: Serving) -> std::net::SocketAddr {
    let listener = http::bind("127.0.0.1:0".parse().unwrap()).expect("a port");
    let addr = listener.local_addr().expect("an address");
    let app = axum::Router::new()
        .route("/", axum::routing::get(|| async { "ok" }))
        .route("/echo", axum::routing::post(|body: String| async move { body }));
    tokio::spawn(async move {
        let _ = serve(listener, app, serving).await;
    });
    addr
}

/// Everything the node will say on this connection, and whether it hung up inside the window.
async fn hangs_up(stream: &mut TcpStream, within: Duration) -> Option<String> {
    let mut got = Vec::new();
    tokio::time::timeout(within, stream.read_to_end(&mut got))
        .await
        .ok()
        .map(|_| String::from_utf8_lossy(&got).into_owned())
}

#[tokio::test]
async fn a_request_whose_headers_never_finish_is_closed_after_the_header_timeout() {
    let addr = served(SHORT).await;
    let mut slow = TcpStream::connect(addr).await.expect("connect");
    slow.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nX-Slow: ")
        .await
        .expect("write");
    assert!(
        hangs_up(&mut slow, Duration::from_secs(3)).await.is_some(),
        "a half-sent header held its connection open past the timeout"
    );
}

#[tokio::test]
async fn a_body_that_stops_arriving_is_given_up_on_after_the_idle_timeout() {
    let addr = served(SHORT).await;
    let mut slow = TcpStream::connect(addr).await.expect("connect");
    slow.write_all(b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\nonly ten b")
        .await
        .expect("write");
    let answer = hangs_up(&mut slow, Duration::from_secs(3)).await;
    assert!(
        answer.as_deref().is_some_and(|a| !a.contains("200")),
        "a body that stalled was waited on for ever: {answer:?}"
    );
}

#[tokio::test]
async fn connections_past_the_cap_wait_until_one_closes() {
    let addr = served(Serving {
        header_read: Duration::from_secs(30),
        ..SHORT
    })
    .await;
    let mut held = Vec::new();
    for _ in 0..SHORT.connections {
        let mut stream = TcpStream::connect(addr).await.expect("connect");
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .expect("write");
        let mut buf = [0u8; 64];
        let n = stream.read(&mut buf).await.expect("an answer");
        assert!(String::from_utf8_lossy(&buf[..n]).contains("200"));
        held.push(stream);
    }
    let mut over = TcpStream::connect(addr).await.expect("the backlog takes it");
    over.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .expect("write");
    assert!(
        hangs_up(&mut over, Duration::from_millis(500)).await.is_none(),
        "a connection past the cap was served"
    );
    held.pop();
    let answer = hangs_up(&mut over, Duration::from_secs(3)).await;
    assert!(
        answer.as_deref().is_some_and(|a| a.contains("200")),
        "the waiting connection was not served once a slot freed: {answer:?}"
    );
}

#[tokio::test]
async fn a_node_bound_to_a_public_address_without_tls_refuses_to_start() {
    let h = Harness::start(|c| c.server.bind = "203.0.113.5:8790".into()).await;
    let refused = tokio::time::timeout(Duration::from_secs(10), http::serve(h.node.clone()))
        .await
        .expect("it returns rather than serving");
    let error = format!("{:#}", refused.expect_err("cleartext on a public address"));
    assert!(error.contains("allow_cleartext"), "{error}");
}
