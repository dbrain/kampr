use kampr_node::Config;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

const CONNECTS: Duration = Duration::from_millis(500);
const ANSWERS: Duration = Duration::from_secs(2);

/// Two nodes over one user's sessions would both answer their terminals, and the herd would list
/// the machine twice. The machine's own node stands.
pub async fn refusal(config_dir: &Path) -> Option<String> {
    let config = Config::load(config_dir).ok()?;
    serving(&config).await.then(|| {
        format!(
            "this machine already runs its own kampr node, {}. Join that one instead: `kampr mesh invite` on the hub, `kampr mesh join` here",
            config.node_name
        )
    })
}

pub async fn appears(config_dir: &Path, every: Duration) -> String {
    loop {
        tokio::time::sleep(every).await;
        if let Some(why) = refusal(config_dir).await {
            return why;
        }
    }
}

/// Whether this config's own node answers on the address it binds. Another user's node on the same
/// port answers with another id. A port that answers in a way that cannot be read counts as it.
async fn serving(config: &Config) -> bool {
    let Ok(bind) = config.bind_addr() else {
        return false;
    };
    let at = SocketAddr::new(dialled(bind.ip()), bind.port());
    let connects = tokio::time::timeout(CONNECTS, tokio::net::TcpStream::connect(at)).await;
    if !connects.is_ok_and(|c| c.is_ok()) {
        return false;
    }
    if config.server.scheme() == "https" {
        return true;
    }
    let Ok(client) = reqwest::Client::builder().timeout(ANSWERS).no_proxy().build() else {
        return true;
    };
    match client.get(format!("http://{at}/api/node")).send().await {
        Ok(response) => response
            .json::<serde_json::Value>()
            .await
            .is_ok_and(|body| body["node_id"] == config.node_id.as_str()),
        Err(e) => e.is_timeout(),
    }
}

fn dialled(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    }
}
