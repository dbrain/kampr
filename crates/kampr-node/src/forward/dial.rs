use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;
use tokio::net::TcpStream;

/// Connects to a port on this machine: loopback first, in either family, then the machine's own
/// addresses, because a server told to bind one of those is not on loopback at all.
pub async fn dial(port: u16, within: Duration) -> Result<TcpStream, String> {
    let loopback = [IpAddr::from(Ipv4Addr::LOCALHOST), Ipv6Addr::LOCALHOST.into()];
    let mut last = String::new();
    for ip in loopback.into_iter().chain(kampr_proc::addresses()) {
        match tokio::time::timeout(within, TcpStream::connect((ip, port))).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "timed out".into(),
        }
    }
    Err(last)
}
