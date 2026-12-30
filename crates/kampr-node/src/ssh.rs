//! The machines this node runs a child on over ssh (docs/15 "A machine reached over ssh"): the
//! `[[ssh]]` entries of config.toml, followed while the node runs.

mod command;
mod explain;
mod probe;

pub use probe::{AGENT, Answer, probe, probe_without_agent};

use crate::child::{self, Child, ChildSpec, Reach};
use crate::config::Config;
use crate::config::ssh::SshHost;
use crate::mesh::AbortOnDrop;
use crate::state::Node;
use kampr_auth::NodeIdentity;
use kampr_core::wire::NodeEntry;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tracing::{info, warn};

pub const VIA: &str = "ssh";
/// The least time between two readings of a config.toml that is being written.
const REREAD_FLOOR: Duration = Duration::from_millis(250);
const REREAD_BACKSTOP: Duration = Duration::from_secs(60);

struct Machine {
    host: SshHost,
    child: Child,
    _failures: AbortOnDrop,
}

#[derive(Default)]
pub struct Machines(Mutex<BTreeMap<String, Machine>>);

impl Machines {
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

pub fn key(state_dir: &Path, name: &str) -> PathBuf {
    state_dir.join("ssh").join(format!("{name}.key"))
}

pub fn follow(node: &Arc<Node>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(followed(Arc::downgrade(node)))
}

/// A node whose config does not say where it lives takes the entries it was started with: the
/// file at the default place may be another node's.
async fn followed(weak: Weak<Node>) {
    let dir = match weak.upgrade() {
        Some(node) => {
            reconcile(&node, &node.config).await;
            PathBuf::from(&node.config.config_dir)
        }
        None => return,
    };
    if dir.as_os_str().is_empty() {
        return;
    }
    let mut file = crate::device_watch::store(&Config::path(&dir));
    loop {
        let deadline = tokio::time::Instant::now() + REREAD_BACKSTOP;
        match &mut file {
            Some(file) => {
                file.changes.changed_before(deadline).await;
                tokio::time::sleep(REREAD_FLOOR).await;
                file.changes.seen();
            }
            None => tokio::time::sleep_until(deadline).await,
        }
        let Some(node) = weak.upgrade() else { return };
        match Config::load(&dir) {
            Ok(config) if config.node_id == node.config.node_id => reconcile(&node, &config).await,
            Ok(_) => {}
            Err(e) => warn!(error = %e, "config.toml is not readable; the ssh machines stay as they were"),
        }
    }
}

async fn reconcile(node: &Arc<Node>, config: &Config) {
    let (wanted, bad) = config.ssh_hosts();
    for why in bad {
        warn!(%why, "an [[ssh]] entry is not used");
    }
    let gone: Vec<Machine> = {
        let mut running = node.ssh.0.lock().unwrap();
        let names: Vec<String> = running
            .iter()
            .filter(|(_, m)| !wanted.contains(&m.host) || !holds_its_key(node, m))
            .map(|(name, _)| name.clone())
            .collect();
        names.iter().filter_map(|name| running.remove(name)).collect()
    };
    for machine in gone {
        let name = machine.host.name.clone();
        if let Err(e) = release(node, machine, &wanted).await {
            warn!(machine = %name, error = %format!("{e:#}"), "could not let a machine go");
        }
    }
    for host in wanted {
        if node.ssh.0.lock().unwrap().contains_key(&host.name) {
            continue;
        }
        if let Err(e) = supervise(node, &host) {
            warn!(machine = %host.name, error = %format!("{e:#}"), "could not run a machine over ssh");
        }
    }
}

/// `kampr ssh remove` deletes the key, and an add soon after it leaves the config as it was.
fn holds_its_key(node: &Node, machine: &Machine) -> bool {
    matches!(
        NodeIdentity::load(&key(&node.state_dir, &machine.host.name)),
        Ok(Some(held)) if held.public_hex() == machine.child.pubkey()
    )
}

/// An entry that only changed keeps its key, so it is the same node afterwards.
async fn release(node: &Arc<Node>, machine: Machine, wanted: &[SshHost]) -> anyhow::Result<()> {
    let kept = holds_its_key(node, &machine) && wanted.iter().any(|w| w.name == machine.host.name);
    let Machine { host, child, .. } = machine;
    if kept {
        child.stop().await;
        return Ok(());
    }
    let pubkey = child.pubkey().to_string();
    child.release(node).await?;
    node.peers.forget(&pubkey);
    let _ = std::fs::remove_file(key(&node.state_dir, &host.name));
    info!(machine = %host.name, "no longer running a machine over ssh");
    Ok(())
}

fn supervise(node: &Arc<Node>, host: &SshHost) -> anyhow::Result<()> {
    let node_id = child::child_node_id(node.node_id(), &format!("ssh-{}", host.name));
    let key = key(&node.state_dir, &host.name);
    if let Some(dir) = key.parent() {
        kampr_auth::private_dir(dir)?;
    }
    let spec = ChildSpec {
        argv: command::argv(host, &["hosted"]),
        env: Vec::new(),
        node_id: node_id.clone(),
        node_name: host.name.clone(),
        key,
        reach: Reach::Far {
            via: VIA,
            explain: Arc::new(explain::Ssh::new(host)),
        },
        reinstated: format!(
            "`kampr ssh remove {}`, then `kampr ssh add {}` to let it back",
            host.name, host.target
        ),
    };
    let child = child::supervise(node, spec, || async { Ok(true) })?;
    let entry = unmet(&node_id, &host.name, node.node_id());
    let pubkey = child.pubkey().to_string();
    node.peers.absent(
        &pubkey,
        entry.clone(),
        &format!("connecting to {} over ssh", host.target),
    );
    let failures = tokio::spawn(report(child.failures(), Arc::downgrade(node), pubkey, entry));
    let machine = Machine {
        host: host.clone(),
        child,
        _failures: AbortOnDrop(failures.abort_handle()),
    };
    node.ssh.0.lock().unwrap().insert(host.name.clone(), machine);
    Ok(())
}

async fn report(
    mut failures: tokio::sync::watch::Receiver<Option<String>>,
    node: Weak<Node>,
    pubkey: String,
    entry: NodeEntry,
) {
    loop {
        let why = failures.borrow_and_update().clone();
        if let Some(why) = why {
            let Some(node) = node.upgrade() else { return };
            node.peers.absent(&pubkey, entry.clone(), &why);
        }
        if failures.changed().await.is_err() {
            return;
        }
    }
}

/// How a machine that has never answered is listed.
fn unmet(id: &str, name: &str, parent: &str) -> NodeEntry {
    NodeEntry {
        id: id.into(),
        name: name.into(),
        kind: "peer".into(),
        online: false,
        reachable: Some(false),
        native: None,
        muffit: None,
        claude: None,
        resume: None,
        resumes: None,
        fired: Vec::new(),
        herdr: Some(false),
        rtt_ms: None,
        herdr_version: None,
        build: None,
        update: None,
        detail: None,
        docker: None,
        containers: Vec::new(),
        parent: Some(parent.into()),
        via: Some(VIA.into()),
        order: None,
        tags: Vec::new(),
        ops: Vec::new(),
        addrs: None,
        ports: None,
    }
}
