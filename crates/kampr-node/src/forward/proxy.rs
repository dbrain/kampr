//! One request on a forward host, carried to the dev server and back (docs/31 §4).

use crate::state::Node;
use axum::body::Body;
use axum::http::header::{COOKIE, HOST, LOCATION, ORIGIN};
use axum::http::{HeaderValue, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite};

pub const SESSION_COOKIE: &str = "kampr_fwd";

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

async fn connect(node: &Node, machine: &str, port: u16) -> Result<Box<dyn Stream>, String> {
    if machine == node.node_id() {
        return local(port).await.map(|s| Box::new(s) as Box<dyn Stream>);
    }
    node.peers
        .forward(machine, port)
        .await
        .map(|s| Box::new(s) as Box<dyn Stream>)
        .map_err(|e| e.to_string())
}

/// `localhost` may be either family, and a dev server usually binds only one of them.
pub async fn local(port: u16) -> Result<tokio::net::TcpStream, String> {
    let mut last = String::new();
    for addr in [format!("127.0.0.1:{port}"), format!("[::1]:{port}")] {
        match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            tokio::net::TcpStream::connect(&addr),
        )
        .await
        {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "timed out".into(),
        }
    }
    Err(last)
}

pub fn without_session(cookies: &str) -> String {
    cookies
        .split(';')
        .map(str::trim)
        .filter(|c| {
            !c.is_empty()
                && c.split_once('=')
                    .is_none_or(|(name, _)| name.trim() != SESSION_COOKIE)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn rewrite(request: &mut Request<Body>, host: &str, port: u16, tls: bool) {
    let local = format!("localhost:{port}");
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_string();
    *request.uri_mut() = Uri::try_from(path).unwrap_or_else(|_| Uri::from_static("/"));
    *request.version_mut() = axum::http::Version::HTTP_11;
    let headers = request.headers_mut();
    headers.insert(
        HOST,
        HeaderValue::from_str(&local).expect("a port is a header value"),
    );
    if headers.contains_key(ORIGIN) {
        headers.insert(
            ORIGIN,
            HeaderValue::from_str(&format!("{}://{local}", if tls { "https" } else { "http" }))
                .expect("a header value"),
        );
    }
    let cookies: Vec<String> = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(without_session)
        .filter(|c| !c.is_empty())
        .collect();
    headers.remove(COOKIE);
    if !cookies.is_empty()
        && let Ok(value) = HeaderValue::from_str(&cookies.join("; "))
    {
        headers.insert(COOKIE, value);
    }
    headers.remove("x-kampr-gate");
    if let Ok(value) = HeaderValue::from_str(host) {
        headers.insert("x-forwarded-host", value);
    }
    headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
}

fn relative(location: &str, port: u16) -> Option<String> {
    let hosts = ["localhost", "127.0.0.1", "[::1]"];
    let mut origins = ["http", "https"]
        .iter()
        .flat_map(|scheme| hosts.iter().map(move |h| format!("{scheme}://{h}:{port}")));
    origins.find_map(|origin| {
        let rest = location.strip_prefix(&origin)?;
        Some(if rest.is_empty() {
            "/".to_string()
        } else {
            rest.to_string()
        })
    })
}

fn bad_gateway(why: &str) -> Response<Body> {
    tracing::debug!(%why, "a forward could not reach its port");
    Response::builder()
        .status(StatusCode::BAD_GATEWAY)
        .header("cache-control", "no-store")
        .header("content-type", "text/plain; charset=utf-8")
        .body(Body::from(format!("Nothing answered on that port: {why}\n")))
        .expect("a static response")
}

pub async fn proxy(
    node: &Node,
    machine: &str,
    port: u16,
    host: &str,
    mut request: Request<Body>,
) -> Response<Body> {
    let schemes = &node.forwards.schemes;
    let failed = |why: &str| {
        schemes.forget(machine, port);
        bad_gateway(why)
    };
    let tls = match schemes.known(machine, port) {
        Some(tls) => tls,
        None => {
            let probe = match connect(node, machine, port).await {
                Ok(stream) => stream,
                Err(why) => return bad_gateway(&why),
            };
            let tls = super::tls::speaks_tls(probe, port).await;
            schemes.learn(machine, port, tls);
            tls
        }
    };
    let stream = match connect(node, machine, port).await {
        Ok(stream) => stream,
        Err(why) => return failed(&why),
    };
    let stream: Box<dyn Stream> = match tls {
        false => stream,
        true => match super::tls::wrap(stream).await {
            Ok(stream) => Box::new(stream),
            Err(e) => return failed(&format!("TLS: {e}")),
        },
    };
    let (mut sender, connection) = match hyper::client::conn::http1::handshake(TokioIo::new(stream)).await {
        Ok(pair) => pair,
        Err(e) => return failed(&e.to_string()),
    };
    tokio::spawn(async move {
        let _ = connection.with_upgrades().await;
    });
    let upgrading = request
        .headers()
        .contains_key(axum::http::header::UPGRADE)
        .then(|| hyper::upgrade::on(&mut request));
    rewrite(&mut request, host, port, tls);
    let mut response = match sender.send_request(request).await {
        Ok(response) => response,
        Err(e) => return failed(&e.to_string()),
    };
    if let Some(location) = response
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|l| relative(l, port))
        && let Ok(value) = HeaderValue::from_str(&location)
    {
        response.headers_mut().insert(LOCATION, value);
    }
    if response.status() == StatusCode::SWITCHING_PROTOCOLS
        && let Some(client) = upgrading
    {
        let server = hyper::upgrade::on(&mut response);
        tokio::spawn(async move {
            let (Ok(client), Ok(server)) = tokio::join!(client, server) else {
                return;
            };
            let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(client), &mut TokioIo::new(server)).await;
        });
    }
    response.map(Body::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_cookie_never_leaves_the_hub() {
        let cases = [
            ("kampr_fwd=abc", ""),
            ("a=1; kampr_fwd=abc; b=2", "a=1; b=2"),
            ("kampr_fwd_other=1", "kampr_fwd_other=1"),
            (" a=1 ;kampr_fwd=x", "a=1"),
        ];
        for (sent, kept) in cases {
            assert_eq!(without_session(sent), kept, "{sent}");
        }
    }

    #[test]
    fn a_redirect_to_the_dev_servers_own_address_stays_on_the_forward() {
        assert_eq!(
            relative("http://localhost:5173/a?b", 5173).as_deref(),
            Some("/a?b")
        );
        assert_eq!(relative("http://127.0.0.1:5173", 5173).as_deref(), Some("/"));
        assert_eq!(relative("https://localhost:5173/x", 5173).as_deref(), Some("/x"));
        assert_eq!(relative("http://localhost:5174/a", 5173), None);
        assert_eq!(relative("https://example.com/", 5173), None);
    }
}
