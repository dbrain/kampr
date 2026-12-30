//! A port on a machine in the herd, reached through the node this client is connected to (docs/31).

use crate::http::Api;
use crate::pair::PairError;
use crate::resolve::Session;
use kampr_core::wire::{ListenPort, NodeEntry};
use reqwest::Method;
use serde_json::json;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(15);
const LOOPBACK: [&str; 4] = ["localhost", "127.0.0.1", "[::1]", "0.0.0.0"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub node: String,
    pub port: u16,
    /// The path, query and fragment to land on, as the link had them.
    pub path: String,
}

impl Target {
    pub fn front_page(node: impl Into<String>, port: u16) -> Self {
        Self {
            node: node.into(),
            port,
            path: "/".into(),
        }
    }
}

/// The address the node minted. It carries a one-shot ticket good for a minute, so it is opened
/// straight away and never kept.
pub async fn open(session: &Session, target: &Target) -> Result<String, PairError> {
    let api = Api::new(session, TIMEOUT)?;
    let asked = json!({ "node": target.node, "port": target.port, "path": target.path });
    let answer = api
        .json(api.request(Method::POST, "/api/forward").json(&asked))
        .await?;
    match answer["url"].as_str().filter(|url| !url.is_empty()) {
        Some(url) => Ok(url.to_string()),
        None => Err(PairError::Refused(
            session.origin.clone(),
            format!("it gave no address for port {}", target.port),
        )),
    }
}

/// What a machine listens on that a forward can carry, lowest first.
pub fn ports(node: &NodeEntry) -> Vec<ListenPort> {
    let mut ports: Vec<_> = node.ports.iter().flatten().cloned().collect();
    ports.retain(|p| p.web != Some(false));
    ports.sort_by_key(|p| p.port);
    ports
}

/// The port a printed link names: loopback on the machine that printed it, or a machine's own
/// address wherever it was printed. `None` is a link to open as it is.
pub fn target(link: &str, printed_on: &str, nodes: &[NodeEntry]) -> Option<Target> {
    let (scheme, rest) = link.split_once("://")?;
    if !["http", "https"].contains(&scheme.to_ascii_lowercase().as_str()) {
        return None;
    }
    let (host, port) = authority(rest);
    let port = port?.parse().ok().filter(|port| *port > 0)?;
    let node = match LOOPBACK.contains(&host.as_str()) {
        true => printed_on.to_string(),
        false => {
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            let holds = |n: &&NodeEntry| n.addrs.iter().flatten().any(|a| a.eq_ignore_ascii_case(bare));
            nodes.iter().find(holds)?.id.clone()
        }
    };
    let tail = &rest[rest.find(['/', '?', '#']).unwrap_or(rest.len())..];
    let path = match tail.starts_with('/') {
        true => tail.to_string(),
        false => format!("/{tail}"),
    };
    Some(Target { node, port, path })
}

/// Reaching a node over loopback puts this client on the machine that node calls local.
pub fn runs_on(origin: &str, node: &NodeEntry) -> bool {
    let rest = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    node.kind == "local" && LOOPBACK.contains(&authority(rest).0.as_str())
}

fn authority(rest: &str) -> (String, Option<&str>) {
    let whole = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let whole = whole.rsplit('@').next().unwrap_or_default();
    let end = match whole.strip_prefix('[').and_then(|v6| v6.find(']')) {
        Some(close) => close + 2,
        None => whole.find(':').unwrap_or(whole.len()),
    };
    let port = whole[end..].strip_prefix(':');
    (whole[..end].to_ascii_lowercase(), port)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes() -> Vec<NodeEntry> {
        serde_json::from_value(json!([
            { "id": "A", "name": "comingclean", "kind": "local", "online": true, "addrs": ["192.168.1.6"] },
            { "id": "B", "name": "haymaker", "kind": "peer", "online": true, "addrs": ["192.168.1.9", "fd00::9"],
              "ports": [{ "port": 8080 }, { "port": 5432, "web": false }, { "port": 3000, "web": true }] },
        ]))
        .expect("nodes")
    }

    #[test]
    fn a_link_names_a_port_on_a_machine_of_the_herd_or_nothing() {
        for (link, want) in [
            ("http://localhost:5173/", Some(("B", 5173, "/"))),
            ("http://localhost:5173", Some(("B", 5173, "/"))),
            (
                "https://LOCALHOST:8443/a%2Fb/?x=1&u=http://c/#top",
                Some(("B", 8443, "/a%2Fb/?x=1&u=http://c/#top")),
            ),
            ("http://localhost:5173#/route", Some(("B", 5173, "/#/route"))),
            ("http://[::1]:8080/", Some(("B", 8080, "/"))),
            ("http://0.0.0.0:4321?q", Some(("B", 4321, "/?q"))),
            ("http://user@localhost:9000/", Some(("B", 9000, "/"))),
            ("https://192.168.1.6:8008/somedir", Some(("A", 8008, "/somedir"))),
            ("https://[fd00::9]:8443/", Some(("B", 8443, "/"))),
            ("http://localhost/", None),
            ("http://localhost:/", None),
            ("http://localhost:0/", None),
            ("http://localhost:70000/", None),
            ("http://localhost:51x3/", None),
            ("http://localhost.example.com:5173/", None),
            ("http://192.168.1.7:5173/", None),
            ("ftp://localhost:21/", None),
            ("localhost:5173", None),
        ] {
            let got = target(link, "B", &nodes());
            let got = got.as_ref().map(|t| (t.node.as_str(), t.port, t.path.as_str()));
            assert_eq!(got, want, "{link}");
        }
    }

    #[test]
    fn this_client_is_on_a_machine_only_over_loopback_to_the_local_one() {
        let nodes = nodes();
        for (origin, node, here) in [
            ("http://127.0.0.1:8790", 0, true),
            ("http://localhost:8790", 0, true),
            ("http://[::1]:8790", 0, true),
            ("http://127.0.0.1:8790", 1, false),
            ("https://kampr.example.com", 0, false),
            ("http://192.168.1.6:8790", 0, false),
        ] {
            assert_eq!(runs_on(origin, &nodes[node]), here, "{origin} {node}");
        }
    }

    #[test]
    fn a_port_that_speaks_no_http_is_not_offered() {
        let ports: Vec<u16> = ports(&nodes()[1]).iter().map(|p| p.port).collect();
        assert_eq!(ports, [3000, 8080]);
    }
}
