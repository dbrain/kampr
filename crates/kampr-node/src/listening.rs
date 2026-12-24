//! docs/31 §5: the TCP ports this machine listens on for itself and the addresses it is found at.

use kampr_core::wire::ListenPort;
use kampr_proc::{Listener, Table};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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

/// The sessions being served, each a client, a hub's link or an agent's socket. The herd they are
/// sent is the only reader of a scan that a person or an agent sees, so with none the scan waits.
#[derive(Default)]
pub struct Demand {
    sessions: Arc<watch::Sender<usize>>,
    scans: Arc<AtomicU64>,
}

impl Demand {
    pub fn hold(&self) -> Held {
        self.sessions.send_modify(|n| *n += 1);
        Held(self.sessions.clone())
    }

    /// Test-visible: how many times the machine has been looked at.
    pub fn scans(&self) -> u64 {
        self.scans.load(Ordering::Relaxed)
    }
}

pub struct Held(Arc<watch::Sender<usize>>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

type Key = Option<Vec<u64>>;
type Tick = (Key, Option<Listening>, Vec<std::net::IpAddr>);

fn tick(known: Key) -> Tick {
    let fresh = kampr_proc::listening_key();
    match fresh.is_some() && fresh == known {
        true => (fresh, None, kampr_proc::addresses()),
        false => (fresh, Some(Listening::read()), Vec::new()),
    }
}

/// Scans while somebody is served and until aborted, and says so only when what it found changed.
pub fn watch(demand: &Demand) -> (Scans, JoinHandle<()>) {
    scanning(demand, EVERY, tick)
}

fn scanning(
    demand: &Demand,
    every: Duration,
    tick: impl Fn(Key) -> Tick + Copy + Send + 'static,
) -> (Scans, JoinHandle<()>) {
    let (found, scans) = watch::channel(None);
    let mut wanted = demand.sessions.subscribe();
    let counted = demand.scans.clone();
    let task = tokio::spawn(async move {
        let mut key = None;
        let mut asked = Asked::new();
        loop {
            if wanted.wait_for(|n| *n > 0).await.is_err() {
                return;
            }
            counted.fetch_add(1, Ordering::Relaxed);
            let known = key.take();
            let read = tokio::task::spawn_blocking(move || tick(known)).await;
            let Ok((fresh, full, addrs)) = read else {
                tokio::time::sleep(every).await;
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
            tokio::time::sleep(every).await;
        }
    });
    (scans, task)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet(_: Key) -> Tick {
        (None, Some(Listening::default()), Vec::new())
    }

    async fn scans_within(demand: &Demand, after: u64, within: Duration) -> bool {
        let until = tokio::time::Instant::now() + within;
        while tokio::time::Instant::now() < until {
            if demand.scans() > after {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        false
    }

    #[tokio::test]
    async fn nobody_served_is_nobody_scanned_for_and_the_first_to_arrive_is_scanned_for_at_once() {
        let demand = Demand::default();
        let every = Duration::from_millis(500);
        let (_scans, task) = scanning(&demand, every, quiet);
        assert!(
            !scans_within(&demand, 0, every * 2).await,
            "the machine was scanned with no session to send it to"
        );

        let held = demand.hold();
        assert!(
            scans_within(&demand, 0, every / 2).await,
            "a session arriving waited out the interval for its first scan"
        );
        assert!(
            scans_within(&demand, 1, every * 4).await,
            "a held scan did not repeat"
        );

        drop(held);
        tokio::time::sleep(every * 2).await;
        let stopped = demand.scans();
        assert!(
            !scans_within(&demand, stopped, every * 4).await,
            "the scan went on after the last session left"
        );
        task.abort();
    }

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
