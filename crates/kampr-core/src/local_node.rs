//! The part of a node's `config.toml` that a client on the same machine reads to reach it: who it
//! is, where it listens, and where its device store is. The node's own `Config` is built from
//! these same types, so the two halves cannot read the file differently.

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 8790;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    /// Loopback by default (P3.11). Kampr access is unrestricted code execution on this host, so
    /// reaching the LAN is a decision the operator makes with `kampr init --bind`, not one the
    /// default makes for them.
    pub bind: String,
    /// The one URL clients are expected to use. Empty means "work it out from the bind address"
    /// — fine for Tier 0, but a passkey is registered against an origin and a changed origin
    /// invalidates it, so anything above Tier 0 must set this explicitly.
    pub origin: String,
    pub extra_origins: Vec<String>,
    /// The proxies whose `X-Forwarded-For` is believed, by the address the node sees them
    /// connect from. Anyone else who reaches the node directly can forge the header.
    #[serde(deserialize_with = "proxy_addresses")]
    pub trust_proxy: Vec<IpAddr>,
    /// Serve without TLS on a public address. Every keystroke crosses the internet in the clear.
    pub allow_cleartext: bool,
    pub tls: Tls,
}

fn proxy_addresses<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<IpAddr>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        List(Vec<IpAddr>),
        Flag(bool),
        Other(serde::de::IgnoredAny),
    }
    match Raw::deserialize(d)? {
        Raw::List(list) => Ok(list),
        // Every config `kampr init` wrote before the list says `trust_proxy = false`; refusing it
        // would stop every node in a fleet on update. `true` named no proxy, so it cannot carry over.
        Raw::Flag(false) => Ok(Vec::new()),
        Raw::Flag(true) | Raw::Other(_) => Err(serde::de::Error::custom(
            "trust_proxy is the list of proxy addresses whose X-Forwarded-For is believed, \
             e.g. trust_proxy = [\"192.168.1.6\"]",
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cleartext {
    Fine,
    Warn(String),
    Refuse(String),
}

impl Default for Server {
    fn default() -> Self {
        Self {
            bind: format!("127.0.0.1:{DEFAULT_PORT}"),
            origin: String::new(),
            extra_origins: Vec::new(),
            trust_proxy: Vec::new(),
            allow_cleartext: false,
            tls: Tls::default(),
        }
    }
}

impl Server {
    pub fn exposed(&self) -> bool {
        self.bind_addr().is_ok_and(|addr| !addr.ip().is_loopback())
    }

    pub fn bind_addr(&self) -> Result<SocketAddr, std::net::AddrParseError> {
        self.bind.parse()
    }

    pub fn cleartext(&self) -> Cleartext {
        let Ok(addr) = self.bind_addr() else {
            return Cleartext::Fine;
        };
        let ip = addr.ip().to_canonical();
        if self.tls.enabled || ip.is_loopback() || on_lan(ip) {
            return Cleartext::Fine;
        }
        if ip.is_unspecified() {
            return match self.public_origin() {
                Some(host) => Cleartext::Warn(format!(
                    "binding every interface without TLS while the origin names {host}: anything \
                     that reaches this port directly, rather than through the proxy, talks in the clear"
                )),
                None => Cleartext::Fine,
            };
        }
        if self.allow_cleartext {
            return Cleartext::Warn(format!(
                "serving cleartext on the public address {ip} because allow_cleartext is set"
            ));
        }
        Cleartext::Refuse(format!(
            "refusing to serve cleartext on the public address {ip}: every keystroke and token \
             would cross the internet readable. Set server.tls, bind a private address behind a \
             proxy, or set server.allow_cleartext = true"
        ))
    }

    /// The host of an explicit `https` origin that names a hostname rather than an address.
    pub fn public_origin(&self) -> Option<&str> {
        let rest = self.origin.trim().strip_prefix("https://")?;
        let authority = rest.split('/').next().unwrap_or_default();
        let host = authority.rsplit_once(':').map_or(authority, |(host, _)| host);
        let named = !host.is_empty()
            && !host.starts_with('[')
            && host.parse::<IpAddr>().is_err()
            && host != "localhost";
        named.then_some(host)
    }

    pub fn scheme(&self) -> &'static str {
        if self.tls.enabled { "https" } else { "http" }
    }

    /// Explicit configuration wins; otherwise the host comes from the bind address, with a
    /// wildcard bind resolved to this machine's LAN address rather than `0.0.0.0`.
    pub fn origin(&self) -> String {
        if !self.origin.is_empty() {
            return self.origin.trim_end_matches('/').to_string();
        }
        let (host, port) = match self.bind_addr() {
            Ok(addr) => (visible_host(addr.ip()), addr.port()),
            Err(_) => ("127.0.0.1".to_string(), DEFAULT_PORT),
        };
        format!("{}://{host}:{port}", self.scheme())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tls {
    pub enabled: bool,
    pub cert: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Auth {
    /// Overrides the RP ID derived from the origin — for a node behind a proxy whose public
    /// hostname differs from the one it binds. Ignored when the origin cannot do passkeys at all.
    pub rp_id: String,
    pub token_days: u64,
    pub pairing_ttl_secs: u64,
    pub audit: bool,
}

impl Default for Auth {
    fn default() -> Self {
        Self {
            rp_id: String::new(),
            token_days: 30,
            pairing_ttl_secs: 600,
            audit: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct LocalNode {
    pub node_id: String,
    pub node_name: String,
    #[serde(default)]
    pub state_dir: String,
    #[serde(default)]
    pub server: Server,
    #[serde(default)]
    pub auth: Auth,
}

#[derive(Debug, thiserror::Error)]
pub enum LocalNodeError {
    #[error("reading {0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("parsing {0}: {1}")]
    Parse(PathBuf, toml::de::Error),
}

impl LocalNode {
    pub fn load(config_dir: &Path) -> Result<Self, LocalNodeError> {
        let path = config_path(config_dir);
        let text = std::fs::read_to_string(&path).map_err(|e| LocalNodeError::Io(path.clone(), e))?;
        toml::from_str(&text).map_err(|e| LocalNodeError::Parse(path, e))
    }

    pub fn origin(&self) -> String {
        self.server.origin()
    }

    pub fn resolve_state_dir(&self, explicit: Option<&Path>) -> PathBuf {
        resolve_state_dir(&self.state_dir, explicit)
    }
}

pub fn config_path(config_dir: &Path) -> PathBuf {
    config_dir.join("config.toml")
}

pub fn state_db(state_dir: &Path) -> PathBuf {
    state_dir.join("kampr.db")
}

pub fn audit_path(state_dir: &Path) -> PathBuf {
    state_dir.join("audit.jsonl")
}

/// The explicit argument wins, then what `kampr init` recorded, then the XDG default.
pub fn resolve_state_dir(recorded: &str, explicit: Option<&Path>) -> PathBuf {
    explicit
        .map(Path::to_path_buf)
        .or_else(|| (!recorded.is_empty()).then(|| PathBuf::from(recorded)))
        .unwrap_or_else(default_state_dir)
}

pub fn default_config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("kampr")
}

pub fn default_state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("kampr")
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(fallback)
    })
}

/// RFC 1918, CGNAT (Tailscale), link-local and IPv6 unique-local: an address only a nearby
/// network or an overlay can route to.
fn on_lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private() || v4.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    }
}

fn visible_host(ip: IpAddr) -> String {
    if !ip.is_unspecified() {
        return ip.to_string();
    }
    lan_address().map_or_else(|| "127.0.0.1".to_string(), |ip| ip.to_string())
}

/// The address this machine would use to reach the outside world. `connect` on a UDP socket only
/// picks a route — it sends nothing and needs nothing to be reachable — which is the one portable
/// way to ask "which of my interfaces would a phone on the LAN find me on".
pub fn lan_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|a| a.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(bind: &str, origin: &str, tls: bool, allow_cleartext: bool) -> Server {
        Server {
            bind: bind.into(),
            origin: origin.into(),
            allow_cleartext,
            tls: Tls {
                enabled: tls,
                ..Tls::default()
            },
            ..Server::default()
        }
    }

    #[test]
    fn cleartext_is_refused_only_on_a_public_bind_and_warned_on_a_wildcard_behind_a_public_origin() {
        enum Want {
            Fine,
            Warn,
            Refuse,
        }
        let public = "https://kampr.example.com";
        for (bind, origin, tls, allow, want) in [
            ("127.0.0.1:8790", "", false, false, Want::Fine),
            ("[::1]:8790", public, false, false, Want::Fine),
            ("192.168.1.5:8790", public, false, false, Want::Fine),
            ("10.1.2.3:8790", "", false, false, Want::Fine),
            ("172.16.0.9:8790", "", false, false, Want::Fine),
            ("100.64.1.1:8790", "", false, false, Want::Fine),
            ("169.254.3.4:8790", "", false, false, Want::Fine),
            ("[fd00::1]:8790", "", false, false, Want::Fine),
            ("[fe80::1]:8790", "", false, false, Want::Fine),
            ("203.0.113.5:8790", "", false, false, Want::Refuse),
            ("[2001:db8::1]:8790", "", false, false, Want::Refuse),
            ("[::ffff:203.0.113.5]:8790", "", false, false, Want::Refuse),
            ("203.0.113.5:8790", "", true, false, Want::Fine),
            ("203.0.113.5:8790", "", false, true, Want::Warn),
            ("0.0.0.0:8790", "", false, false, Want::Fine),
            (
                "0.0.0.0:8790",
                "https://192.168.1.5:8790",
                false,
                false,
                Want::Fine,
            ),
            ("0.0.0.0:8790", public, false, false, Want::Warn),
            ("[::]:8790", public, false, false, Want::Warn),
            ("0.0.0.0:8790", public, true, false, Want::Fine),
        ] {
            let got = server(bind, origin, tls, allow).cleartext();
            let ok = match (&want, &got) {
                (Want::Fine, Cleartext::Fine) => true,
                (Want::Warn, Cleartext::Warn(_)) => true,
                (Want::Refuse, Cleartext::Refuse(why)) => why.contains("allow_cleartext"),
                _ => false,
            };
            assert!(ok, "{bind} origin {origin:?} tls {tls} allow {allow}: {got:?}");
        }
    }

    #[test]
    fn the_old_boolean_trust_proxy_is_refused_with_what_replaces_it() {
        let old = toml::from_str::<Server>("trust_proxy = true").expect_err("a bool no longer parses");
        assert!(old.to_string().contains("192.168.1.6"), "{old}");
        let off: Server = toml::from_str("trust_proxy = false").expect("what every older init wrote");
        assert!(off.trust_proxy.is_empty());
        let new: Server = toml::from_str("trust_proxy = [\"192.168.1.6\", \"::1\"]").expect("a list");
        assert_eq!(new.trust_proxy.len(), 2);
    }
}
