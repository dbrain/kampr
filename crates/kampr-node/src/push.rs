mod desks;

use crate::approvals::Approvals;
use crate::asking;
use crate::auto::{Engine, catalog};
use crate::herd::HerdModel;
use crate::pending;
use crate::sessions::Sessions;
use kampr_auth::Store;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::{Approval, PaneAsk, PaneEntry};
use kampr_push::{
    Agent, Ask, Change, Choice, Kind, Notification, Outcome, Reach, Sender, TAG_RULE, Told, Vapid,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

/// How many changes may be queued for batching before a further one has to wait.
///
/// A notification is a *summary of now*, so a backlog of them is worthless by the time it drains —
/// bounding the queue is the honest behaviour. A change that does not fit is not recorded as
/// notified, so the next herd update re-derives it in full ([`watch_herd`]).
const QUEUE: usize = 64;

/// The node's push channel.
///
/// `None` for the VAPID key is the whole of "this node cannot push": a Tier 0 origin is not a
/// secure context, so no browser on it can even register a service worker, and advertising
/// `caps.push` there would be offering a control that fails at the last step (findings §3.7).
/// One queue per notification kind.
///
/// **Not one queue carrying both.** The collection window folds everything that lands inside it
/// into a single change, and folding a `done` into a `blocked` would produce a payload naming
/// panes of both kinds under one of the two tags — which is exactly the "silently unsays the
/// rest" failure the set-not-edge rule exists to prevent, arriving from a new direction.
#[derive(Clone)]
struct Feeds {
    blocked: mpsc::Sender<Change>,
    done: mpsc::Sender<Change>,
    adoption: mpsc::Sender<Change>,
    approval: mpsc::Sender<Change>,
}

impl Feeds {
    /// `None` is what goes straight out, being no set.
    fn of(&self, kind: Kind) -> Option<&mpsc::Sender<Change>> {
        Some(match kind {
            Kind::Blocked => &self.blocked,
            Kind::Done => &self.done,
            Kind::Adoption => &self.adoption,
            Kind::Approval => &self.approval,
            Kind::Rule => return None,
        })
    }
}

struct Queues {
    blocked: mpsc::Receiver<Change>,
    done: mpsc::Receiver<Change>,
    adoption: mpsc::Receiver<Change>,
    approval: mpsc::Receiver<Change>,
}

pub struct Push {
    vapid: Option<Arc<Vapid>>,
    sender: Option<Sender>,
    changes: Option<Feeds>,
    pub desks: desks::Desks,
}

impl std::fmt::Debug for Push {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Push")
            .field("available", &self.available())
            .finish()
    }
}

impl Push {
    pub fn disabled() -> Self {
        Self {
            vapid: None,
            sender: None,
            changes: None,
            desks: desks::Desks::default(),
        }
    }

    /// `reach` is [`Reach::Public`] everywhere a node is built. It is a parameter rather than a
    /// constant because a test that runs its own push service runs it on loopback, which is the
    /// one address a real endpoint may never be.
    pub fn new(vapid: Arc<Vapid>, reach: Reach) -> Result<Self, kampr_push::SenderError> {
        Ok(Self {
            sender: Some(Sender::new(vapid.clone(), reach)?),
            vapid: Some(vapid),
            changes: None,
            desks: desks::Desks::default(),
        })
    }

    pub fn available(&self) -> bool {
        self.vapid.is_some()
    }

    /// What a browser passes as `applicationServerKey`. Absent rather than empty when this node
    /// cannot push, so a client cannot accidentally subscribe against nothing.
    pub fn public_key(&self) -> Option<String> {
        self.vapid.as_ref().map(|v| v.public_key_b64())
    }

    fn feed(&mut self) -> Queues {
        let (feeds, queues) = feeds(QUEUE);
        self.changes = Some(feeds);
        queues
    }

    /// A test-visible hand-delivery of one change: the batching and the fan-out are the parts
    /// worth proving, and they are the same code either way.
    pub async fn deliver(&self, store: &Store, change: &Change) -> usize {
        self.desks.deliver(store, change).await;
        let Some(sender) = &self.sender else {
            return 0;
        };
        let now = kampr_auth::now();
        // The cleared panes are looked up too, and for the same reason the outstanding ones are:
        // a device eligible for a pane is a device that was told about it, and that is who is owed
        // the payload that takes the prompt down. A pane that has closed is still a row in the
        // rules table, so this answers for one that is gone from the herd.
        let mut eligible: HashMap<String, Vec<kampr_auth::PushSubscription>> = HashMap::new();
        let needs = change.kind.min_payload_version();
        for pane in change.panes() {
            match store.push_targets(pane, now, needs).await {
                Ok(mut targets) => {
                    if change.kind == Kind::Approval {
                        persons_only(store, &mut targets).await;
                    }
                    eligible.insert(pane.to_string(), targets);
                }
                Err(e) => warn!(pane = %pane, error = %e, "could not read push targets"),
            }
        }
        let mut sent = 0;
        for (target, note) in kampr_push::per_target(change, &eligible) {
            sent += usize::from(posted(sender, store, &target, &note).await);
        }
        sent
    }

    /// What a rule says, to every device that has not muted `subject`. One with buttons is for those
    /// whose press would be taken.
    pub(crate) async fn tell(&self, store: &Store, subject: &str, told: Told) {
        self.out(store, subject, Notification::told(told)).await;
    }

    pub(crate) async fn untell(&self, store: &Store, tag: String) {
        self.out(store, TAG_RULE, Notification::untold(tag)).await;
    }

    async fn out(&self, store: &Store, subject: &str, note: Notification) {
        self.desks.tell(store, subject, &note).await;
        let Some(sender) = &self.sender else { return };
        let needs = Kind::Rule.min_payload_version();
        let mut targets = match store.push_targets(subject, kampr_auth::now(), needs).await {
            Ok(targets) => targets,
            Err(e) => return warn!(error = %e, "could not read push targets"),
        };
        if note.act.is_some() {
            persons_only(store, &mut targets).await;
        }
        let each = targets.iter().map(|target| posted(sender, store, target, &note));
        futures_util::future::join_all(each).await;
    }

    /// Whether a rule's words would reach anybody.
    pub(crate) async fn heard(&self, store: &Store) -> bool {
        let needs = Kind::Rule.min_payload_version();
        let subscribed = store.push_targets(TAG_RULE, kampr_auth::now(), needs).await;
        self.desks.any() || (self.sender.is_some() && subscribed.is_ok_and(|to| !to.is_empty()))
    }
}

async fn posted(
    sender: &Sender,
    store: &Store,
    target: &kampr_auth::PushSubscription,
    note: &Notification,
) -> bool {
    match sender.send(target, note).await {
        Outcome::Delivered => {
            let _ = store.mark_push_sent(&target.id, kampr_auth::now()).await;
            true
        }
        Outcome::Gone => {
            let _ = store.forget_push_endpoint(&target.endpoint).await;
            false
        }
        Outcome::Failed => false,
    }
}

/// An approval is answered by a person's own device, so a read-only one is not woken for it.
async fn persons_only(store: &Store, targets: &mut Vec<kampr_auth::PushSubscription>) {
    let mut kept = Vec::with_capacity(targets.len());
    for target in targets.drain(..) {
        if let Ok(Some(device)) = store.device(&target.device_id).await
            && device.role == kampr_auth::Role::Full
        {
            kept.push(target);
        }
    }
    *targets = kept;
}

fn feeds(depth: usize) -> (Feeds, Queues) {
    let (blocked, blocked_rx) = mpsc::channel(depth);
    let (done, done_rx) = mpsc::channel(depth);
    let (adoption, adoption_rx) = mpsc::channel(depth);
    let (approval, approval_rx) = mpsc::channel(depth);
    (
        Feeds {
            blocked,
            done,
            adoption,
            approval,
        },
        Queues {
            blocked: blocked_rx,
            done: done_rx,
            adoption: adoption_rx,
            approval: approval_rx,
        },
    )
}

struct PushCtx {
    push: Arc<Push>,
    store: Store,
    sessions: Arc<Sessions>,
    hooks: Arc<crate::hooks::Hooks>,
    approvals: Arc<Approvals>,
    autos: Arc<Engine>,
    herd: watch::Receiver<Arc<HerdModel>>,
    queues: Queues,
}

/// Starts the push channel, returning it and the two tasks that drive it.
///
/// The watcher is **one per node**, not one per connected client: three phones watching the same
/// herd is still one agent going blocked, and a per-session watcher would send three.
pub fn start(
    vapid: Option<Arc<Vapid>>,
    store: Store,
    sessions: Arc<Sessions>,
    hooks: Arc<crate::hooks::Hooks>,
    approvals: Arc<Approvals>,
    autos: Arc<Engine>,
    herd: watch::Receiver<Arc<HerdModel>>,
) -> (Arc<Push>, Vec<tokio::task::JoinHandle<()>>) {
    // Absent rather than offered and failing: a node whose sender would not build cannot push, and
    // `hello` says so, so the subscribe button is never drawn (ARCHITECTURE §3). A client that
    // notifies off its own socket is told either way.
    let mut push = match vapid.map(|vapid| Push::new(vapid, Reach::Public)) {
        Some(Ok(push)) => push,
        Some(Err(e)) => {
            tracing::error!(error = %e, "web push is unavailable: the sender would not build");
            Push::disabled()
        }
        None => Push::disabled(),
    };
    if let Some(vapid) = &push.vapid {
        info!(key = %vapid.public_key_b64(), subject = %vapid.subject(), "web push is available");
    }
    let queues = push.feed();
    let push = Arc::new(push);
    let ctx = PushCtx {
        push: push.clone(),
        store,
        sessions,
        hooks,
        approvals,
        autos,
        herd,
        queues,
    };
    let tasks = vec![tokio::spawn(run(ctx))];
    (push, tasks)
}

async fn run(ctx: PushCtx) {
    let PushCtx {
        push,
        store,
        sessions,
        hooks,
        approvals,
        autos,
        herd,
        queues,
    } = ctx;
    let feeds = push.changes.clone().expect("a live push channel has a feed");
    let asking = tokio::spawn(watch_approvals(
        approvals,
        autos.clone(),
        herd.clone(),
        feeds.approval.clone(),
    ));
    let watcher = tokio::spawn(watch_herd(herd, sessions, hooks, autos, feeds));
    // A window per kind, not one: a `done` landing beside a `blocked` must not hold the question
    // back, and none may be folded into another's payload.
    let quiet = tokio::spawn(pipeline(push.clone(), store.clone(), queues.done));
    let adoption = tokio::spawn(pipeline(push.clone(), store.clone(), queues.adoption));
    let approval = tokio::spawn(pipeline(push.clone(), store.clone(), queues.approval));
    pipeline(push, store, queues.blocked).await;
    quiet.abort();
    adoption.abort();
    approval.abort();
    asking.abort();
    watcher.abort();
}

async fn pipeline(push: Arc<Push>, store: Store, mut changes: mpsc::Receiver<Change>) {
    while let Some(change) = kampr_push::collect(&mut changes, kampr_push::WINDOW).await {
        let sent = push.deliver(&store, &change).await;
        debug!(
            kind = ?change.kind,
            outstanding = change.outstanding.len(),
            fresh = change.fresh.len(),
            cleared = change.cleared.len(),
            sent,
            "push change delivered"
        );
    }
}

/// Turns the herd model into changes to each notification kind's set.
///
/// **The model is the source of truth, and the per-pane `pane.agent_status_changed` subscription
/// only makes it arrive sooner.** A missed event costs one poll interval here and nothing else,
/// which is exactly why the subscription is safe to rebuild whenever the agent-pane set moves.
///
/// **Both edges matter.** A pane that left a set is why a prompt answered at the desk used to sit
/// on a phone until somebody tapped it: the rising edge was the only thing anybody sent, and one
/// tag per kind means the last notification stands until another replaces it. A `done` falls the
/// same way — the operator focusing the pane at the desk is what destroys herdr's marker (#357,
/// #396), and the phone has to be told.
///
/// **One pass over the herd, two sets, two baselines.** They are tracked separately so a change
/// one kind could not queue never advances the other's baseline, and so a herd rebuild that moved
/// only one of them wakes only the devices that kind reaches.
async fn watch_herd(
    mut herd: watch::Receiver<Arc<HerdModel>>,
    sessions: Arc<Sessions>,
    hooks: Arc<crate::hooks::Hooks>,
    autos: Arc<Engine>,
    out: Feeds,
) {
    let mut rules = autos.subscribe();
    let mut previously: HashMap<Kind, HashMap<String, Option<String>>> = HashMap::new();
    // The question each blocked pane was last known to be asking: between two of them the pane
    // stands blocked on nothing for a moment.
    let mut last_asked: HashMap<String, String> = HashMap::new();
    loop {
        let moved = tokio::select! {
            moved = herd.changed() => moved,
            moved = rules.changed() => moved,
        };
        if moved.is_err() {
            return;
        }
        let model = herd.borrow_and_update().clone();
        for kind in [Kind::Blocked, Kind::Done, Kind::Adoption] {
            let seen = previously.entry(kind).or_default();
            let now: HashMap<String, Option<String>> = match kind {
                Kind::Adoption => failing_adoptions(&model)
                    .filter(|a| autos.shows_adoption(&model, &a.pane))
                    .map(|a| (a.pane, None))
                    .collect(),
                kind => model
                    .panes
                    .iter()
                    .filter(|p| p.agent_status == status_for(kind))
                    .filter(|p| autos.shows(trigger_for(kind), &model, p))
                    .map(|p| (p.id.clone(), standing(kind, p).map(|ask| ask.id.clone())))
                    .collect(),
            };
            // A pane that stayed in the set is not a change, and rebuilding the herd every three
            // seconds is not either. Leaving early here is also what keeps `question_for` — a read
            // against a real herdr, per outstanding pane — off the poll path.
            if now == *seen {
                continue;
            }
            // The pane that asks something else without ever leaving the set is news too. One whose
            // first question is only learnt late has been told of already, without its words.
            let mut fresh = HashSet::new();
            let mut updated = HashSet::new();
            for (pane, ask) in &now {
                match seen.get(pane) {
                    None => fresh.insert(pane.clone()),
                    Some(before) if before == ask => continue,
                    Some(_)
                        if ask.is_some()
                            && last_asked
                                .get(pane)
                                .is_some_and(|last| Some(last) != ask.as_ref()) =>
                    {
                        fresh.insert(pane.clone())
                    }
                    Some(_) => updated.insert(pane.clone()),
                };
            }
            let cleared: HashSet<String> = seen.keys().filter(|p| !now.contains_key(*p)).cloned().collect();
            let mut outstanding = Vec::with_capacity(now.len());
            if kind == Kind::Adoption {
                outstanding.extend(failing_adoptions(&model).filter(|a| now.contains_key(&a.pane)));
            }
            for pane in model
                .panes
                .iter()
                .filter(|p| kind != Kind::Adoption && now.contains_key(&p.id))
            {
                outstanding.push(Agent {
                    pane: pane.id.clone(),
                    node: pane.node_id.clone(),
                    agent: pane.agent.clone(),
                    label: pane.label.clone().or_else(|| pane.workspace.clone()),
                    title: pane.title.clone(),
                    detail: detail_for(kind, pane, &sessions, &hooks).await,
                    ask: standing(kind, pane).map(answerable),
                });
            }
            // Newest first: a batch is titled by its first agent, and the one that just changed
            // is the one the operator is being told about.
            outstanding.sort_by_cached_key(|agent| {
                std::cmp::Reverse(
                    model
                        .pane(&agent.pane)
                        .and_then(|p| p.updated_at.as_deref())
                        .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok()),
                )
            });
            // Bounded on purpose, and what a full queue costs is a *delay* rather than a
            // notification: this kind's baseline is left where it was, so the next herd update
            // re-derives the same change against the same baseline and offers it again. The
            // queued changes in front of it are the older news, and they are about to drain
            // anyway.
            let Some(out) = out.of(kind) else { continue };
            match out.try_send(Change {
                kind,
                outstanding,
                fresh,
                cleared,
                updated,
            }) {
                Ok(()) => {
                    if kind == Kind::Blocked {
                        last_asked.retain(|pane, _| now.contains_key(pane));
                        last_asked.extend(
                            now.iter()
                                .filter_map(|(pane, ask)| Some((pane.clone(), ask.clone()?))),
                        );
                    }
                    *seen = now;
                }
                Err(_) => debug!(
                    ?kind,
                    "push queue is full; this change waits for the next herd update"
                ),
            }
        }
    }
}

/// Every adopted container whose adoption is failing, on any node in the herd: the hub's herd
/// carries each peer's containers, so a failure on a peer reaches the hub's devices.
fn failing_adoptions(model: &HerdModel) -> impl Iterator<Item = Agent> + '_ {
    model.nodes.iter().flat_map(|node| {
        node.containers.iter().filter_map(move |c| {
            Some(Agent {
                pane: format!("{}/docker:{}", node.id, c.name),
                node: node.id.clone(),
                agent: None,
                label: Some(c.name.clone()),
                title: None,
                detail: Some(c.adopt_error.clone()?),
                ask: None,
            })
        })
    })
}

fn standing(kind: Kind, pane: &PaneEntry) -> Option<&PaneAsk> {
    pane.ask.as_ref().filter(|_| kind == Kind::Blocked)
}

fn answerable(ask: &PaneAsk) -> Ask {
    Ask {
        id: ask.id.clone(),
        options: ask
            .options
            .iter()
            .map(|o| Choice {
                key: o.key.clone(),
                label: o.label.clone(),
                text: o.text,
            })
            .collect(),
    }
}

/// What a rule names the set a kind is of.
fn trigger_for(kind: Kind) -> &'static str {
    match kind {
        Kind::Blocked => catalog::BLOCKED,
        _ => catalog::DONE,
    }
}

fn status_for(kind: Kind) -> AgentStatus {
    match kind {
        Kind::Blocked => AgentStatus::Blocked,
        Kind::Done | Kind::Adoption | Kind::Approval | Kind::Rule => AgentStatus::Done,
    }
}

/// The one line under an agent's name, which is a different fact for each kind.
///
/// **The finished case reads nothing.** Its honest analogue of the question would be the agent's
/// closing message, and resolving that means locating and parsing the transcript — 1.99 s on a
/// 30.7 MB one (#409), inside a 900 ms window, for every pane that finished at once. The working
/// directory is already in the herd model, tells three simultaneous agents apart, and is not a
/// guess about what the agent did.
async fn detail_for(
    kind: Kind,
    pane: &PaneEntry,
    sessions: &Sessions,
    hooks: &crate::hooks::Hooks,
) -> Option<String> {
    match kind {
        Kind::Blocked => match &pane.ask {
            Some(ask) => Some(ask.text.clone()),
            None => question_for(sessions, hooks, &pane.id, pane.agent.as_deref()).await,
        },
        Kind::Done => pane.cwd.as_deref().map(|cwd| home_relative(cwd, home())),
        Kind::Adoption | Kind::Approval | Kind::Rule => None,
    }
}

/// The pending agent approvals as a set, like any other kind's (docs/28): one appearing buzzes the
/// operator's phones, one answered anywhere takes the notification down. Not from the herd, so on
/// its own watch.
async fn watch_approvals(
    approvals: Arc<Approvals>,
    autos: Arc<Engine>,
    herd: watch::Receiver<Arc<HerdModel>>,
    out: mpsc::Sender<Change>,
) {
    let (mut changed, mut rules) = (approvals.subscribe(), autos.subscribe());
    let mut seen = HashSet::new();
    loop {
        let mut pending = approvals.pending(kampr_auth::now());
        pending.retain(|a| autos.shows_ask(&herd.borrow(), a));
        if let Some(change) = approval_change(&seen, &pending, &herd.borrow())
            && out.try_send(change).is_ok()
        {
            seen = pending.into_iter().map(|a| a.id).collect();
        }
        // A pending approval lapses with nothing announcing it, so the set is looked at again
        // every so often as well.
        tokio::select! {
            moved = changed.changed() => if moved.is_err() { return },
            moved = rules.changed() => if moved.is_err() { return },
            () = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
        }
    }
}

fn approval_change(seen: &HashSet<String>, pending: &[Approval], herd: &HerdModel) -> Option<Change> {
    let now: HashSet<String> = pending.iter().map(|a| a.id.clone()).collect();
    if now == *seen {
        return None;
    }
    let mut outstanding: Vec<Agent> = pending.iter().map(|a| approval_agent(a, herd)).collect();
    outstanding.reverse();
    Some(Change {
        kind: Kind::Approval,
        fresh: now.difference(seen).cloned().collect(),
        cleared: seen.difference(&now).cloned().collect(),
        updated: HashSet::new(),
        outstanding,
    })
}

fn approval_agent(a: &Approval, herd: &HerdModel) -> Agent {
    let (summary, whole) = asking::fitted(&a.summary);
    let options = match whole {
        true => [("allow", "Allow"), ("deny", "Deny")]
            .map(|(key, label)| Choice {
                key: key.into(),
                label: label.into(),
                text: false,
            })
            .into(),
        false => Vec::new(),
    };
    Agent {
        pane: a.id.clone(),
        node: herd
            .node(&a.node)
            .map_or_else(|| a.node.clone(), |n| n.name.clone()),
        agent: Some(a.grant.clone()),
        label: a.session.clone(),
        title: None,
        detail: Some(summary),
        ask: Some(Ask {
            id: a.id.clone(),
            options,
        }),
    }
}

fn home() -> Option<&'static str> {
    static HOME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| std::env::var("HOME").ok())
        .as_deref()
        .filter(|home| !home.is_empty())
}

/// `~/dev/kampr` rather than `/home/dbrain/dev/kampr`: a lock screen has one line for this, and
/// the prefix every path shares is the part that carries no information.
fn home_relative(path: &str, home: Option<&str>) -> String {
    match home.and_then(|home| path.strip_prefix(home)) {
        Some("") => "~".to_string(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// The question, read the same way the `pending` message reads it — off the screen, because
/// Claude publishes nothing about a pending request until after it is answered (probe #42).
async fn question_for(
    sessions: &Sessions,
    hooks: &crate::hooks::Hooks,
    global: &str,
    agent: Option<&str>,
) -> Option<String> {
    if let Some(asked) = asking::standing(sessions, hooks, global) {
        return Some(asked.text);
    }
    let session = sessions.route(global)?;
    let local = session.local_pane(global)?;
    let screen = pending::Screen::of(&session, &local);
    if let Some(found) = pending::read(&screen, &local, agent).await {
        return Some(found.question);
    }
    match screen.drawn {
        pending::Drawn::Native(native) => native
            .program(&local)
            .filter(|p| p.state == kampr_core::program::ProgramState::Blocked)
            .and_then(|p| p.message),
        pending::Drawn::Herdr(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use kampr_core::provider::PaneInfo;
    use std::time::Duration;

    fn approval(id: &str) -> Approval {
        Approval {
            id: id.into(),
            grant: "Claude on dev".into(),
            session: None,
            action: "start".into(),
            node: "01NODE".into(),
            cwd: None,
            also: None,
            pane: None,
            summary: format!("run {id}"),
            state: kampr_core::wire::ApprovalState::Pending,
            at: 0,
            expires_at: 600,
        }
    }

    /// The set rule every kind keeps: a new approval is news, one answered anywhere is cleared,
    /// and the same set twice is nothing.
    #[test]
    fn pending_approvals_move_as_a_set_newest_first() {
        let empty = HerdModel::default();
        let named = Approval {
            session: Some("~/dev/kampr".into()),
            ..approval("a")
        };
        let first = approval_change(&HashSet::new(), &[named], &empty).unwrap();
        assert_eq!(first.fresh, HashSet::from(["a".to_string()]));
        assert_eq!(first.outstanding[0].detail.as_deref(), Some("run a"));
        assert_eq!(
            first.outstanding[0].label.as_deref(),
            Some("~/dev/kampr"),
            "the session that asked, beside its grant"
        );

        let seen = HashSet::from(["a".to_string()]);
        assert!(approval_change(&seen, &[approval("a")], &empty).is_none());
        let both = approval_change(&seen, &[approval("a"), approval("b")], &empty).unwrap();
        let order: Vec<&str> = both.outstanding.iter().map(|a| a.pane.as_str()).collect();
        assert_eq!((order, both.fresh.len()), (vec!["b", "a"], 1));
        let answered = approval_change(&seen, &[], &empty).unwrap();
        assert_eq!(answered.cleared, seen);
        assert!(answered.outstanding.is_empty());
    }

    fn herd(status: AgentStatus, panes: &[&str]) -> HerdModel {
        HerdModel {
            nodes: Vec::new(),
            panes: panes
                .iter()
                .map(|id| {
                    PaneEntry::new(
                        "01J",
                        &PaneInfo {
                            pane_id: (*id).to_string(),
                            agent: Some("claude".into()),
                            agent_status: status,
                            cwd: Some("/srv/build/kampr".into()),
                            ..PaneInfo::default()
                        },
                        false,
                    )
                })
                .map(|pane| PaneEntry {
                    title: Some(format!("Session {}", pane.id)),
                    ..pane
                })
                .collect(),
        }
    }

    fn blocked_herd(panes: &[&str]) -> HerdModel {
        herd(AgentStatus::Blocked, panes)
    }

    /// A change, or a named failure. `recv().await` on a watcher that has stopped sending the
    /// edge under test hangs forever, and a test that hangs stalls the suite instead of reporting
    /// what is missing.
    async fn next(queued: &mut mpsc::Receiver<Change>, what: &str) -> Change {
        match tokio::time::timeout(Duration::from_secs(2), queued.recv()).await {
            Ok(Some(change)) => change,
            _ => panic!("no change arrived: {what}"),
        }
    }

    fn sessions() -> Arc<Sessions> {
        let mut config = Config::bootstrap("push");
        config.muffit.enabled = Some(false);
        config.docker.enabled = Some(false);
        config.herdr.socket = "/nowhere/kampr-push-test.sock".into();
        config.native.root = "/nowhere/native".into();
        config.herdr.binary = "/nowhere/kampr-push-test-herdr".into();
        Sessions::open(&config, std::path::Path::new("/nowhere/state"))
    }

    async fn asked_of_native(script: &str) -> Option<String> {
        let root = tempfile::Builder::new().prefix("kp").tempdir_in("/tmp").unwrap();
        let _keepers = kampr_testkit::Keepers::under(root.path());
        let mut config = Config::bootstrap("push");
        config.muffit.enabled = Some(false);
        config.docker.enabled = Some(false);
        config.herdr.socket = "/nowhere/kampr-push-test.sock".into();
        config.herdr.binary = "/nowhere/kampr-push-test-herdr".into();
        config.native.root = root.path().display().to_string();
        config.native.keeper = kampr_testkit::keeper().display().to_string();
        config.native.launch = "detached".into();
        let sessions = Sessions::open(&config, std::path::Path::new("/nowhere/state"));
        let hooks = crate::hooks::unserved();
        let native = sessions.primary().native.clone().expect("a native provider");
        let pane = native
            .create(kampr_native::NewSession {
                argv: ["sh", "-c", script].map(String::from).to_vec(),
                cols: 80,
                rows: 24,
                ..Default::default()
            })
            .await
            .expect("a session");
        let global = sessions.primary().global_pane(&pane);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let asked = loop {
            let asked = question_for(&sessions, &hooks, &global, Some("claude")).await;
            if asked.is_some() || tokio::time::Instant::now() > deadline {
                break asked;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        native.close(&pane).expect("hung up");
        native.shutdown();
        asked
    }

    /// A blocked native session's notification carries its question, read off the screen the
    /// node keeps for it: there is no herdr here to ask. Where the screen shows no dialog the
    /// detector reads, it is what the harness said it is waiting for over `OSC 7501` (#600).
    #[tokio::test]
    async fn a_native_sessions_question_is_read_off_its_own_screen_or_its_own_report() {
        for (script, want) in [
            (
                "printf 'Allow this command?\\n\\n1) Yes\\n2) No\\n'; exec sleep 600",
                "Allow this command?",
            ),
            (
                "printf '\\033]7501;state=blocked:app=claude-code:kind=question:msg=YW5zd2VyOiBQaWNrIG9uZQ==\\007'; exec sleep 600",
                "answer: Pick one",
            ),
            (
                "printf '\\033]7501;state=working:app=claude-code\\007\\033]7501;state=blocked:id=agent-1:kind=permission:msg=YXBwcm92ZSBCYXNo\\007'; exec sleep 600",
                "approve Bash",
            ),
        ] {
            assert_eq!(asked_of_native(script).await.as_deref(), Some(want), "{script}");
        }
    }

    /// docs/24 test 4: a worker's `blocked` is the pane's, and the pane going blocked is one push
    /// however many records then say so, re-say it, or clear while another still asks.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_workers_block_raises_one_push_whatever_its_records_do_after() {
        let root = tempfile::Builder::new().prefix("kp").tempdir_in("/tmp").unwrap();
        let _keepers = kampr_testkit::Keepers::under(root.path().join("native"));
        let mut config = Config::bootstrap("push");
        config.muffit.enabled = Some(false);
        config.docker.enabled = Some(false);
        config.herdr.socket = "/nowhere/kampr-push-test.sock".into();
        config.herdr.binary = "/nowhere/kampr-push-test-herdr".into();
        config.native.root = root.path().join("native").display().to_string();
        config.native.keeper = kampr_testkit::keeper().display().to_string();
        config.native.launch = "detached".into();
        config.journals.home = root.path().display().to_string();
        config.hooks.socket = root.path().join("hooks.sock").display().to_string();
        let node = crate::state::Node::start(config, &root.path().join("state"))
            .await
            .expect("a node");
        let (feeds, mut queues) = feeds(16);
        let watcher = tokio::spawn(watch_herd(
            node.subscribe_herd(),
            node.sessions.clone(),
            node.hooks.clone(),
            node.auto.clone(),
            feeds,
        ));
        let report = |fields: &str| format!("printf '\\033]7501;{fields}\\007'; sleep 1; ");
        let script = [
            "state=working:app=claude-code",
            "state=blocked:id=agent-1:kind=permission:msg=YXBwcm92ZQ==",
            "state=blocked:id=agent-1:kind=permission:msg=YXBwcm92ZSBhZ2Fpbg==",
            "state=blocked:id=agent-2:kind=permission:msg=c2Vjb25k",
            "state=clear:id=agent-1",
            "state=blocked:id=agent-1:kind=permission:msg=dGhpcmQ=",
        ]
        .map(report)
        .concat()
            + "exec sleep 600";
        let native = node.sessions.primary().native.clone().expect("a native provider");
        let pane = native
            .create(kampr_native::NewSession {
                argv: ["sh", "-c", &script].map(String::from).to_vec(),
                cols: 80,
                rows: 24,
                ..Default::default()
            })
            .await
            .expect("a session");
        let global = node.sessions.primary().global_pane(&pane);

        let first = next(&mut queues.blocked, "the worker's block").await;
        assert!(first.fresh.contains(&global), "{:?}", first.fresh);
        assert_eq!(
            first
                .outstanding
                .iter()
                .find(|a| a.pane == global)
                .and_then(|a| a.detail.as_deref()),
            Some("approve")
        );
        let rest = tokio::time::timeout(Duration::from_secs(7), queues.blocked.recv()).await;
        native.close(&pane).expect("hung up");
        watcher.abort();
        assert!(
            rest.is_err(),
            "a record that changed while the pane stayed blocked raised another push: {rest:?}"
        );
    }

    #[tokio::test]
    async fn a_hooks_question_is_the_notifications_before_any_screen_is_read() {
        let hooks = crate::hooks::unserved();
        let pane = "01JHOOKED/n:01hooked";
        hooks.asking(
            pane,
            &serde_json::json!({
                "tool_name": "Bash", "tool_use_id": "toolu_push",
                "tool_input": { "command": "rm -rf build", "description": "Clean the build" },
            }),
        );
        assert_eq!(
            question_for(&sessions(), &hooks, pane, Some("claude"))
                .await
                .as_deref(),
            Some("Bash: rm -rf build\nClean the build")
        );
    }

    struct Watched {
        herd: watch::Sender<Arc<HerdModel>>,
        blocked: mpsc::Receiver<Change>,
        done: mpsc::Receiver<Change>,
        adoption: mpsc::Receiver<Change>,
        task: tokio::task::JoinHandle<()>,
        autos: Arc<Engine>,
        _state: tempfile::TempDir,
    }

    fn watching(depth: usize) -> Watched {
        let (feeds, queues) = feeds(depth);
        let (herd, herd_rx) = watch::channel(Arc::new(HerdModel::default()));
        let state = tempfile::tempdir().expect("a state directory");
        let autos = Engine::open(state.path());
        let task = tokio::spawn(watch_herd(
            herd_rx,
            sessions(),
            crate::hooks::unserved(),
            autos.clone(),
            feeds,
        ));
        Watched {
            herd,
            blocked: queues.blocked,
            done: queues.done,
            adoption: queues.adoption,
            task,
            autos,
            _state: state,
        }
    }

    fn adoptions(failing: &[(&str, &str, Option<&str>)]) -> HerdModel {
        let mut nodes: Vec<kampr_core::wire::NodeEntry> = Vec::new();
        for (node, name, why) in failing {
            let at = match nodes.iter().position(|n| n.id == *node) {
                Some(at) => at,
                None => {
                    nodes.push(
                        serde_json::from_value(serde_json::json!({
                            "id": node, "name": node, "kind": "local", "online": true
                        }))
                        .unwrap(),
                    );
                    nodes.len() - 1
                }
            };
            nodes[at].containers.push(kampr_core::wire::ContainerEntry {
                name: (*name).into(),
                child: Some(format!("{node}-c-{name}")),
                adopt_error: why.map(str::to_string),
                ..Default::default()
            });
        }
        HerdModel {
            nodes,
            panes: Vec::new(),
        }
    }

    /// Once per failure episode: a supervisor retrying the same failing adoption rebuilds the
    /// herd every time, and only the adoption starting to fail, or getting better, is a change.
    #[tokio::test]
    async fn an_adoption_that_starts_failing_is_told_once_and_again_when_it_recovers() {
        let mut watched = watching(16);

        watched
            .herd
            .send_replace(Arc::new(adoptions(&[("01J", "db", None), ("01P", "web", None)])));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(watched.adoption.try_recv().is_err(), "nothing is failing");

        watched.herd.send_replace(Arc::new(adoptions(&[
            ("01J", "db", None),
            ("01P", "web", Some("web no longer exists")),
        ])));
        let failing = next(&mut watched.adoption, "a peer's adoption started failing").await;
        assert_eq!(failing.kind, Kind::Adoption);
        assert_eq!(failing.fresh.iter().collect::<Vec<_>>(), vec!["01P/docker:web"]);
        let named = &failing.outstanding[0];
        assert_eq!(named.label.as_deref(), Some("web"));
        assert_eq!(named.detail.as_deref(), Some("web no longer exists"));

        for why in [
            "web no longer exists",
            "kampr could not be copied into web: no space",
        ] {
            watched
                .herd
                .send_replace(Arc::new(adoptions(&[("01P", "web", Some(why))])));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            watched.adoption.try_recv().is_err(),
            "a retry failing again is not news"
        );

        watched
            .herd
            .send_replace(Arc::new(adoptions(&[("01P", "web", None)])));
        let back = next(&mut watched.adoption, "the adoption recovered").await;
        watched.task.abort();
        assert!(back.fresh.is_empty() && back.outstanding.is_empty());
        assert_eq!(back.cleared.iter().collect::<Vec<_>>(), vec!["01P/docker:web"]);
        assert!(watched.blocked.try_recv().is_err() && watched.done.try_recv().is_err());
    }

    /// A queue smaller than the changes arriving at it.
    ///
    /// `try_send` drops the *value being sent*, so a full queue costs the newest change — and if
    /// the baseline were advanced anyway, the panes in that change would never be offered again
    /// for as long as they stayed blocked. A blocked agent nobody is told about is the whole
    /// feature failing quietly.
    #[tokio::test]
    async fn a_change_that_did_not_fit_the_queue_is_offered_again_rather_than_recorded_as_notified() {
        let panes = ["w1:p1", "w1:p2", "w1:p3", "w1:p4", "w1:p5"];
        let mut watched = watching(1);

        let mut seen: HashSet<String> = HashSet::new();
        for at in 1..=panes.len() {
            watched.herd.send_replace(Arc::new(blocked_herd(&panes[..at])));
            while let Ok(Some(change)) =
                tokio::time::timeout(Duration::from_millis(200), watched.blocked.recv()).await
            {
                seen.extend(change.outstanding.into_iter().map(|p| p.pane));
            }
        }
        // One last update with nothing new in it: a change that was dropped is re-derived from the
        // same baseline, so the pane it named still arrives.
        watched.herd.send_replace(Arc::new(blocked_herd(&panes)));
        while let Ok(Some(change)) =
            tokio::time::timeout(Duration::from_millis(200), watched.blocked.recv()).await
        {
            seen.extend(change.outstanding.into_iter().map(|p| p.pane));
        }
        watched.task.abort();

        let expected: HashSet<String> = panes.iter().map(|p| format!("01J/{p}")).collect();
        assert_eq!(
            seen, expected,
            "every pane that is still blocked is notified about"
        );
    }

    /// And the edge rule the queue fix must not undo: a pane that was already blocked is not a
    /// change, however many times the herd is rebuilt under it. This is also what keeps the
    /// per-pane `question_for` read off the three-second poll.
    #[tokio::test]
    async fn a_pane_that_was_already_blocked_is_not_notified_about_again() {
        let mut watched = watching(16);

        let model = Arc::new(blocked_herd(&["w1:p1"]));
        for _ in 0..3 {
            watched.herd.send_replace(model.clone());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        watched.task.abort();

        let mut count = 0;
        while watched.blocked.try_recv().is_ok() {
            count += 1;
        }
        assert_eq!(
            count, 1,
            "three rebuilds of one blocked pane are one notification"
        );
    }

    #[tokio::test]
    async fn a_rule_decides_who_is_in_a_set_and_changing_it_is_news_at_once() {
        let mut watched = watching(16);
        watched.autos.switched("blocked", false);
        watched.herd.send_replace(Arc::new(blocked_herd(&["w1:p1"])));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(watched.blocked.try_recv().is_err(), "told against the rules");
        watched.autos.switched("blocked", true);
        let told = next(&mut watched.blocked, "the rule was switched on").await;
        assert_eq!(told.fresh.len(), 1);
        watched.autos.switched("blocked", false);
        let told = next(&mut watched.blocked, "the rule was switched off").await;
        watched.task.abort();
        assert_eq!((told.outstanding.len(), told.cleared.len()), (0, 1));
    }

    /// The falling edge, which nothing used to send. A pane answered anywhere — at the desk, in
    /// the TUI, on another phone — leaves the blocked set, and that is a change the devices which
    /// were told about it have to hear.
    #[tokio::test]
    async fn a_pane_that_stops_being_blocked_is_a_change_naming_it_as_cleared() {
        let mut watched = watching(16);

        watched
            .herd
            .send_replace(Arc::new(blocked_herd(&["w1:p1", "w2:p1"])));
        let first = next(&mut watched.blocked, "two panes blocked").await;
        assert_eq!(first.fresh.len(), 2);
        assert!(first.cleared.is_empty());

        watched.herd.send_replace(Arc::new(blocked_herd(&["w2:p1"])));
        let second = next(&mut watched.blocked, "one of the two was answered").await;
        watched.task.abort();

        assert!(second.fresh.is_empty(), "an answer is not news to alert about");
        assert_eq!(
            second.cleared.iter().collect::<Vec<_>>(),
            vec!["01J/w1:p1"],
            "the answered pane is named so the devices that saw it can be found"
        );
        assert_eq!(
            second
                .outstanding
                .iter()
                .map(|p| p.pane.as_str())
                .collect::<Vec<_>>(),
            vec!["01J/w2:p1"],
            "and the one still waiting stays named, or the phone loses it too"
        );
    }

    /// The last one going is the case the whole feature exists for: nothing outstanding is still
    /// a change, and it is the one that takes the prompt off the phone.
    #[tokio::test]
    async fn the_last_blocked_pane_being_answered_is_still_a_change() {
        let mut watched = watching(16);

        watched.herd.send_replace(Arc::new(blocked_herd(&["w1:p1"])));
        next(&mut watched.blocked, "the pane blocked").await;
        watched.herd.send_replace(Arc::new(HerdModel::default()));
        let change = next(&mut watched.blocked, "the last blocked pane was answered").await;
        watched.task.abort();

        assert!(change.outstanding.is_empty());
        assert_eq!(change.cleared.len(), 1);
    }

    /// The other half of the feature. herdr's `done` is a pane that finished `working`→`idle`
    /// while nobody was looking at it (#357) — the operator's unread flag — and it now reaches
    /// the phone on its own queue, carrying where it ran.
    #[tokio::test]
    async fn a_pane_that_finished_unwatched_is_a_change_of_its_own_kind() {
        let mut watched = watching(16);

        watched
            .herd
            .send_replace(Arc::new(herd(AgentStatus::Done, &["w1:p1"])));
        let change = next(&mut watched.done, "a pane finished").await;
        watched.task.abort();

        assert_eq!(change.kind, Kind::Done);
        assert_eq!(change.fresh.len(), 1);
        assert_eq!(change.outstanding[0].pane, "01J/w1:p1");
        assert_eq!(
            change.outstanding[0].detail.as_deref(),
            Some("/srv/build/kampr"),
            "where it ran is what tells three finished agents apart"
        );
        assert_eq!(
            change.outstanding[0].title.as_deref(),
            Some("Session 01J/w1:p1"),
            "the session's name is what the operator calls it"
        );
    }

    /// A batch is titled by its first agent, so the first has to be the one that just finished
    /// rather than whichever pane herdr happens to list first.
    #[tokio::test]
    async fn a_batch_lists_the_newest_finish_first() {
        let mut watched = watching(16);
        let mut model = herd(AgentStatus::Done, &["w1:p1", "w1:p2", "w1:p3", "w1:p4"]);
        for (pane, at) in model.panes.iter_mut().zip([
            Some("2026-10-14T09:00:00Z"),
            Some("2026-10-14T09:00:00.5Z"),
            None,
            Some("2026-10-14T08:00:00Z"),
        ]) {
            pane.updated_at = at.map(str::to_string);
        }

        watched.herd.send_replace(Arc::new(model));
        let change = next(&mut watched.done, "four panes finished").await;
        watched.task.abort();

        let order: Vec<&str> = change.outstanding.iter().map(|a| a.pane.as_str()).collect();
        assert_eq!(order, ["01J/w1:p2", "01J/w1:p1", "01J/w1:p4", "01J/w1:p3"]);
    }

    /// And it falls the same way. Focusing the pane at the desk is the one thing that destroys
    /// herdr's `done` marker (#357, #396), so a phone still showing it is showing something the
    /// operator has already dealt with.
    #[tokio::test]
    async fn a_finished_pane_that_was_seen_at_the_desk_is_a_change_naming_it_as_cleared() {
        let mut watched = watching(16);

        watched
            .herd
            .send_replace(Arc::new(herd(AgentStatus::Done, &["w1:p1"])));
        next(&mut watched.done, "a pane finished").await;
        watched
            .herd
            .send_replace(Arc::new(herd(AgentStatus::Idle, &["w1:p1"])));
        let change = next(&mut watched.done, "the operator focused it at the desk").await;
        watched.task.abort();

        assert!(change.outstanding.is_empty());
        assert_eq!(change.cleared.iter().collect::<Vec<_>>(), vec!["01J/w1:p1"]);
    }

    /// **The reason there are two queues and not one.** A finished agent and a blocked one land
    /// in the same herd update all the time — one agent finishing while another asks a question
    /// is the ordinary case — and the collection window folds everything on a queue into a single
    /// payload under a single tag. One queue would have produced a notification naming both under
    /// one of the two tags, which is the set-not-edge rule failing from a new direction.
    #[tokio::test]
    async fn a_finished_pane_and_a_blocked_one_in_the_same_update_never_share_a_payload() {
        let mut watched = watching(16);

        let mut model = blocked_herd(&["w1:p1"]);
        model.panes.extend(herd(AgentStatus::Done, &["w2:p1"]).panes);
        watched.herd.send_replace(Arc::new(model));

        let blocked = next(&mut watched.blocked, "one pane blocked").await;
        let done = next(&mut watched.done, "another finished in the same update").await;
        watched.task.abort();

        assert_eq!(blocked.kind, Kind::Blocked);
        assert_eq!(
            blocked
                .outstanding
                .iter()
                .map(|p| p.pane.as_str())
                .collect::<Vec<_>>(),
            vec!["01J/w1:p1"],
        );
        assert_eq!(done.kind, Kind::Done);
        assert_eq!(
            done.outstanding
                .iter()
                .map(|p| p.pane.as_str())
                .collect::<Vec<_>>(),
            vec!["01J/w2:p1"],
        );
    }

    /// A blocked pane going quiet must not disturb the finished set's baseline, and the other way
    /// round. Shared state between the two is how one kind's queue pressure silences the other.
    #[tokio::test]
    async fn one_kinds_set_moving_is_not_a_change_to_the_other() {
        let mut watched = watching(16);

        watched.herd.send_replace(Arc::new(blocked_herd(&["w1:p1"])));
        next(&mut watched.blocked, "the pane blocked").await;
        watched
            .herd
            .send_replace(Arc::new(herd(AgentStatus::Done, &["w2:p1"])));
        next(&mut watched.done, "another pane finished").await;
        let cleared = next(&mut watched.blocked, "the blocked pane was answered").await;
        watched.task.abort();

        assert_eq!(cleared.kind, Kind::Blocked);
        assert!(
            watched.done.try_recv().is_err(),
            "the finished set did not move, so nothing on its queue should have"
        );
    }

    /// Pure, and taking the home rather than reading it: a test that sets `HOME` sets it for
    /// every other test in the binary, and the one next door asserts a path that is *not*
    /// shortened.
    #[test]
    fn a_path_under_the_operators_home_is_shortened_and_anything_else_is_left_alone() {
        let home = Some("/home/nobody");
        assert_eq!(home_relative("/home/nobody/dev/kampr", home), "~/dev/kampr");
        assert_eq!(home_relative("/home/nobody", home), "~");
        assert_eq!(home_relative("/srv/build", home), "/srv/build");
        assert_eq!(
            home_relative("/home/nobodyelse/dev", home),
            "/home/nobodyelse/dev",
            "a prefix match is not a path match"
        );
        assert_eq!(
            home_relative("/srv/build", None),
            "/srv/build",
            "a node with no HOME shortens nothing rather than guessing one"
        );
    }
}
