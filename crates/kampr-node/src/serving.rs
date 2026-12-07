//! The accept loop under every HTTP surface the node serves, plain or TLS.
//!
//! A stranger who opens connections and never finishes a request costs a socket, a task and a
//! file descriptor each, for as long as the node waits, so nothing here waits for ever: a header
//! has `header_read` to arrive, a body may go quiet for `body_idle`, a TLS handshake gets the
//! header's budget, and past `connections` the node stops accepting until one closes.

use anyhow::{Context, Result};
use axum::Router;
use axum::extract::{ConnectInfo, Request};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;
use tower_http::timeout::TimeoutBody;

#[derive(Debug, Clone, Copy)]
pub struct Serving {
    pub header_read: Duration,
    pub body_idle: Duration,
    pub connections: usize,
}

impl Default for Serving {
    fn default() -> Self {
        Self {
            header_read: Duration::from_secs(10),
            body_idle: Duration::from_secs(30),
            connections: 1024,
        }
    }
}

pub async fn serve(listener: TcpListener, app: Router, serving: Serving) -> std::io::Result<()> {
    serve_with(listener, app, serving, None).await
}

pub async fn serve_tls(
    listener: TcpListener,
    app: Router,
    serving: Serving,
    tls: TlsAcceptor,
) -> std::io::Result<()> {
    serve_with(listener, app, serving, Some(tls)).await
}

async fn serve_with(
    listener: TcpListener,
    app: Router,
    serving: Serving,
    tls: Option<TlsAcceptor>,
) -> std::io::Result<()> {
    let permits = Arc::new(Semaphore::new(serving.connections));
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(serving.header_read);
    builder.http2().timer(TokioTimer::new());
    let builder = Arc::new(builder);
    loop {
        let Ok(permit) = permits.clone().acquire_owned().await else {
            return Ok(());
        };
        let (tcp, addr) = match accept(&listener).await {
            Ok(accepted) => accepted,
            Err(e) => {
                // EMFILE and friends: accepting again at once spins on the same error.
                tracing::warn!(error = %e, "accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let (app, builder, tls) = (app.clone(), builder.clone(), tls.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let body_idle = serving.body_idle;
            let service = TowerToHyperService::new(tower::service_fn(
                move |mut request: Request<hyper::body::Incoming>| {
                    request.extensions_mut().insert(ConnectInfo(addr));
                    // Idle per frame, not a deadline on the whole body: an upload of a large file
                    // keeps arriving, and a dribbled one stops.
                    let request =
                        request.map(|body| axum::body::Body::new(TimeoutBody::new(body_idle, body)));
                    app.clone().oneshot(request)
                },
            ));
            let _ = match tls {
                None => {
                    builder
                        .serve_connection_with_upgrades(TokioIo::new(tcp), service)
                        .await
                }
                Some(tls) => match tokio::time::timeout(serving.header_read, tls.accept(tcp)).await {
                    Ok(Ok(stream)) => {
                        builder
                            .serve_connection_with_upgrades(TokioIo::new(stream), service)
                            .await
                    }
                    _ => return,
                },
            };
        });
    }
}

/// Every socket the node accepts carries keystrokes one way and their echo the other, a few dozen
/// bytes at a time — and with Nagle on, a small frame written while the last one is unacknowledged
/// waits for that ACK, which a peer delaying its ACKs holds for up to 40 ms.
pub async fn accept(listener: &TcpListener) -> std::io::Result<(TcpStream, SocketAddr)> {
    let (tcp, addr) = listener.accept().await?;
    if let Err(e) = tcp.set_nodelay(true) {
        tracing::warn!(error = %e, "TCP_NODELAY refused; this connection's small frames can wait on ACKs");
    }
    Ok((tcp, addr))
}

pub fn tls_acceptor(cert: &Path, key: &Path) -> Result<TlsAcceptor> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let _ = rustls::crypto::ring::default_provider().install_default();
    let chain = CertificateDer::pem_file_iter(cert)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .with_context(|| format!("reading {}", cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(key).with_context(|| format!("reading {}", key.display()))?;
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .context("pairing the certificate with its key")?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// Each connection the cap admits is a descriptor, and a soft limit of 1024 — the default most
/// service managers start a process with — runs out before the cap does.
pub fn raise_open_files() {
    use rustix::process::{Resource, getrlimit, setrlimit};
    let mut limit = getrlimit(Resource::Nofile);
    // macOS refuses a soft limit above OPEN_MAX whatever the hard limit says.
    #[cfg(target_os = "macos")]
    let hard = Some(limit.maximum.map_or(10_240, |m| m.min(10_240)));
    #[cfg(not(target_os = "macos"))]
    let hard = limit.maximum;
    if limit.current == hard {
        return;
    }
    limit.current = hard;
    if let Err(e) = setrlimit(Resource::Nofile, limit) {
        tracing::warn!(error = %e, "could not raise the open-file limit");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_keystroke_s_answer_leaves_the_node_the_moment_it_is_written() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let _client = TcpStream::connect(addr).await.expect("connect");
        let (accepted, _) = accept(&listener).await.expect("accept");
        assert!(
            accepted.nodelay().expect("getsockopt"),
            "Nagle is on, so a small frame written while the last is unacknowledged waits for the ACK"
        );
    }

    #[test]
    fn the_open_file_limit_is_raised_to_what_the_host_allows() {
        use rustix::process::{Resource, getrlimit, setrlimit};
        let mut limit = getrlimit(Resource::Nofile);
        let hard = limit.maximum;
        limit.current = Some(256);
        setrlimit(Resource::Nofile, limit).expect("lowering is always allowed");
        raise_open_files();
        let raised = getrlimit(Resource::Nofile).current;
        #[cfg(not(target_os = "macos"))]
        assert_eq!(raised, hard);
        #[cfg(target_os = "macos")]
        assert!(raised > Some(256), "{raised:?} against {hard:?}");
    }
}
