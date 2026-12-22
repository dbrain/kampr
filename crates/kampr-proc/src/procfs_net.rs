use crate::Procfs;
use crate::listen::{Listener, reachable_here};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const LISTEN: &str = "0A";

impl Procfs {
    /// Owners are found through `fd/`, which the kernel shows only for our own processes, so a
    /// port another user listens on is listed with no pid.
    pub fn listening(&self) -> Vec<Listener> {
        let sockets = self.listening_sockets();
        if sockets.is_empty() {
            return Vec::new();
        }
        let owners = self.socket_owners();
        sockets
            .into_iter()
            .map(|(port, inode)| Listener {
                port,
                pid: owners.get(&inode).copied(),
            })
            .collect()
    }

    /// `(port, inode)` without owners: two files read, where finding owners walks every process's
    /// `fd/`. A scan whose sockets have not changed is a scan whose owners have not either.
    pub fn listening_sockets(&self) -> Vec<(u16, u64)> {
        let net = self.root.join("net");
        let own = crate::addresses();
        ["tcp", "tcp6"]
            .iter()
            .filter_map(|name| std::fs::read_to_string(net.join(name)).ok())
            .flat_map(|table| sockets(&table, &own))
            .collect()
    }

    /// The lowest pid holding each socket: a server that forks its workers hands them the socket.
    fn socket_owners(&self) -> HashMap<u64, u32> {
        let mut owners = HashMap::new();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return owners;
        };
        let mut pids: Vec<u32> = entries
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect();
        pids.sort_unstable();
        for pid in pids {
            let Ok(fds) = std::fs::read_dir(self.root.join(pid.to_string()).join("fd")) else {
                continue;
            };
            for fd in fds.flatten() {
                let Ok(link) = std::fs::read_link(fd.path()) else {
                    continue;
                };
                let inode = link
                    .to_str()
                    .and_then(|l| l.strip_prefix("socket:["))
                    .and_then(|l| l.strip_suffix(']'))
                    .and_then(|l| l.parse().ok());
                if let Some(inode) = inode {
                    owners.entry(inode).or_insert(pid);
                }
            }
        }
        owners
    }
}

/// `(port, inode)` of each socket in `LISTEN` that this machine can reach on itself.
fn sockets(table: &str, own: &[IpAddr]) -> Vec<(u16, u64)> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if *fields.get(3)? != LISTEN {
                return None;
            }
            let (ip, port) = fields.get(1)?.split_once(':')?;
            let ip = address(ip)?;
            let port = u16::from_str_radix(port, 16).ok()?;
            let inode = fields.get(9)?.parse().ok()?;
            reachable_here(ip, own).then_some((port, inode))
        })
        .collect()
}

/// The kernel prints each 32-bit word of the address as the host-order number its bytes make.
fn address(hex: &str) -> Option<IpAddr> {
    let words: Vec<u32> = (0..hex.len())
        .step_by(8)
        .map(|at| u32::from_str_radix(hex.get(at..at + 8)?, 16).ok())
        .collect::<Option<_>>()?;
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_ne_bytes()).collect();
    match bytes.len() {
        4 => Some(Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?).into()),
        16 => Some(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?).into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str =
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

    #[test]
    fn listening_sockets_this_machine_can_reach_are_read_with_their_inode() {
        let own = ["192.168.1.6".parse().unwrap()];
        for (line, want) in [
            (
                "   0: 0100007F:3CBE 00000000:0000 0A 00000000:00000000 00:00000000 00000000 65534        0 19633 1 0000000082b32acb 100 0 0 10 0",
                Some((0x3CBE, 19633)),
            ),
            (
                "   1: 00000000:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 42 1 0000000082b32acb 100 0 0 10 0",
                Some((5173, 42)),
            ),
            (
                "   2: 0100007F:1435 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 43 1 0000000082b32acb 100 0 0 10 0",
                None,
            ),
            (
                "   3: 0501A8C0:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 44 1 0000000082b32acb 100 0 0 10 0",
                None,
            ),
            (
                "   4: 0601A8C0:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 48 1 0000000082b32acb 100 0 0 10 0",
                Some((5173, 48)),
            ),
            (
                "   0: 0000000000000000FFFF00000100007F:B43F 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 719508968 1 00000000bf43233c 100 0 0 10 0",
                Some((0xB43F, 719508968)),
            ),
            (
                "   1: 00000000000000000000000001000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 45 1 00000000bf43233c 100 0 0 10 0",
                Some((3000, 45)),
            ),
            (
                "   2: 00000000000000000000000000000000:0050 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 46 1 00000000bf43233c 100 0 0 10 0",
                Some((80, 46)),
            ),
            (
                "   3: 000080FE00000000FF7A6A0E3DE1BD7E:0050 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 47 1 00000000bf43233c 100 0 0 10 0",
                None,
            ),
            ("   4: garbage", None),
        ] {
            let found = sockets(&format!("{HEAD}{line}\n"), &own);
            assert_eq!(found, want.into_iter().collect::<Vec<_>>(), "{line}");
        }
    }

    #[test]
    fn a_socket_is_owned_by_the_process_holding_it_and_by_nobody_where_none_can_be_read() {
        let root = tempfile::tempdir().expect("a root");
        let net = root.path().join("net");
        std::fs::create_dir_all(&net).unwrap();
        std::fs::write(
            net.join("tcp"),
            format!(
                "{HEAD}   0: 0100007F:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 42 1 0 100 0 0 10 0\n   1: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 43 1 0 100 0 0 10 0\n"
            ),
        )
        .unwrap();
        let fd = root.path().join("7").join("fd");
        std::fs::create_dir_all(&fd).unwrap();
        std::os::unix::fs::symlink("socket:[42]", fd.join("5")).unwrap();
        std::os::unix::fs::symlink("/dev/null", fd.join("0")).unwrap();
        std::fs::create_dir_all(root.path().join("self")).unwrap();

        let mut found = Procfs::at(root.path()).listening();
        found.sort();
        assert_eq!(
            found,
            [
                Listener {
                    port: 3000,
                    pid: None
                },
                Listener {
                    port: 5173,
                    pid: Some(7)
                },
            ]
        );
    }
}
