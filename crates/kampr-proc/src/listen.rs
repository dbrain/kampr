use std::net::IpAddr;
use std::ops::RangeInclusive;

/// What the kernel picks from for a socket bound to port 0, IANA's range where it will not say.
pub fn ephemeral_ports() -> RangeInclusive<u16> {
    #[cfg(target_os = "macos")]
    let read = crate::darwin_listen::ephemeral_ports();
    #[cfg(not(target_os = "macos"))]
    let read = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .ok()
        .and_then(|text| port_range(&text));
    read.unwrap_or(49152..=65535)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn port_range(text: &str) -> Option<RangeInclusive<u16>> {
    let mut ends = text.split_whitespace().map(str::parse::<u16>);
    let (first, last) = (ends.next()?.ok()?, ends.next()?.ok()?);
    (first <= last).then_some(first..=last)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Listener {
    pub port: u16,
    pub pid: Option<u32>,
}

/// TCP ports this machine accepts connections on from itself: bound to a loopback or a wildcard
/// address, or to one of its own [`addresses`](crate::addresses). One per port, because a server usually listens on both IPv4 and IPv6.
pub fn listening() -> Vec<Listener> {
    #[cfg(target_os = "macos")]
    return one_per_port(crate::darwin_listen::listening());
    #[cfg(not(target_os = "macos"))]
    one_per_port(crate::Procfs::default().listening())
}

/// What changes whenever [`listening`] would, read without walking every process. `None` where
/// there is no cheaper read than the whole scan.
pub fn listening_key() -> Option<Vec<u64>> {
    #[cfg(target_os = "macos")]
    return None;
    #[cfg(not(target_os = "macos"))]
    {
        Some(key_of(
            crate::Procfs::default().listening_sockets(),
            &ephemeral_ports(),
        ))
    }
}

/// A socket bound to port 0 is never shown, so one coming or going is no reason to walk every
/// process's descriptors: under a test suite or a build that happens every few seconds.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn key_of(sockets: Vec<(u16, u64)>, ephemeral: &RangeInclusive<u16>) -> Vec<u64> {
    let mut inodes: Vec<u64> = sockets
        .into_iter()
        .filter(|(port, _)| !ephemeral.contains(port))
        .map(|(_, inode)| inode)
        .collect();
    inodes.sort_unstable();
    inodes
}

pub(crate) fn reachable_here(ip: IpAddr, own: &[IpAddr]) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    };
    ip.is_loopback() || ip.is_unspecified() || own.contains(&ip)
}

fn one_per_port(mut found: Vec<Listener>) -> Vec<Listener> {
    found.sort_by_key(|l| (l.port, l.pid.is_none(), l.pid));
    found.dedup_by_key(|l| l.port);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_wildcard_and_the_machines_own_addresses_are_reachable_from_it() {
        let own = ["192.168.1.5", "fd00::5"].map(|ip| ip.parse().unwrap());
        for (ip, want) in [
            ("127.0.0.1", true),
            ("127.0.0.53", true),
            ("0.0.0.0", true),
            ("::1", true),
            ("::", true),
            ("::ffff:127.0.0.1", true),
            ("192.168.1.5", true),
            ("10.0.0.2", false),
            ("fd00::5", true),
            ("fd00::6", false),
            ("::ffff:192.168.1.5", true),
            ("::ffff:192.168.1.6", false),
        ] {
            assert_eq!(reachable_here(ip.parse().unwrap(), &own), want, "{ip}");
        }
    }

    #[test]
    fn a_socket_bound_to_port_zero_does_not_move_the_key() {
        let ephemeral = 32768..=60999;
        let quiet = key_of(vec![(5173, 9), (22, 3)], &ephemeral);
        assert_eq!(quiet, [3, 9]);
        assert_eq!(key_of(vec![(22, 3), (41627, 7), (5173, 9)], &ephemeral), quiet);
        assert_ne!(key_of(vec![(22, 3), (5173, 9), (8080, 11)], &ephemeral), quiet);
    }

    #[test]
    fn the_kernels_port_range_is_read_as_it_writes_it() {
        for (text, want) in [
            ("32768\t60999\n", Some(32768..=60999)),
            ("1024 65535", Some(1024..=65535)),
            ("60999 32768", None),
            ("", None),
            ("x 1", None),
        ] {
            assert_eq!(port_range(text), want, "{text:?}");
        }
    }

    #[test]
    fn a_port_listed_twice_is_one_listener_and_keeps_the_pid_it_was_found_with() {
        let found = vec![
            Listener {
                port: 5173,
                pid: None,
            },
            Listener { port: 22, pid: None },
            Listener {
                port: 5173,
                pid: Some(900),
            },
            Listener {
                port: 5173,
                pid: Some(77),
            },
        ];
        assert_eq!(
            one_per_port(found),
            [
                Listener { port: 22, pid: None },
                Listener {
                    port: 5173,
                    pid: Some(77)
                },
            ]
        );
    }

    #[test]
    fn a_port_this_process_listens_on_is_found_with_this_process_as_its_owner() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let found = listening();
        assert!(
            found.contains(&Listener {
                port,
                pid: Some(std::process::id())
            }),
            "{port} not among {found:?}"
        );
    }
}
