//! docs/31 §5: the TCP ports this machine listens on for itself and the addresses it is found at.

use kampr_core::wire::ListenPort;
use kampr_proc::{Listener, Table};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

const EVERY: Duration = Duration::from_secs(3);

/// How far up from a listening process a pane's process is looked for: a dev server sits a few
/// wrappers below the shell, never dozens.
const LINEAGE: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listening {
    pub addrs: Vec<String>,
    pub ports: Vec<ListenPort>,
    lineage: Vec<(u16, Vec<u32>)>,
}

pub type Scans = watch::Receiver<Option<Arc<Listening>>>;

impl Listening {
    pub fn read() -> Self {
        let table = kampr_proc::here();
        let own = std::process::id();
        let ephemeral = kampr_proc::ephemeral_ports();
        let listeners: Vec<Listener> = kampr_proc::listening()
            .into_iter()
            .filter(|l| chosen(l, own, &ephemeral))
            .collect();
        Self {
            addrs: kampr_proc::addresses().iter().map(ToString::to_string).collect(),
            ports: listeners
                .iter()
                .map(|l| ListenPort {
                    port: l.port,
                    pid: l.pid,
                    command: l.pid.and_then(|pid| table.name(pid)),
                    web: None,
                })
                .collect(),
            lineage: listeners
                .iter()
                .filter_map(|l| Some((l.port, ancestry(&table, l.pid?))))
                .collect(),
        }
    }

    /// The ports held by one of `pids` or by anything below one of them.
    pub fn of_pane(&self, pids: impl IntoIterator<Item = u32>) -> Option<Vec<u16>> {
        let pids: HashSet<u32> = pids.into_iter().collect();
        let ports: Vec<u16> = self
            .lineage
            .iter()
            .filter(|(_, chain)| chain.iter().any(|pid| pids.contains(pid)))
            .map(|(port, _)| *port)
            .collect();
        (!ports.is_empty()).then_some(ports)
    }
}

/// What each listener answered when asked, by port and the process holding it: a server restarted
/// in its place is asked again. A port that does not speak HTTP stays on the machine's list, for an
/// agent that wants the database, but is no pane's: a pane's ports are what a chip opens.
pub type Asked = HashMap<(u16, Option<u32>), Option<bool>>;

pub async fn judged(mut scan: Listening, asked: &mut Asked) -> Listening {
    asked.retain(|key, _| scan.ports.iter().any(|p| (p.port, p.pid) == *key));
    let fresh: Vec<(u16, Option<u32>)> = scan
        .ports
        .iter()
        .map(|p| (p.port, p.pid))
        .filter(|key| !asked.contains_key(key))
        .collect();
    let answers =
        futures_util::future::join_all(fresh.iter().map(|(port, _)| crate::forward::web::web(*port))).await;
    asked.extend(fresh.into_iter().zip(answers));
    for port in &mut scan.ports {
        port.web = asked.get(&(port.port, port.pid)).copied().flatten();
    }
    let other: HashSet<u16> = scan
        .ports
        .iter()
        .filter(|p| p.web == Some(false))
        .map(|p| p.port)
        .collect();
    scan.lineage.retain(|(port, _)| !other.contains(port));
    scan
}

/// A dev server listens where somebody told it to. What binds port 0 (an agent's MCP socket, a
/// build daemon) lands in the ephemeral range, the node's own ports are no dev server, and a
/// privileged port whose owner we may not see is the system's (sshd, cups, a resolver).
fn chosen(listener: &Listener, own: u32, ephemeral: &std::ops::RangeInclusive<u16>) -> bool {
    !ephemeral.contains(&listener.port)
        && listener.pid != Some(own)
        && (listener.pid.is_some() || listener.port >= 1024)
}

fn ancestry(table: &impl Table, pid: u32) -> Vec<u32> {
    let mut chain = vec![pid];
    while chain.len() < LINEAGE {
        match chain.last().and_then(|&at| table.parent(at)) {
            Some(parent) if parent > 1 && !chain.contains(&parent) => chain.push(parent),
            _ => break,
        }
    }
    chain
}

/// Scans until aborted, and says so only when what it found changed.
pub fn watch() -> (Scans, JoinHandle<()>) {
    let (found, scans) = watch::channel(None);
    let task = tokio::spawn(async move {
        let mut key = None;
        let mut asked = Asked::new();
        loop {
            let known = key.take();
            let read = tokio::task::spawn_blocking(move || {
                let fresh = kampr_proc::listening_key();
                match fresh.is_some() && fresh == known {
                    true => (fresh, None, kampr_proc::addresses()),
                    false => (fresh, Some(Listening::read()), Vec::new()),
                }
            })
            .await;
            let Ok((fresh, full, addrs)) = read else {
                tokio::time::sleep(EVERY).await;
                continue;
            };
            key = fresh;
            let now = match full {
                Some(full) => Some(judged(full, &mut asked).await),
                None => found.borrow().as_deref().map(|held: &Listening| Listening {
                    addrs: addrs.iter().map(ToString::to_string).collect(),
                    ..held.clone()
                }),
            };
            if let Some(now) = now {
                found.send_if_modified(|held| match held.as_deref() == Some(&now) {
                    true => false,
                    false => {
                        *held = Some(Arc::new(now));
                        true
                    }
                });
            }
            tokio::time::sleep(EVERY).await;
        }
    });
    (scans, task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_port_somebody_chose_is_shown() {
        let ephemeral = 32768..=60999;
        let own = 500;
        for (port, pid, want) in [
            (5173, Some(900), true),
            (5433, None, true),
            (8080, Some(1), true),
            (41627, Some(900), false),
            (32768, None, false),
            (60999, Some(900), false),
            (61000, Some(900), true),
            (8790, Some(own), false),
            (22, None, false),
            (631, None, false),
            (80, Some(900), true),
        ] {
            assert_eq!(
                chosen(&Listener { port, pid }, own, &ephemeral),
                want,
                "{port} {pid:?}"
            );
        }
    }

    #[test]
    fn a_port_belongs_to_the_pane_holding_its_process_or_any_process_above_it() {
        let scan = Listening {
            lineage: vec![
                (5173, vec![900, 850, 800, 2]),
                (8080, vec![700, 2]),
                (22, vec![40]),
            ],
            ..Listening::default()
        };
        for (pids, want) in [
            (vec![800], Some(vec![5173])),
            (vec![900], Some(vec![5173])),
            (vec![700, 850], Some(vec![5173, 8080])),
            (vec![2], Some(vec![5173, 8080])),
            (vec![41], None),
            (vec![], None),
        ] {
            assert_eq!(scan.of_pane(pids.clone()), want, "{pids:?}");
        }
    }
}
