use crate::http::Address;
use kampr_mesh::dial::GATE_HEADER;
use kampr_mesh::ws::{self, ConnectError, HttpRequestBuilder};
use reqwest::header::HeaderValue;
use std::time::Duration;

pub type Socket = ws::ClientSocket;

/// The exact spelling the node resolves a token from, and the only one it accepts.
const TOKEN_PROTOCOL: &str = "kampr.token.";

#[derive(Debug, thiserror::Error)]
pub enum DialError {
    #[error("connecting to {0}: timed out")]
    Timeout(String),
    #[error("connecting to {0}: {1}")]
    Connect(String, String),
    #[error("{0} is not a URL this client can dial: {1}")]
    Url(String, String),
    /// The node answered and said no to the token: revoked, expired, or minted by a node that has
    /// since been reset. Retrying the same token cannot fix it.
    #[error("{0} no longer accepts this device")]
    Refused(String),
    /// A node always has a `/ws`, so a 404 is a proxy's: a gate that was sent no secret, or an old
    /// one.
    #[error("{0} answered 404: its gate wants a secret this device lacks. Pair again with the unlock link")]
    Gated(String),
}

/// `ws://host:port/ws` from the origin the node published. A `wss` or `ws` origin is taken as
/// already being one, so whatever `kampr status` printed can be pasted in.
pub fn ws_url(origin: &str) -> String {
    let trimmed = origin.trim().trim_end_matches('/');
    let (scheme, rest) = match trimmed.split_once("://") {
        Some(("https", rest)) | Some(("wss", rest)) => ("wss", rest),
        Some(("http", rest)) | Some(("ws", rest)) => ("ws", rest),
        Some((_, rest)) => ("wss", rest),
        None => ("ws", trimmed),
    };
    match rest.ends_with("/ws") {
        true => format!("{scheme}://{rest}"),
        false => format!("{scheme}://{rest}/ws"),
    }
}

/// One authenticated socket.
///
/// **The token rides in the subprotocol and nowhere else.** A browser cannot set a header on a
/// WebSocket handshake, so the node reads `kampr.token.<token>` off `Sec-WebSocket-Protocol` and
/// echoes it back verbatim; any other spelling fails the handshake rather than falling back to
/// something that works.
///
/// `label` names this socket's session to the node, for an agent grant whose one device serves
/// every agent on its machine (docs/28).
pub async fn connect(
    address: &Address,
    token: &str,
    label: Option<&str>,
    timeout: Duration,
) -> Result<Socket, DialError> {
    let origin = address.origin.as_str();
    let url = socket_url(origin, label);
    let protocol = HeaderValue::from_str(&format!("{TOKEN_PROTOCOL}{token}"))
        .map_err(|_| DialError::Url(url.clone(), "the token is not a header value".into()))?;
    let mut request = HttpRequestBuilder::new().header("sec-websocket-protocol", protocol);
    if let Some(gate) = &address.gate {
        request = request.header(GATE_HEADER, gate);
    }
    // A node's frames are read here the way a hub reads a peer's, scrollback documents included.
    ws::connect(&url, request, kampr_mesh::MAX_MESSAGE_BYTES, timeout)
        .await
        .map_err(|e| match e {
            ConnectError::Timeout => DialError::Timeout(url.clone()),
            ConnectError::Status(401) => DialError::Refused(origin.trim_end_matches('/').to_string()),
            ConnectError::Status(404) => DialError::Gated(origin.trim_end_matches('/').to_string()),
            ConnectError::Url(e) => DialError::Url(url.clone(), e),
            e => DialError::Connect(url.clone(), e.to_string()),
        })
}

fn socket_url(origin: &str, label: Option<&str>) -> String {
    let url = ws_url(origin);
    match label {
        Some(label) => format!(
            "{url}?session={}",
            url::form_urlencoded::byte_serialize(label.as_bytes()).collect::<String>()
        ),
        None => url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_rides_in_the_query_escaped() {
        assert_eq!(
            socket_url("https://kampr.example.com", Some("~/dev/a b&c")),
            "wss://kampr.example.com/ws?session=%7E%2Fdev%2Fa+b%26c"
        );
        assert_eq!(
            socket_url("https://kampr.example.com", None),
            "wss://kampr.example.com/ws"
        );
    }

    #[test]
    fn every_spelling_of_an_origin_becomes_one_socket_url() {
        for input in [
            "https://kampr.example.com",
            "https://kampr.example.com/",
            "wss://kampr.example.com/ws",
        ] {
            assert_eq!(ws_url(input), "wss://kampr.example.com/ws", "{input}");
        }
        assert_eq!(ws_url("http://127.0.0.1:8790"), "ws://127.0.0.1:8790/ws");
    }
}
