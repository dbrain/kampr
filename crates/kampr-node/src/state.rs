use crate::config::Config;
use crate::herd::{HerdModel, Stamps};
use crate::sessions::{SessionNode, Sessions};
use anyhow::{Context, Result};
use kampr_auth::{AuditLog, Auth, NodeIdentity, Store, Tier};
use kampr_core::program::{ProgramRecords, ProgramState};
use kampr_core::provider::{AgentStatus, PaneInfo};
use kampr_core::wire::{NodeEntry, PaneEntry};
use kampr_journal::{FacetFold, Harness, Ledger, Registry as Journals, SessionMarker, SessionRef, Titles};
use kampr_mesh::{Peers, PeersConfig};
use kampr_push::Vapid;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

// The manifest is the single source. The env override that used to sit here (`KAMPR_BUILD`) is
// gone: `option_env!` is not part of cargo's fingerprint, so with a warm build cache it silently
// shipped the previous release's binary — v0.1.90-v0.1.92 all shipped 0.1.89. A manifest bump is
// fingerprinted, and `release.yml` refuses a binary that does not name its own tag.
pub const BUILD: &str = env!("CARGO_PKG_VERSION");

/// How long the herd model may go un-rebuilt when nothing has told it to.
///
/// **The model is event-driven; this is the sweep behind it.** Every structural change reaches it
/// through the provider's own subscription, a herdr going away reaches it through the health
/// watch, a viewer arriving through the registry, and a transcript or harness record being written
/// through a watch on the files — so what is left for a timer is only what none of those carry:
/// each node's round trip, a harness installed after the node started, and a watched file deleted
/// and made again before the rebuild its deletion woke. None is worth a rebuild every three
/// seconds on a box nobody is connected to.
const HERD_RECONCILE: Duration = Duration::from_secs(30);

/// The least time between two rebuilds woken by file writes. A working harness appends to its
/// transcript many times a second, and a herd rebuilt at that rate is a herd pushed at it.
const FILE_FLOOR: Duration = Duration::from_millis(250);

pub struct Node {
    pub config: Config,
    /// Where this node keeps what it owns on disk. A paste writes here, so it is the one
    /// directory a client can cause bytes to land in and the node picks every part of the path.
    pub state_dir: PathBuf,
    pub origin: String,
    /// Resolved once: the wildcard case asks the routing table which address a phone would find
    /// this machine on, and that is not a thing to do per request.
    pub allowed_origins: Vec<String>,
    pub sessions: Arc<Sessions>,
    /// Every node reached over a mesh link, and what this node remembers of the ones that
    /// dropped. Empty until somebody joins, which is most nodes.
    pub peers: Arc<Peers>,
    /// What each pane's conversation last cost to open, kept for the next watcher of it. Empty on
    /// a node nobody has opened a conversation on. See [`crate::warm`].
    pub convo_warmth: Arc<crate::warm::ConvoWarmth>,
    pub clipboards: Arc<crate::clipboard::Clipboards>,
    pub(crate) away: Arc<crate::away::Memory>,
    pub(crate) prs: crate::prs::Board,
    pub(crate) auto: Arc<crate::auto::Engine>,
    /// Controllers held open on the operator's behalf by `pane.size`. Empty on every node that has
    /// never been asked to reshape a pane, which is nearly all of them.
    pub holds: Arc<crate::holds::PaneHolds>,
    pub hooks: Arc<crate::hooks::Hooks>,
    pub auth: Arc<Auth>,
    pub push: Arc<crate::push::Push>,
    pub approvals: Arc<crate::approvals::Approvals>,
    /// One per node, because the rate limit it exists for is per *desktop*: a Toaster made at the
    /// call site has never seen the toast before it and refuses nothing.
    pub toaster: crate::toast::Toaster,
    /// Client sessions in flight. A permit is held for the life of a socket, so this is a bound
    /// on live sessions rather than on the rate they are opened at.
    pub sockets: Arc<Semaphore>,
    /// Mesh handshakes in flight. Held only across the handshake — an accepted link releases its
    /// permit before it starts serving, or a handful of peers would close the door behind them.
    pub handshakes: Arc<Semaphore>,
    pub stream_tickets: crate::stream_tickets::StreamTickets,
    pub(crate) copies: crate::copy::Copies,
    pub(crate) searches: crate::search::Searches,
    pub forwards: crate::forward::Forwards,
    /// Held by every session for as long as it is served: the port scan runs only while one is.
    pub listening: crate::listening::Demand,
    pub(crate) children: crate::adopt::Children,
    pub(crate) ssh: crate::ssh::Machines,
    journals: watch::Sender<Arc<Journals>>,
    caps: crate::caps::Caps,
    herd: watch::Sender<Arc<HerdModel>>,
    reads: Arc<crate::reads::Reads>,
    pub visits: Arc<crate::visits::Visits>,
    /// Bumped whenever the fleet book changes, so a save made on the phone reaches the desktop
    /// that is looking at the same node right now rather than at its next connection.
    book: watch::Sender<u64>,
    order: watch::Sender<u64>,
    /// Loaded on first use rather than at startup: a node that never meshes never needs a key,
    /// and writing one it will not use is a file written for nothing.
    identity: OnceLock<NodeIdentity>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Node {
    /// **Nothing here waits on herdr.** Every session's connection is a supervised loop that
    /// retries for as long as the process lives, so `kampr serve` binds its port whether or not
    /// a herd is running and can serve its own "herdr is not running" state.
    pub async fn start(config: Config, state_dir: &Path) -> Result<Arc<Self>> {
        crate::upload::sweep(state_dir);
        let sessions = Sessions::open(&config, state_dir);
        let auth = Arc::new(build_auth(&config, state_dir).await?);
        // A hub is told its own node id so a peer cannot advertise the machine the operator is
        // standing on.
        let peers = Peers::new(PeersConfig {
            own_node_id: Some(config.node_id.clone()),
            ..PeersConfig::default()
        });
        peers.bind(auth.store().mesh().bindings().await?);

        let (herd, _) = watch::channel(Arc::new(HerdModel::default()));
        let reads = Arc::new(crate::reads::Reads::load(state_dir.join("reads.json")));
        let visits = crate::visits::Visits::load(auth.clone()).await?;
        let (book, _) = watch::channel(0u64);
        let (order, ordered) = watch::channel(0u64);
        let home = config.journal_home();
        let ledger = Ledger::load(state_dir.join("sessions.json"));
        let (journals, _) =
            watch::channel(Arc::new(kampr_journal::registry_from_home(&home, ledger.clone())));
        let (available, mut tasks) = crate::update::start(&config, state_dir);
        let scanned = crate::listening::Demand::default();
        let (listening, scanning) = crate::listening::watch(&scanned);
        tasks.extend([
            scanning,
            tokio::spawn(crate::sessions::discover(sessions.clone())),
        ]);

        let (hooks, mut hook_tasks) =
            crate::hooks::Hooks::start(&config, state_dir, sessions.clone(), herd.subscribe());
        tasks.append(&mut hook_tasks);
        tasks.push(tokio::spawn(refresh_herd(
            sessions.clone(),
            peers.clone(),
            HerdOut {
                herd: herd.clone(),
                reads: reads.clone(),
                order: crate::order::Order::new(auth.clone(), ordered),
                created: crate::created::Created::open(state_dir),
                visits: visits.clone(),
            },
            journals.clone(),
            ledger,
            home,
            HerdIn {
                update: available,
                listening,
                hooks: hooks.clone(),
            },
        )));
        let approvals = Arc::new(crate::approvals::Approvals::default());
        let auto = crate::auto::Engine::open(state_dir);
        let (push, mut push_tasks) = crate::push::start(
            load_vapid(&config, state_dir, auth.tier()),
            auth.store().clone(),
            sessions.clone(),
            hooks.clone(),
            approvals.clone(),
            auto.clone(),
            herd.subscribe(),
        );
        tasks.append(&mut push_tasks);

        let node = Arc::new(Self {
            state_dir: state_dir.to_path_buf(),
            origin: config.origin(),
            listening: scanned,
            forwards: crate::forward::Forwards::new(
                config.forward.domain.as_deref(),
                &config.origin(),
                state_dir,
            ),
            allowed_origins: config.allowed_origins(),
            // A configured zero would be a node that answers nothing, which is never what an
            // operator editing a limit meant.
            sockets: Arc::new(Semaphore::new(config.limits.sockets.max(1))),
            handshakes: Arc::new(Semaphore::new(config.limits.mesh_handshakes.max(1))),
            config,
            sessions,
            peers,
            convo_warmth: Arc::new(crate::warm::ConvoWarmth::default()),
            clipboards: Arc::default(),
            away: Arc::default(),
            prs: crate::prs::Board::open(state_dir),
            auto,
            holds: Arc::new(crate::holds::PaneHolds::default()),
            hooks,
            auth,
            push,
            approvals,
            toaster: crate::toast::Toaster::default(),
            stream_tickets: crate::stream_tickets::StreamTickets::default(),
            copies: crate::copy::Copies::default(),
            searches: crate::search::Searches::new(state_dir),
            children: crate::adopt::Children::default(),
            ssh: crate::ssh::Machines::default(),
            journals,
            caps: crate::caps::Caps::default(),
            herd,
            reads,
            visits,
            book,
            order,
            identity: OnceLock::new(),
            tasks: Mutex::new(tasks),
        });
        // Outbound links are what make a NAT'd host joinable, so they are supervised for the life
        // of the process rather than dialled once at startup.
        node.tasks
            .lock()
            .unwrap()
            .push(tokio::spawn(crate::mesh::dial_hubs(Arc::downgrade(&node))));
        node.tasks
            .lock()
            .unwrap()
            .push(tokio::spawn(crate::mesh::announce_enrolment(Arc::downgrade(
                &node,
            ))));
        node.tasks
            .lock()
            .unwrap()
            .push(tokio::spawn(crate::away::prepare(Arc::downgrade(&node))));
        node.tasks.lock().unwrap().extend([
            tokio::spawn(crate::auto::follow(Arc::downgrade(&node))),
            tokio::spawn(crate::auto::follow_pulls(Arc::downgrade(&node))),
        ]);
        if let Some(task) = crate::adopt::follow(&node) {
            node.tasks.lock().unwrap().push(task);
        }
        if let Some(claude) = node.primary().claude.clone() {
            let looking = tokio::spawn(async move { claude.look().await });
            node.tasks.lock().unwrap().push(looking);
        }
        let machines = crate::ssh::follow(&node);
        node.tasks.lock().unwrap().push(machines);
        Ok(node)
    }

    pub async fn caps(&self) -> serde_json::Value {
        let primary = self.sessions.primary();
        let mut caps = match primary.provider.enabled() {
            false => serde_json::json!({
                "t": "caps", "node": self.config.node_id, "agent_kinds": [], "sessions": [],
            }),
            true => {
                let served: Vec<String> = self.sessions.all().iter().map(|s| s.name.clone()).collect();
                self.caps
                    .get(
                        &self.config.node_id,
                        &primary.herdr,
                        &self.config.herdr.binary,
                        &served,
                    )
                    .await
            }
        };
        let native: Vec<String> = match primary.native {
            Some(_) => crate::structure::native_agents(&self.config)
                .into_iter()
                .map(|(kind, _)| kind)
                .collect(),
            None => Vec::new(),
        };
        let mut kinds: Vec<serde_json::Value> = caps["agent_kinds"].as_array().cloned().unwrap_or_default();
        for kind in &native {
            if !kinds.iter().any(|k| k == kind) {
                kinds.push(serde_json::json!(kind));
            }
        }
        caps["agent_kinds"] = serde_json::json!(kinds);
        caps["native_agents"] = serde_json::json!(native);
        caps
    }

    /// The adapters this node has, which is what `caps.conversation` and every pane's
    /// `has_conversation` are both answered from — so the two cannot disagree.
    pub fn journals(&self) -> Arc<Journals> {
        self.journals.borrow().clone()
    }

    pub fn caps_spawns(&self) -> u64 {
        self.caps.spawns()
    }

    pub fn herd(&self) -> Arc<HerdModel> {
        self.herd.borrow().clone()
    }

    pub fn subscribe_herd(&self) -> watch::Receiver<Arc<HerdModel>> {
        self.herd.subscribe()
    }

    pub fn subscribe_book(&self) -> watch::Receiver<u64> {
        self.book.subscribe()
    }

    /// The book changed. Every live session re-reads it, so two devices looking at the same node
    /// at the same time do not disagree about what is saved.
    pub fn book_changed(&self) {
        self.book.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub fn order_changed(&self) {
        self.order.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Test-visible: the model is built by [`refresh_herd`] from what a herdr reports, and a test
    /// that needs a *particular* herd — or one that moves at a particular moment — cannot make a
    /// herdr produce it.
    pub fn publish_herd(&self, mut model: HerdModel) {
        self.reads.overlay(&mut model);
        self.herd.send_replace(Arc::new(model));
    }

    /// Republished at once rather than at the next rebuild, which can be thirty seconds away: the
    /// phone's notification is what is waiting on it.
    pub async fn mark_read(&self, pane: &str, at: Option<String>) {
        let reads = self.reads.clone();
        let marked = pane.to_string();
        if let Err(e) = tokio::task::spawn_blocking(move || reads.mark(&marked, at)).await {
            tracing::warn!(error = %e, "could not mark a finish read");
            return;
        }
        let mut model = HerdModel::clone(&self.herd.borrow());
        self.reads.overlay(&mut model);
        self.herd.send_replace(Arc::new(model));
    }

    /// Puts every desk's own agent order back, for a node that is on its way out.
    ///
    /// **`Drop` cannot do this** — the clear is a socket round trip per session — and nothing else
    /// will: herdr will not say what view it is holding, so a sort this node set and did not clear
    /// is a sidebar left wrong until somebody clears it by hand.
    pub async fn restore_desks(&self) {
        for session in self.sessions.all() {
            session.provider.restore_desk().await;
        }
    }

    /// Stops everything this node is running: the herd poller, session discovery and every
    /// outbound mesh link. Drop does the same; this is for a caller that holds the last handle
    /// and wants the links gone *now*.
    pub fn shutdown(&self) {
        for task in self.tasks.lock().unwrap().iter() {
            task.abort();
        }
        // Its tail threads would otherwise outlive this node and go on answering a session's
        // terminal queries beside whichever node replaces it.
        if let Some(native) = &self.primary().native {
            native.shutdown();
        }
        if let Some(muffit) = &self.primary().muffit {
            muffit.shutdown();
        }
        if let Some(docker) = &self.primary().docker {
            docker.stop();
        }
        self.children.clear();
        self.ssh.clear();
    }

    pub fn node_id(&self) -> &str {
        &self.config.node_id
    }

    /// This node's long-lived mesh identity — a different credential from any device token, so a
    /// compromised viewer session cannot present itself as a node.
    pub fn identity(&self) -> Result<NodeIdentity> {
        if let Some(identity) = self.identity.get() {
            return Ok(identity.clone());
        }
        let path = self.config.key_path();
        let identity =
            NodeIdentity::load_or_create(&path).with_context(|| format!("node key at {}", path.display()))?;
        let _ = self.identity.set(identity.clone());
        Ok(identity)
    }

    pub fn primary(&self) -> Arc<SessionNode> {
        self.sessions.primary()
    }

    /// The session serving this node id or global pane id. A pane addressed on a node this
    /// process does not serve is not ours to act on, which is what keeps ids unambiguous once
    /// the herd is meshed.
    pub fn route(&self, id: &str) -> Option<Arc<SessionNode>> {
        self.sessions.route(id)
    }

    /// The session and the herdr-local pane id behind a global one.
    pub fn resolve(&self, global: &str) -> Option<(Arc<SessionNode>, String)> {
        let session = self.route(global)?;
        let local = session.local_pane(global)?;
        Some((session, local))
    }

    pub fn global_pane(&self, local: &str) -> String {
        self.sessions.primary().global_pane(local)
    }
}

/// The VAPID key, or nothing.
///
/// **Nothing is the honest answer on Tier 0.** Push needs a secure context, and a LAN IP over
/// plain HTTP is not one — a browser there cannot register a service worker at all, so a node
/// that generated a key and advertised `caps.push` would be offering a control that fails at the
/// last step rather than one the client can hide (findings §3.7).
fn load_vapid(config: &Config, state_dir: &Path, tier: &Tier) -> Option<Arc<Vapid>> {
    if !config.push.enabled {
        return None;
    }
    if !tier.push {
        tracing::info!(
            origin = %tier.origin,
            "web push is unavailable on this origin: it is not a secure context"
        );
        return None;
    }
    match Vapid::load_or_create(&Config::vapid_path(state_dir), &config.push_subject()) {
        Ok(vapid) => Some(Arc::new(vapid)),
        Err(e) => {
            tracing::warn!(error = %e, "web push is unavailable: no VAPID key");
            None
        }
    }
}

async fn build_auth(config: &Config, state_dir: &Path) -> Result<Auth> {
    let store = Store::open(&Config::state_db(state_dir))
        .await
        .context("opening the device store")?;
    let mut tier = Tier::detect(&config.origin()).with_context(|| format!("origin {:?}", config.origin()))?;
    if !config.auth.rp_id.is_empty() {
        tier = tier.with_rp_id(&config.auth.rp_id);
    }
    let audit = if config.auth.audit {
        AuditLog::open(&Config::audit_path(state_dir)).context("opening the audit log")?
    } else {
        AuditLog::disabled()
    };
    let policy = kampr_auth::Policy {
        pairing_ttl: Duration::from_secs(config.auth.pairing_ttl_secs),
        tier0_token_ttl: (config.auth.token_days > 0)
            .then(|| Duration::from_secs(config.auth.token_days * 86_400)),
        ..kampr_auth::Policy::default()
    };
    Ok(Auth::new(
        store,
        tier,
        audit,
        policy,
        &config.android.fingerprints,
    )?)
}

/// Where a rebuilt herd goes, and what is laid over it on the way.
struct HerdOut {
    herd: watch::Sender<Arc<HerdModel>>,
    reads: Arc<crate::reads::Reads>,
    order: crate::order::Order,
    created: crate::created::Created,
    visits: Arc<crate::visits::Visits>,
}

/// What moves the herd besides its sessions and the mesh.
struct HerdIn {
    update: watch::Receiver<Option<String>>,
    listening: crate::listening::Scans,
    hooks: Arc<crate::hooks::Hooks>,
}

async fn refresh_herd(
    sessions: Arc<Sessions>,
    peers: Arc<Peers>,
    mut out: HerdOut,
    journals: watch::Sender<Arc<Journals>>,
    ledger: Arc<Ledger>,
    home: PathBuf,
    inputs: HerdIn,
) {
    let HerdIn {
        mut update,
        mut listening,
        hooks,
    } = inputs;
    let mut hooked = hooks.subscribe();
    let mut stamps = Stamps::default();
    let mut mesh = peers.subscribe();
    let conversations = Conversations::default();
    let names = Names::default();
    let mut files = crate::herd_files::HerdFiles::default();
    loop {
        let started = tokio::time::Instant::now();
        files.seen();
        // Subscribed *before* the model is built. A viewer joining — or a session appearing —
        // while `build_model` is still running would otherwise be seen by neither this round nor
        // the wait that follows it, and what is behind that wait is a sweep measured in tens of
        // seconds.
        let mut changes = herd_changes(&sessions);
        let journal = journals.borrow().clone();
        let available = update.borrow_and_update().clone();
        let scan = listening.borrow_and_update().clone();
        hooked.borrow_and_update();
        let asking = (hooks.standing(), hooks.fired());
        let mut model = build_model(
            &sessions,
            &journal,
            &conversations,
            &names,
            available.as_deref(),
            scan.as_deref(),
            &hooks,
        )
        .await;
        let own = sessions.primary().node_id.clone();
        if let Some(node) = model.nodes.iter_mut().find(|node| node.id == own) {
            node.fired.clone_from(&asking.1);
        }
        // One herd, whatever host a pane is on. A peer's own nodes arrive already marked `peer`
        // and stamped with the link's measured round trip, so a pane two hops away *looks* two
        // hops away rather than quietly lagging.
        let remote = mesh.borrow_and_update().clone();
        // A node this process answers for is never a peer's to describe: `HerdModel::diff` would
        // emit both entries and a client keyed on node id keeps whichever came last, which is the
        // remote one. `Peers::keep_own` drops the claim as it arrives and warns, and it is told one
        // id — the configured one. This is the wider net: a node serving several herdr sessions
        // answers for a node id per session, and that set is known here and changes while the
        // process runs.
        let local: HashSet<String> = model.nodes.iter().map(|node| node.id.clone()).collect();
        let ours = |id: &str| local.contains(id.split('/').next().unwrap_or(id));
        model
            .nodes
            .extend(remote.nodes.iter().filter(|n| !ours(&n.id)).cloned());
        model.panes.extend(
            remote
                .panes
                .iter()
                .filter(|p| !ours(&p.node_id) && !ours(&p.id))
                .cloned(),
        );
        out.order.arrange(&mut model.nodes).await;
        settle(&mut stamps, &out.reads, &mut model);
        out.created.fill(&mut model, kampr_auth::now());
        out.visits.forget_the_gone(&model).await;
        publish(&out.herd, model);

        // A transcript appearing on disk is signalled by nothing but the file, so the directories
        // it will appear in are watched, and a watch armed on a new set gets one recheck for a
        // write since the search that named it. The retry floor stays while a pane waits anyway:
        // a native pane's job exec'ing without output and a 7501 report that leaves the status
        // word alone move the herd with no wake of their own, and this sweep is what finds them.
        let rearmed = files.arm(conversations.watched());
        let pending = conversations.pending();
        let sweep = match pending {
            true if rearmed && files.armed() => FILE_FLOOR,
            true => CONVERSATION_RETRY,
            false => HERD_RECONCILE,
        };
        let written = tokio::select! {
            _ = wait_for_change(&mut changes) => false,
            _ = moved(&mut mesh) => false,
            _ = moved(&mut update) => false,
            _ = moved(&mut listening) => false,
            _ = asked_elsewhere(&hooks, &mut hooked, &asking) => false,
            _ = out.order.moved() => false,
            _ = files.changed() => true,
            _ = tokio::time::sleep(sweep) => pending && rearmed,
        };
        if written {
            tokio::time::sleep_until(started + FILE_FLOOR).await;
            conversations.forget_misses();
        }
        // A harness installed after the node started should not need a restart to be seen.
        journals.send_replace(Arc::new(kampr_journal::registry_from_home(&home, ledger.clone())));
    }
}

/// Hooks move for every paragraph a reply streams; the herd says only what they ask.
async fn asked_elsewhere(
    hooks: &crate::hooks::Hooks,
    hooked: &mut watch::Receiver<u64>,
    before: &(
        std::collections::HashMap<String, String>,
        Vec<kampr_core::wire::FiredEntry>,
    ),
) {
    while hooks.standing() == before.0 && hooks.fired() == before.1 {
        moved(hooked).await;
    }
}

/// Only a herd that differs is news: a rebuild woken by a transcript write usually changes nothing.
fn publish(herd: &watch::Sender<Arc<HerdModel>>, model: HerdModel) {
    herd.send_if_modified(|current| {
        let moved = **current != model;
        if moved {
            *current = Arc::new(model);
        }
        moved
    });
}

/// The reads go on after the stamps. A pane no transcript stamps arrives with no `updated_at`,
/// and a read matched against none is matched by id alone — so overlaid first, it would stay read
/// through every later finish.
fn settle(stamps: &mut Stamps, reads: &crate::reads::Reads, model: &mut HerdModel) {
    stamps.stamp(model);
    reads.overlay(model);
}

/// Waits for the next value, and for ever once there can be no next value.
///
/// A `watch` whose sender is gone answers `changed()` immediately and keeps answering, so a
/// closed channel in a `select!` is a spin and not a wait. Release discovery is off on most
/// nodes and its sender is dropped the moment it is declined, which made that spin the default:
/// the herd was rebuilt — and every node pinged — as fast as the loop could go round.
async fn moved<T>(rx: &mut watch::Receiver<T>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn maybe_moved<T>(rx: &mut Option<watch::Receiver<T>>) {
    match rx {
        Some(rx) => moved(rx).await,
        None => std::future::pending::<()>().await,
    }
}

/// The three things a session can report between two rebuilds: a structural change, a herdr going
/// away, and a viewer joining or leaving a pane.
type SessionChanges = (
    watch::Receiver<u64>,
    watch::Receiver<kampr_core::herdr_provider::Health>,
    watch::Receiver<u64>,
);

/// Everything a rebuild is worth doing for, subscribed in one go.
///
fn containers(session: &SessionNode) -> Vec<kampr_core::wire::ContainerEntry> {
    let mut containers = session
        .docker
        .as_ref()
        .map(|d| d.containers())
        .unwrap_or_default();
    if let Some(adopted) = &session.adopted {
        let up = session.docker.as_ref().and_then(|d| d.reported()) == Some(true);
        crate::adopt::annotate(adopted, &mut containers, up);
    }
    containers
}

/// The **set** is here rather than in the `select!` for the reason [`Sessions::changes`] gives:
/// this is armed before the model is read, and a session that appears in the gap has to wake the
/// loop rather than land on nobody.
struct HerdChanges {
    set: watch::Receiver<u64>,
    tags: watch::Receiver<u64>,
    each: Vec<SessionChanges>,
    docker: Option<watch::Receiver<u64>>,
    adopted: Option<watch::Receiver<u64>>,
}

fn herd_changes(sessions: &Sessions) -> HerdChanges {
    HerdChanges {
        set: sessions.changes(),
        tags: sessions.tags().changes(),
        each: sessions
            .all()
            .iter()
            .map(|s| {
                (
                    s.registry.topology(),
                    s.provider.watch_health(),
                    s.registry.watchers_changed(),
                )
            })
            .collect(),
        docker: sessions.primary().docker.as_ref().map(|d| d.subscribe()),
        adopted: sessions.primary().adopted.as_ref().map(|a| a.subscribe()),
    }
}

/// Wakes on the first of them any session reports, or on the set of sessions itself moving, so
/// they land on the wire at once rather than at the next sweep.
async fn wait_for_change(watches: &mut HerdChanges) {
    let HerdChanges {
        set,
        tags,
        each,
        docker,
        adopted,
    } = watches;
    let empty = each.is_empty();
    let waits = each.iter_mut().map(|(topology, health, watchers)| {
        Box::pin(async move {
            tokio::select! {
                _ = moved(topology) => {}
                _ = moved(health) => {}
                _ = moved(watchers) => {}
            }
        })
    });
    let any = async move {
        match empty {
            true => std::future::pending::<()>().await,
            false => {
                futures_util::future::select_all(waits).await;
            }
        }
    };
    tokio::select! {
        _ = moved(set) => {}
        _ = moved(tags) => {}
        _ = any => {}
        _ = maybe_moved(docker) => {}
        _ = maybe_moved(adopted) => {}
    }
}

/// How long a pane that resolved to no transcript is left alone before the directories are
/// searched again, unless a watched file was written. Deriving a transcript from a working
/// directory is a `read_dir` and up to 64 file heads, and an event-driven rebuild can fire far
/// faster than that — so the miss is what needs a floor. A hit needs none: the answer stays true
/// for as long as the file is there, which is a `stat`.
const CONVERSATION_RETRY: Duration = Duration::from_secs(5);

/// Whether a pane has a conversation, which is whether a transcript resolves — not whether the
/// harness is one Kampr knows. The distinction is the whole defect: a `claude` started a minute
/// ago has no transcript, and a pane that claimed one opened on a blank Conversation view whose
/// `convo.load` answered `not_found`.
#[derive(Default)]
struct Conversations {
    seen: Mutex<HashMap<ConversationKey, Resolved>>,
    /// Whether the last round left an agent pane whose transcript has not appeared yet.
    waiting: std::sync::atomic::AtomicBool,
    /// The session each pane was last seen naming, keyed by global pane id. A harness whose only
    /// handle on its session is the environment its tools carry (pi) names it only while a tool is
    /// running; between tools the marker reads nothing, and re-resolving by directory would latch
    /// onto whoever ran last in it. This is the herd model's half of the stickiness the pump
    /// applies, kept so the panel's title and `has_conversation` cannot name a different session
    /// than the one the pump is serving.
    sticky: Mutex<HashMap<String, Sticky>>,
    /// The files the last round's answers came from, and the directories its misses will be
    /// answered from.
    watched: Mutex<Watched>,
}

type Watched = std::collections::BTreeSet<PathBuf>;

/// What a resolution can be cached against: a pane whose harness, directory *and* session are
/// all the same is the same conversation. The session is the last field, and it is the one that
/// moves when an agent is quit and a fresh one started in the same directory — without it a
/// restarted pane kept advertising the transcript of the run before it for as long as the node
/// lived.
type ConversationKey = (String, String, String);

struct Resolved {
    path: Option<PathBuf>,
    at: Instant,
}
/// The session a pane was last seen naming, with the pane's agent and directory so a stickiness
/// that outlived a harness restart or a `cd` is recognised as stale and dropped.
#[derive(Clone)]
struct Sticky {
    agent: String,
    cwd: String,
    announced: SessionRef,
}

impl Conversations {
    /// `live` collects every key this round touched; [`Self::keep`] then drops the rest, so the
    /// cache cannot outlive the herd it describes.
    fn resolves(
        &self,
        journals: &Journals,
        session: &SessionNode,
        info: &PaneInfo,
        marker: Option<&SessionMarker>,
        live: &mut HashSet<ConversationKey>,
        watched: &mut Watched,
    ) -> Option<PathBuf> {
        if !journals.serves(info.agent.as_deref()) {
            return None;
        }
        watched.extend(journals.watched(info.agent.as_deref(), info.cwd.as_deref().map(Path::new)));
        let mut announced = crate::convo::announced(session, &info.pane_id, marker);
        // The herd model's half of the stickiness the pump applies: a harness that names its
        // session only from the environment its tools carry (pi) reads nothing between tools, and
        // re-resolving by directory would latch onto whoever ran last in it. Keep the session the
        // pane was last seen on, for as long as the pane is the same, until the marker names a
        // different one.
        let pane_key = format!("{}/{}", session.node_id, info.pane_id);
        let (agent, cwd) = (
            info.agent.clone().unwrap_or_default(),
            info.cwd.clone().unwrap_or_default(),
        );
        if announced.is_some() {
            self.sticky.lock().unwrap().insert(
                pane_key.clone(),
                Sticky {
                    agent: agent.clone(),
                    cwd: cwd.clone(),
                    announced: announced.clone().unwrap(),
                },
            );
        } else if journals.sticky(info.agent.as_deref()) && !matches!(info.agent_harness, Harness::Absent) {
            let last = self.sticky.lock().unwrap().get(&pane_key).cloned();
            if let Some(last) = last
                && last.agent == agent
                && last.cwd == cwd
            {
                announced = Some(last.announced);
            }
        }
        let key = (
            agent,
            cwd,
            match announced.as_ref() {
                Some(a) => a.value.clone(),
                // A harness that is absent and one nothing could look for resolve differently, so
                // they may not share a cache entry.
                None => match &info.agent_harness {
                    Harness::Running(p) => format!("{}:{}", p.pid, p.start.as_deref().unwrap_or_default()),
                    Harness::Absent => "absent".into(),
                    Harness::Unknown => String::new(),
                },
            },
        );
        live.insert(key.clone());
        match self.seen.lock().unwrap().get(&key) {
            Some(Resolved { path: Some(path), .. }) if path.is_file() => {
                watched.insert(path.clone());
                return Some(path.clone());
            }
            Some(Resolved { path: None, at }) if at.elapsed() < CONVERSATION_RETRY => return None,
            _ => {}
        }
        let path = journals
            .locate(
                &pane_key,
                info.agent.as_deref(),
                announced.as_ref(),
                info.cwd.as_deref().map(Path::new),
                &info.agent_harness,
            )
            .unwrap_or_default();
        self.seen.lock().unwrap().insert(
            key,
            Resolved {
                path: path.clone(),
                at: Instant::now(),
            },
        );
        watched.extend(path.clone());
        path
    }

    /// Working directories churn and a node runs for weeks.
    fn keep(&self, live: &HashSet<ConversationKey>, live_panes: &HashSet<String>, watched: Watched) {
        *self.watched.lock().unwrap() = watched;
        let mut seen = self.seen.lock().unwrap();
        seen.retain(|key, _| live.contains(key));
        let waiting = seen.values().any(|r| r.path.is_none());
        self.waiting.store(waiting, std::sync::atomic::Ordering::Relaxed);
        self.sticky
            .lock()
            .unwrap()
            .retain(|pane, _| live_panes.contains(pane));
    }

    fn pending(&self) -> bool {
        self.waiting.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn watched(&self) -> Watched {
        std::mem::take(&mut *self.watched.lock().unwrap())
    }

    /// A watched file was written, so a miss may be a hit now.
    fn forget_misses(&self) {
        self.seen.lock().unwrap().retain(|_, r| r.path.is_some());
    }
}

/// A title fold per transcript, kept between rebuilds.
///
/// **The whole-transcript read is what this exists to avoid.** The good names a session has —
/// `ai-title`, `agent-name`, and a `custom-title.json` the operator typed — are in the transcript
/// and nowhere else, and reading one to the end costs 1.0 ms at this machine's median transcript
/// (958 KB of 262) and 26 ms at its largest (29 MB). Paying that per pane per rebuild is what kept
/// the herd off them, and a herd is rebuilt on every structural event. A fold holds its byte
/// cursor, so every look after the first costs the records the file has grown by: **1.9 us**,
/// flat, whatever the transcript's size — beside the 34 us the marker beside it already costs.
///
/// Keyed on the transcript path, and pruned the way [`Conversations`] is: a `/clear` opens a new
/// file under a new session id (#259), so the entry for the old one is dropped on the first round
/// that stops naming it rather than kept for the weeks a node runs.
#[derive(Default)]
struct Names {
    folds: Mutex<HashMap<PathBuf, Box<dyn FacetFold>>>,
}

struct Read {
    title: Option<String>,
    said: Option<SystemTime>,
}

impl Names {
    fn read(
        &self,
        journals: &Journals,
        agent: Option<&str>,
        transcript: &Path,
        marker: Option<&SessionMarker>,
        live: &mut HashSet<PathBuf>,
    ) -> Read {
        live.insert(transcript.to_path_buf());
        let mut folds = self.folds.lock().unwrap();
        let fold = folds
            .entry(transcript.to_path_buf())
            .or_insert_with(|| journals.folder(agent));
        Read {
            title: best_name(fold.titles(transcript, None), marker),
            said: fold.said_at(transcript),
        }
    }

    fn keep(&self, live: &HashSet<PathBuf>) {
        self.folds.lock().unwrap().retain(|path, _| live.contains(path));
    }
}

/// The conversation surface's precedence with the herd's weakest level in place of its own.
///
/// Manual beats generated beats named, exactly as `convo.facets` publishes it — the marker is
/// handed to the fold as `None` and its name substituted here, because the name a harness derived
/// for itself is a real title on the conversation and is refused on the herd ([`chosen_name`],
/// #311). Substituting rather than overriding is the point: a derived name that reached `named`
/// would be resolved and shown wherever a session has no title yet, which is the machine name
/// this path already decided not to say.
fn best_name(mut titles: Titles, marker: Option<&SessionMarker>) -> Option<String> {
    titles.named = marker.and_then(chosen_name).or(titles.named);
    titles.resolve().map(|title| title.text)
}

async fn resumes(session: &SessionNode) -> Option<u32> {
    let native = session.native.clone()?;
    tokio::task::spawn_blocking(move || native.offers_mark())
        .await
        .ok()
        .flatten()
}

async fn build_model(
    sessions: &Sessions,
    journals: &Journals,
    conversations: &Conversations,
    names: &Names,
    update: Option<&str>,
    scan: Option<&crate::listening::Listening>,
    hooks: &crate::hooks::Hooks,
) -> HerdModel {
    let mut nodes = Vec::new();
    let mut panes = Vec::new();
    let mut live = HashSet::new();
    let mut live_panes = HashSet::new();
    let mut titled = HashSet::new();
    let mut watched = Watched::default();
    for session in sessions.all() {
        let health = session.provider.health();
        nodes.push(NodeEntry {
            id: session.node_id.clone(),
            name: session.node_name.clone(),
            kind: "local".into(),
            online: health.online,
            // This process is answering by definition — it is the one assembling the message. A
            // herdr that is down takes the panes and leaves the node able to run a fleet command.
            reachable: Some(true),
            native: session.native.as_ref().map(|_| true),
            muffit: session.muffit.as_ref().map(|_| true),
            claude: session.claude.as_ref().map(|_| true),
            resume: session.native.as_ref().map(|_| true),
            resumes: resumes(&session).await,
            fired: Vec::new(),
            herdr: Some(session.provider.enabled()),
            // **Not a call of its own.** The provider's sweep round-trips this herdr already, so
            // the number is read rather than asked for — one `ping` per session per rebuild was
            // 19/min with four panes busy, for a figure the node was in a position to know
            // (#448). And it is the best of a handful of those readings rather than the latest,
            // because a single one is bimodal at 100 ms (#445) and a number that reads 0.2 or
            // 100 with nothing in between is not a latency an operator can act on.
            rtt_ms: match health.online {
                true => session.provider.rtt_ms(),
                false => None,
            },
            herdr_version: session.provider.herdr_version(),
            build: Some(BUILD.to_string()),
            // Reported by the node it describes, never judged by a hub: only this process knows
            // what it is running and whether its operator allowed it to ask.
            update: update.map(str::to_string),
            detail: health.detail.clone(),
            docker: session.docker.as_ref().and_then(|d| d.reported()),
            containers: containers(&session),
            parent: None,
            via: None,
            order: None,
            tags: Vec::new(),
            ops: crate::manage::offered(
                session.native.is_some(),
                session.node_id == sessions.primary().node_id,
                &sessions.config().search,
                session.claude.as_ref().is_some_and(|c| c.found()),
                &sessions.git().ops(),
            ),
            addrs: scan.map(|s| s.addrs.clone()),
            ports: scan.map(|s| s.ports.clone()),
        });
        // A herdr restart keeps its workspaces and panes (probe #70), so an outage marks the node
        // offline and leaves the last-known panes standing rather than emptying the herd under a
        // client that is about to get them all back.
        let listed: Vec<_> = session
            .registry
            .list_panes()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|info| {
                let processes = match info.muffit {
                    Some(_) => Vec::new(),
                    None => session.pane_processes(&info.pane_id),
                };
                let tui = session.held_muffit(&processes);
                (info, processes, tui)
            })
            .collect();
        // A session whose TUI is in a terminal here is that terminal, not a pane beside it.
        let in_terminals: HashSet<String> = listed
            .iter()
            .filter_map(|(_, _, tui)| tui.as_ref().map(|s| s.id.clone()))
            .collect();
        for (info, processes, tui) in listed {
            if info
                .muffit
                .as_ref()
                .is_some_and(|m| in_terminals.contains(&m.session_id))
            {
                continue;
            }
            live_panes.insert(format!("{}/{}", session.node_id, info.pane_id));
            // The harness's own name for the session, off the marker it writes by pid (#311).
            let marker = journals.marker(&processes);
            let transcript = conversations.resolves(
                journals,
                &session,
                &info,
                marker.as_ref(),
                &mut live,
                &mut watched,
            );
            let muffit = info.muffit.is_some() || tui.is_some();
            let has_conversation = transcript.is_some() || muffit;
            let watchers = session.registry.watcher_count(&info.pane_id);
            watched.extend(marker.as_ref().and_then(|m| m.record.clone()));
            // And the name the session actually goes by, off the transcript the pane is already
            // known to be on — folded from the byte the last rebuild reached rather than read
            // whole. A pane with no transcript yet has only what the marker says.
            let read = transcript
                .as_deref()
                .map(|t| names.read(journals, info.agent.as_deref(), t, marker.as_ref(), &mut titled));
            let spoken = read.as_ref().and_then(|r| r.said);
            let title = read
                .and_then(|r| r.title)
                .or_else(|| marker.as_ref().and_then(chosen_name))
                .or_else(|| tui.as_ref().and_then(|s| s.title.clone()))
                .or_else(|| muffit.then(|| info.label.clone()).flatten());
            let mut entry = PaneEntry::new(&session.node_id, &info, has_conversation)
                // The cheap half, and the one that is true from the moment the harness opens: a
                // pane whose transcript has not been written yet is still a pane this node could
                // serve a conversation for, and a client that waits for the file cannot offer the
                // view to the session somebody is about to start talking to.
                .with_converses(muffit || journals.serves(info.agent.as_deref()))
                .with_watchers(watchers)
                .with_title(title);
            entry.ports = scan.and_then(|s| s.of_pane(processes.iter().map(|p| p.pid)));
            // The harness's own answer beats the screen. Herdr's status comes from regexes over
            // a pane's rendered output (#355), and its evidence buffer only records titles
            // written *after* it attached the label — never backfilled — so a harness that
            // titles itself too early leaves herdr publishing `idle` indefinitely at a pane
            // whose title says working (#360). `idle` from a scrape is never evidence, only the
            // absence of a match. This costs nothing: the marker is already in hand for the
            // title.
            // And where a harness writes no status file at all, what it wrote into its own
            // terminal title. omp publishes its run state there and herdr carries no manifest for
            // it, so an omp pane reports `idle` through a whole working turn and through an
            // approval dialog — measured, with `agent explain` returning no rules ([#485](#)).
            // A native harness that reports over `OSC 7501` is a step ahead of its marker (#610),
            // and the only one of the two that tells done and errors from idle (#600).
            if let Some(tui) = &tui {
                entry.agent = Some(kampr_muffit::AGENT.into());
                entry.agent_status = kampr_muffit::agent_status(tui);
            } else if let Some(native) = info.native.as_ref()
                && let Some(program) = native.program.as_ref()
                && let Some(folded) = program.fold()
            {
                if folded.state == ProgramState::Working && shell_left(program, marker.as_ref()) {
                    entry.agent_status = if native.unread {
                        AgentStatus::Done
                    } else {
                        AgentStatus::Idle
                    };
                }
            } else {
                let said = kampr_journal::title_status(info.agent.as_deref(), info.terminal_title.as_deref());
                entry.agent_status = settled_status(entry.agent_status, marker.as_ref(), said);
            }
            entry.updated_at = conversation_moved(spoken, marker.as_ref());
            entry.tags = sessions.tags().of(&entry.id);
            entry.ask = crate::asking::of_pane(&session, hooks, &info.pane_id, &entry.id);
            panes.push(entry);
        }
    }
    let present: HashSet<String> = panes.iter().map(|p| p.id.clone()).collect();
    sessions.tags().seen(&present, |pane| tags_judged(sessions, pane));
    conversations.keep(&live, &live_panes, watched);
    names.keep(&titled);
    HerdModel { nodes, panes }
}

/// Whether a pane missing from the herd is gone, or only out of sight with the herdr that has it.
fn tags_judged(sessions: &Sessions, pane: &str) -> bool {
    let Some(session) = sessions.route(pane) else {
        return false;
    };
    let local = session.local_pane(pane).unwrap_or_default();
    session.online()
        || local.starts_with(kampr_native::PREFIX)
        || local.starts_with(kampr_native::FLEET_PREFIX)
}

/// When the conversation last moved: the last thing said in it, or the run starting if that is
/// later — a `--continue` is the operator touching the pane even before it says anything.
///
/// Read off the harness's own files, so every node that looks — this one, the one that replaces it
/// on a restart, a hub relaying either — gives the same answer. Not the transcript's mtime: an idle
/// Claude leaves it alone for minutes (270 s measured) and then appends bookkeeping for days — a
/// `bridge-session` per Remote Control reconnect among them — with nothing said.
fn conversation_moved(said: Option<SystemTime>, marker: Option<&SessionMarker>) -> Option<String> {
    let started = marker.and_then(|m| m.started.at());
    let at = time::OffsetDateTime::from(said.max(started)?);
    at.replace_nanosecond(0)
        .ok()?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}

/// The pane's status once the harness has had its say.
///
/// `done` is the one word the marker cannot correct. Herdr synthesises it for a pane that
/// finished `working`→`idle` while **unfocused** (#357) — the operator's unread flag — and a
/// finished Claude session writes `idle` at that same moment. The two agree: `done` *is* `idle`,
/// plus the half the marker never knew. Taking the marker's word here throws the unread flag
/// away, and `Idle` renders grey with no status mark at all, which is what "when an agent is done
/// done it doesn't show anything" looked like from a phone.
///
/// Every other word still wins, `busy` over `done` included — a pane that has started again is
/// not one waiting to be read.
fn settled_status(seen: AgentStatus, marker: Option<&SessionMarker>, said: Option<&str>) -> AgentStatus {
    let harness = marker
        .and_then(|m| m.status.as_deref())
        .or(said)
        .and_then(harness_status);
    match harness {
        Some(AgentStatus::Idle) if seen == AgentStatus::Done => AgentStatus::Done,
        Some(status) => status,
        None => seen,
    }
}

/// Whether Claude has ended its turn and only a shell it started is still up. It reports that as
/// `working` over `OSC 7501`, on the root and on the shell's own record, and its marker as `shell`,
/// which a subagent or a `!` command never is (#729). The marker is some milliseconds behind when
/// the next turn starts, so a root that has just said a bare `working` is believed over it.
fn shell_left(program: &ProgramRecords, marker: Option<&SessionMarker>) -> bool {
    marker.and_then(|m| m.status.as_deref()) == Some("shell")
        && program
            .get("")
            .is_some_and(|root| root.state != ProgramState::Working || root.msg.is_some())
}

/// What the harness says it is doing, mapped onto the herd's five.
///
/// `waiting` is the one worth having. Herdr can reach `blocked` — its manifests carry rules for
/// it (#355) — but only by matching a regex against the screen, and its answer when nothing
/// matches is `idle`, published with as much confidence as a match (#360). A harness saying so
/// itself needs no prompt to be on screen and no rule to have been written for it. `shell` is
/// idle with a background shell task, which is idle to anyone deciding where to look. A word
/// this does not know leaves the pane's existing status alone rather than flattening it.
fn harness_status(word: &str) -> Option<AgentStatus> {
    match word {
        "busy" => Some(AgentStatus::Working),
        "waiting" => Some(AgentStatus::Blocked),
        "idle" | "shell" => Some(AgentStatus::Idle),
        _ => None,
    }
}

/// The harness's own name for a session, when it is a name somebody chose.
///
/// Claude derives one the moment a session opens — the working directory's basename
/// and two hex characters, `kampr-44` — and it is what a pane is called before a word
/// has been said in it. It identifies nothing a person would recognise, and it sits in
/// the naming template *above* the workspace label the operator did choose. A name a
/// person set is a different thing and still wins; `nameSource` is measured as `auto`,
/// `derived` and absent (#311), and none of those is a person.
fn chosen_name(marker: &SessionMarker) -> Option<String> {
    match marker.name_source.as_deref() {
        Some("auto" | "derived") | None => None,
        Some(_) => marker.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    /// Every subscriber — each client's diff, each open conversation, the hooks, push — wakes on a
    /// publish, and a transcript being written rebuilds the herd several times a second.
    #[test]
    fn a_rebuild_that_changed_nothing_wakes_nobody() {
        use kampr_core::provider::PaneInfo;
        let model = |label: &str| super::HerdModel {
            nodes: Vec::new(),
            panes: vec![kampr_core::wire::PaneEntry::new(
                "01J",
                &PaneInfo {
                    pane_id: "w1:p1".into(),
                    label: Some(label.into()),
                    ..PaneInfo::default()
                },
                false,
            )],
        };
        let (herd, mut seen) = tokio::sync::watch::channel(std::sync::Arc::new(super::HerdModel::default()));
        super::publish(&herd, model("a"));
        assert!(seen.has_changed().unwrap());
        seen.borrow_and_update();
        super::publish(&herd, model("a"));
        assert!(!seen.has_changed().unwrap(), "the same herd woke its subscribers");
        super::publish(&herd, model("b"));
        assert!(seen.has_changed().unwrap(), "a changed herd woke nobody");
        assert_eq!(seen.borrow().panes[0].label.as_deref(), Some("b"));
    }

    #[test]
    fn a_pane_no_transcript_stamps_is_unread_again_when_it_finishes_again() {
        use kampr_core::provider::{AgentStatus, PaneInfo};
        let dir = tempfile::tempdir().unwrap();
        let reads = crate::reads::Reads::load(dir.path().join("reads.json"));
        let mut stamps = super::Stamps::default();
        let round = |stamps: &mut super::Stamps, status| {
            let mut model = super::HerdModel {
                nodes: Vec::new(),
                panes: vec![kampr_core::wire::PaneEntry::new(
                    "01J",
                    &PaneInfo {
                        pane_id: "w1:p1".into(),
                        agent: Some("codex".into()),
                        agent_status: status,
                        ..PaneInfo::default()
                    },
                    false,
                )],
            };
            super::settle(stamps, &reads, &mut model);
            model.panes.remove(0)
        };

        let first = round(&mut stamps, AgentStatus::Done);
        reads.mark(&first.id, first.updated_at.clone());
        assert_eq!(
            round(&mut stamps, AgentStatus::Done).agent_status,
            AgentStatus::Idle
        );
        round(&mut stamps, AgentStatus::Working);

        assert_eq!(
            round(&mut stamps, AgentStatus::Done).agent_status,
            AgentStatus::Done,
            "it worked and finished again, and nobody has read that"
        );
    }

    use super::*;
    use crate::caps::SessionEntry;

    /// **The wait is armed before the session set is read, and a session that appears in between
    /// still has to wake the loop.** Those are two separate moments — `build_model` walks every
    /// session and asks its herdr for panes and a round trip — and a `session.create` that landed
    /// in the gap used to announce itself to nobody: `Notify::notify_waiters` keeps nothing for a
    /// waiter that has not arrived yet, the next `reconcile` finds nothing further changed and so
    /// says nothing either, and the herd sat a whole `HERD_RECONCILE` behind the ack that had
    /// already promised the session was in it. Held open on purpose with three seconds in front
    /// of the wait, the live test failed three runs out of three with exactly the message CI
    /// reported.
    #[tokio::test]
    async fn a_session_that_appears_before_the_wait_is_armed_still_wakes_the_herd() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::bootstrap("testnode");
        config.muffit.enabled = Some(false);
        config.docker.enabled = Some(false);
        config.herdr.socket = dir.path().join("herdr.sock").display().to_string();
        config.native.root = dir.path().join("native").display().to_string();
        let sessions = Sessions::open(&config, dir.path());

        let mut changes = herd_changes(&sessions);
        assert!(sessions.apply(Ok(vec![SessionEntry {
            name: "agents".into(),
            running: true,
            socket_path: Some(dir.path().join("sessions/agents/herdr.sock")),
        }])));

        tokio::time::timeout(Duration::from_millis(500), wait_for_change(&mut changes))
            .await
            .expect("a session that appeared while the model was being built woke nobody");
    }

    fn named(name: &str, source: Option<&str>) -> SessionMarker {
        SessionMarker {
            agent: "claude".into(),
            pid: 1,
            session: "s".into(),
            cwd: None,
            name: Some(name.into()),
            name_source: source.map(str::to_string),
            status: None,
            transcript: None,
            record: None,
            started: kampr_journal::Started::Unknown,
        }
    }

    #[test]
    fn a_name_the_harness_derived_for_itself_is_not_what_the_pane_is_called() {
        assert_eq!(chosen_name(&named("kampr-44", Some("derived"))), None);
        assert_eq!(chosen_name(&named("kampr-1f", Some("auto"))), None);
        assert_eq!(chosen_name(&named("kampr-44", None)), None);
    }

    fn saying(status: Option<&str>) -> SessionMarker {
        SessionMarker {
            status: status.map(str::to_string),
            ..named("n", Some("derived"))
        }
    }

    /// The state herdr cannot see: a pane blocked on a prompt and a pane that has finished look
    /// identical on screen, so a scrape calls both idle.
    #[test]
    fn a_harness_that_says_it_is_waiting_is_blocked_rather_than_idle() {
        assert_eq!(harness_status("waiting"), Some(AgentStatus::Blocked));
        assert_eq!(harness_status("busy"), Some(AgentStatus::Working));
        assert_eq!(harness_status("idle"), Some(AgentStatus::Idle));
        assert_eq!(harness_status("shell"), Some(AgentStatus::Idle));
    }

    /// Herdr's `done` is `idle` with the half a marker cannot see: nobody has looked yet. The
    /// harness has nothing to correct there, and demoting it takes the operator's unread flag off
    /// a pane that just finished.
    #[test]
    fn a_harness_saying_idle_does_not_take_the_unread_flag_off_a_pane_that_finished() {
        for word in ["idle", "shell"] {
            assert_eq!(
                settled_status(AgentStatus::Done, Some(&saying(Some(word))), None),
                AgentStatus::Done
            );
        }
        assert_eq!(
            settled_status(AgentStatus::Working, Some(&saying(Some("idle"))), None),
            AgentStatus::Idle,
            "the screen is still the thing a harness saying `idle` is there to correct"
        );
        assert_eq!(
            settled_status(AgentStatus::Done, Some(&saying(Some("busy"))), None),
            AgentStatus::Working,
            "a pane that has started again is not one waiting to be read"
        );
        assert_eq!(
            settled_status(AgentStatus::Done, Some(&saying(Some("waiting"))), None),
            AgentStatus::Blocked
        );
        assert_eq!(
            settled_status(AgentStatus::Done, Some(&saying(Some("compacting"))), None),
            AgentStatus::Done
        );
        assert_eq!(settled_status(AgentStatus::Done, None, None), AgentStatus::Done);
    }

    /// **The only signal an `omp` pane has.** herdr carries no detection manifest for it — `agent
    /// explain` returns no rules at all — so the pane reports `idle` through a whole working turn
    /// and through an approval dialog. What omp does publish is its terminal title, and the
    /// adapter reads the run state off the separator in it.
    #[test]
    fn a_harness_herdr_has_no_rules_for_is_taken_at_its_own_terminal_titles_word() {
        assert_eq!(
            settled_status(AgentStatus::Idle, None, Some("busy")),
            AgentStatus::Working
        );
        assert_eq!(
            settled_status(AgentStatus::Idle, None, Some("waiting")),
            AgentStatus::Blocked
        );
        // The marker is the stronger signal and keeps its precedence: a title is what a harness
        // with no marker at all has to offer.
        assert_eq!(
            settled_status(AgentStatus::Idle, Some(&saying(Some("busy"))), Some("idle")),
            AgentStatus::Working
        );
    }

    /// A word from a newer harness than this one leaves the pane as it was. Flattening an
    /// unrecognised state to `Unknown` would throw away herdr's answer to keep our own silence.
    #[test]
    fn a_status_this_node_does_not_know_leaves_the_pane_alone() {
        assert_eq!(harness_status("compacting"), None);
        assert_eq!(
            settled_status(AgentStatus::Working, Some(&saying(None)), None),
            AgentStatus::Working
        );
    }

    fn levels(manual: Option<&str>, generated: Option<&str>, named: Option<&str>) -> Titles {
        Titles {
            manual: manual.map(str::to_string),
            generated: generated.map(str::to_string),
            named: named.map(str::to_string),
        }
    }

    /// The cost the herd used to accept for refusing `kampr-44`: two Claude panes in one workspace
    /// fell through to the workspace label and rendered identically. The real name was in the
    /// transcript all along.
    #[test]
    fn a_name_the_harness_derived_never_displaces_the_one_the_transcript_carries() {
        let derived = named("kampr-44", Some("derived"));

        assert_eq!(
            best_name(
                levels(None, Some("Inferring a pane's width"), None),
                Some(&derived)
            )
            .as_deref(),
            Some("Inferring a pane's width")
        );
        assert_eq!(
            best_name(levels(None, None, Some("kampr-queue")), Some(&derived)).as_deref(),
            Some("kampr-queue"),
            "an `agent-name` off the transcript is a name too, and it outranks nothing at all"
        );
        assert_eq!(
            best_name(Titles::default(), Some(&derived)),
            None,
            "and with nothing in the transcript the pane is still not called what it called itself"
        );
    }

    /// The same order `convo.facets` publishes, so the herd and the conversation cannot disagree
    /// about what a session is called.
    #[test]
    fn a_title_the_operator_typed_outranks_every_title_a_machine_made() {
        let chosen = named("the release", Some("user"));

        assert_eq!(
            best_name(
                levels(
                    Some("the width inference rewrite"),
                    Some("Inferring a pane's width"),
                    Some("kampr-fb")
                ),
                Some(&chosen),
            )
            .as_deref(),
            Some("the width inference rewrite")
        );
        assert_eq!(
            best_name(
                levels(None, Some("Inferring a pane's width"), None),
                Some(&chosen)
            )
            .as_deref(),
            Some("Inferring a pane's width"),
            "a name is the weakest level even when a person set it, exactly as the conversation has it"
        );
        assert_eq!(
            best_name(Titles::default(), Some(&chosen)).as_deref(),
            Some("the release")
        );
        assert_eq!(best_name(Titles::default(), None), None);
    }

    /// The fold is handed no marker on purpose: its own weakest level is the marker's name
    /// whatever that name is, and a `derived` one reaching it would be resolved and shown — the
    /// machine name this path already refuses.
    #[test]
    fn a_name_the_harness_derived_does_not_reach_the_fold_as_the_session_title() {
        let home = tempfile::tempdir().expect("a home");
        let project = home.path().join(".claude/projects/-home-u-demo");
        std::fs::create_dir_all(&project).expect("a project");
        let transcript = project.join("3c9e7a10-0000-4000-8000-0000000000f3.jsonl");
        std::fs::write(&transcript, "{\"type\":\"user\",\"uuid\":\"u1\"}\n").expect("a transcript");
        let journals = kampr_journal::registry_from_home(home.path(), Ledger::ephemeral());

        assert_eq!(
            Names::default()
                .read(
                    &journals,
                    Some("claude"),
                    &transcript,
                    Some(&named("kampr-44", Some("derived"))),
                    &mut HashSet::new(),
                )
                .title,
            None,
            "an untitled session is not called what the harness called itself"
        );
        assert_eq!(
            Names::default()
                .read(
                    &journals,
                    Some("claude"),
                    &transcript,
                    Some(&named("the release", Some("user"))),
                    &mut HashSet::new(),
                )
                .title
                .as_deref(),
            Some("the release"),
            "and a name a person set still lands, at the level the conversation puts it"
        );
    }

    /// A node runs for weeks and a session ends. Every `/clear` opens a transcript under a new
    /// session id (#259), so a cache keyed on the path collects one entry per session the machine
    /// has ever had unless the round that stops naming one drops it.
    #[test]
    fn a_title_fold_for_a_transcript_no_pane_is_on_any_more_is_dropped() {
        let home = tempfile::tempdir().expect("a home");
        let project = home.path().join(".claude/projects/-home-u-demo");
        std::fs::create_dir_all(&project).expect("a project");
        let transcript = project.join("3c9e7a10-0000-4000-8000-0000000000f1.jsonl");
        std::fs::write(
            &transcript,
            "{\"type\":\"ai-title\",\"aiTitle\":\"the width inference rewrite\"}\n",
        )
        .expect("a transcript");
        let journals = kampr_journal::registry_from_home(home.path(), Ledger::ephemeral());

        let names = Names::default();
        let mut live = HashSet::new();
        for _ in 0..2 {
            assert_eq!(
                names
                    .read(&journals, Some("claude"), &transcript, None, &mut live)
                    .title
                    .as_deref(),
                Some("the width inference rewrite")
            );
        }
        assert_eq!(
            names.folds.lock().unwrap().len(),
            1,
            "two looks at one transcript are one fold, or the cursor would restart every rebuild"
        );

        names.keep(&live);
        assert_eq!(names.folds.lock().unwrap().len(), 1);

        names.keep(&HashSet::new());
        assert_eq!(
            names.folds.lock().unwrap().len(),
            0,
            "a round that named no transcript at all leaves nothing behind"
        );
    }

    #[test]
    fn a_name_somebody_chose_is_still_what_the_pane_is_called() {
        assert_eq!(
            chosen_name(&named("the release", Some("user"))).as_deref(),
            Some("the release")
        );
    }
}
