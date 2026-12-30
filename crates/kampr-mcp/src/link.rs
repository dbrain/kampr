use crate::run::Run;
use anyhow::{anyhow, bail};
use kampr_client::{Client, Event, HistoryEntry, HubOffer, ManageError, Managed, Session, State};
use kampr_core::wire::{ApprovalState, FindMatch, NodeEntry, PaneEntry};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

const GREETED: Duration = Duration::from_secs(10);
const LISTED: Duration = Duration::from_secs(10);
const PAINTED: Duration = Duration::from_secs(3);
const PROMPTED: Duration = Duration::from_secs(15);
const ANSWERED: Duration = Duration::from_secs(5);
/// How long a run that has just left the herd may take to show up in its machine's history.
const ARCHIVED: Duration = Duration::from_secs(5);
/// The most of this agent's ended runs it is shown, newest first.
const ENDED_SHOWN: usize = 20;
/// How long a refusal of typed input has to arrive before the input is taken as delivered.
const HEARD: Duration = Duration::from_millis(800);
/// As long as the hub keeps an approval pending (`kampr_node::approvals::PATIENCE`).
pub(crate) const APPROVAL: Duration = Duration::from_secs(600);

/// The hub turned this grant away: it was revoked, or ran out.
#[derive(Debug, thiserror::Error)]
#[error("the herd refused this agent's grant: it was revoked, or it ran out")]
pub struct Refused;

/// Where a command typed into a shell stands: the prompts the shell had drawn and the lines it had
/// printed before it.
pub struct Typed {
    prompts: u32,
    lines: usize,
}

impl Typed {
    pub fn prompts(&self) -> u32 {
        self.prompts
    }
}

pub enum Stopped {
    Now,
    AlreadyEnded,
}

/// One agent's socket to the herd, as the grant's own device.
pub struct Link {
    client: Client,
    herd: Session,
    grant: String,
    watched: Mutex<HashSet<String>>,
    /// This machine's hub, when it is only this machine's own herd that is reached.
    unpaired: Option<HubOffer>,
}

impl Link {
    /// `label` tells the operator which of this machine's agents is asking.
    pub async fn open(session: Session, grant: String, label: Option<String>) -> anyhow::Result<Self> {
        let link = Self {
            herd: session.clone(),
            client: Client::labelled(session, label),
            grant,
            watched: Mutex::new(HashSet::new()),
            unpaired: None,
        };
        let mut events = link.client.events();
        let deadline = Instant::now() + GREETED;
        while !link.client.state().herd.known {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Ok(Event::Refused { .. })) => return Err(Refused.into()),
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
                Ok(Err(RecvError::Closed)) | Err(_) => bail!("the herd did not answer within {GREETED:?}"),
            }
        }
        Ok(link)
    }

    pub fn beside(mut self, hub: Option<HubOffer>) -> Self {
        self.unpaired = hub;
        self
    }

    /// Why machines the operator knows are missing here, when that is so.
    pub fn missing(&self) -> Option<String> {
        let hub = self.unpaired.as_ref()?;
        Some(format!(
            "This is only this machine's own herd. Its hub is {} ({}), which the client here is not paired with, so \
             the hub's other machines cannot be reached. The operator can get a pairing code from the hub, run \
             `kampr connect --code <code>` on this machine, and then reconnect this MCP server.",
            hub.name, hub.address.origin
        ))
    }

    /// The herd as this agent's device reaches it, for what goes over HTTP.
    pub(crate) fn herd(&self) -> &Session {
        &self.herd
    }

    pub fn grant(&self) -> &str {
        &self.grant
    }

    pub fn nodes(&self) -> Vec<NodeEntry> {
        self.client
            .state()
            .herd
            .ordered_nodes()
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn node(&self, named: &str) -> anyhow::Result<NodeEntry> {
        let nodes = self.nodes();
        let wanted = named.trim();
        if let Some(node) = nodes
            .iter()
            .find(|n| n.id == wanted || n.name.eq_ignore_ascii_case(wanted))
        {
            return Ok(node.clone());
        }
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        let missing = self.missing().map(|why| format!(". {why}")).unwrap_or_default();
        bail!(
            "no node is called {wanted:?}; the herd has {}{missing}",
            names.join(", ")
        )
    }

    pub fn node_name(&self, id: &str) -> String {
        self.client
            .state()
            .herd
            .node(id)
            .map_or_else(|| id.to_string(), |n| n.name.clone())
    }

    pub async fn session(&self, id: &str) -> anyhow::Result<Run> {
        let live = self.client.state().herd.pane(id).cloned();
        match live {
            Some(pane) => Ok(Run::Live(Box::new(pane))),
            None => self.ended(id).await.map(|e| Run::Ended(Box::new(e))),
        }
    }

    async fn ended(&self, id: &str) -> anyhow::Result<HistoryEntry> {
        let node = id
            .rsplit_once('/')
            .map(|(node, _)| node)
            .filter(|node| self.keeps_history(node))
            .ok_or_else(|| anyhow!("{id} is not a session in the herd"))?;
        let deadline = Instant::now() + ARCHIVED;
        loop {
            let listed = self
                .manage(json!({ "op": "history.list", "node": node, "ids": [id] }))
                .await?;
            if let Some(entry) = listed.history.into_iter().flatten().find(|e| e.id == id) {
                return Ok(entry);
            }
            if Instant::now() >= deadline {
                bail!("{id} is not a session in the herd, nor in its machine's history");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    fn keeps_history(&self, node: &str) -> bool {
        self.client
            .state()
            .herd
            .node(node)
            .is_some_and(|n| n.ops.iter().any(|op| op == "history.list"))
    }

    /// The sessions this grant started, live and ended, in the order they were started.
    pub async fn own(&self) -> Vec<Run> {
        let live: Vec<PaneEntry> = self
            .client
            .state()
            .herd
            .panes
            .iter()
            .filter(|p| p.fleet.as_ref().and_then(|f| f.grant.as_deref()) == Some(self.grant.as_str()))
            .cloned()
            .collect();
        let asked = self
            .nodes()
            .into_iter()
            .filter(|n| n.is_reachable() && self.keeps_history(&n.id))
            .map(|n| {
                self.manage(json!({
                    "op": "history.list", "node": n.id, "grant": self.grant, "limit": ENDED_SHOWN,
                }))
            });
        // A machine that cannot answer leaves its ended runs out rather than the whole listing.
        let mut ended: Vec<HistoryEntry> = futures_util::future::join_all(asked)
            .await
            .into_iter()
            .filter_map(|listed| listed.ok()?.history)
            .flatten()
            .filter(|e| !live.iter().any(|p| p.id == e.id))
            .collect();
        ended.sort_by_key(|e| std::cmp::Reverse(e.ended_unix));
        ended.truncate(ENDED_SHOWN);
        let mut own: Vec<Run> = live
            .into_iter()
            .map(|p| Run::Live(Box::new(p)))
            .chain(ended.into_iter().map(|e| Run::Ended(Box::new(e))))
            .collect();
        own.sort_by_key(Run::started_unix);
        own
    }

    pub async fn run(
        &self,
        node: &NodeEntry,
        command: &str,
        cwd: Option<&str>,
        tags: &[String],
    ) -> anyhow::Result<String> {
        self.start(node, json!({ "command": command }), cwd, tags).await
    }

    /// Starts a shell for later commands and waits for its first prompt.
    pub async fn shell(
        &self,
        node: &NodeEntry,
        cwd: Option<&str>,
        tags: &[String],
    ) -> anyhow::Result<String> {
        let id = self.start(node, json!({ "shell": true }), cwd, tags).await?;
        self.until(LISTED, |s| {
            let fleet = s.herd.pane(&id)?.fleet.as_ref()?;
            (fleet.state == "idle").then_some(())
        })
        .await
        .ok_or_else(|| anyhow!("{id} started and its shell never reached a prompt"))?;
        Ok(id)
    }

    /// Types a command into one of this agent's shells at its prompt, and says where its output
    /// will start and which prompt it will end at.
    pub async fn type_in(&self, id: &str, command: &str) -> anyhow::Result<Typed> {
        let pane = match self.session(id).await? {
            Run::Live(pane) => pane,
            Run::Ended(_) => bail!("{id} has ended and left the herd; start another shell"),
        };
        let fleet = pane
            .fleet
            .as_ref()
            .ok_or_else(|| anyhow!("{id} is not a session an agent started"))?;
        if fleet.grant.as_deref() != Some(self.grant.as_str()) {
            bail!("{id} is not one of this agent's shells, so nothing was typed into it");
        }
        let Some(shell) = fleet.shell else {
            bail!("{id} is a one-off command, not a shell; start a shell with shell: true");
        };
        if fleet.state != "idle" {
            bail!(
                "{id} is busy ({}), so nothing was typed into it; wait for it with kampr_wait, \
                 or run this in another shell",
                crate::report::state(&Run::Live(pane.clone()))
            );
        }
        let before = self.at_prompt(id, 0).await.len();
        self.input(id, &format!("{command}\r")).await?;
        Ok(Typed {
            prompts: shell.prompts,
            lines: before,
        })
    }

    /// Until the command typed at `typed` has finished, or asks something, or `within` passes.
    pub async fn settle_in(&self, id: &str, typed: &Typed, within: Duration) -> anyhow::Result<Run> {
        let settled = |s: &State| match s.herd.pane(id) {
            None => Some(None),
            Some(pane) => {
                let fleet = pane.fleet.as_ref()?;
                let ended = fleet.shell.is_some_and(|sh| sh.prompts > typed.prompts);
                (ended || matches!(fleet.state.as_str(), "waiting" | "exited")).then(|| Some(pane.clone()))
            }
        };
        match self.until(within, settled).await {
            Some(Some(pane)) => Ok(Run::Live(Box::new(pane))),
            _ => self.session(id).await,
        }
    }

    /// What a command typed into a shell printed, once the shell has drawn its next prompt: the
    /// lines after the one it was typed on, and before that prompt.
    pub async fn printed(&self, id: &str, typed: &Typed) -> Vec<String> {
        let lines = self.at_prompt(id, typed.lines + 1).await;
        match typed.lines {
            from if from > 0 && lines.len() > from => lines[from..lines.len() - 1].to_vec(),
            _ => lines,
        }
    }

    /// The node knows a shell is at its prompt from the log, before this client's copy of the
    /// screen shows it, so lines counted or sliced on the herd's word alone come out short.
    async fn at_prompt(&self, id: &str, at_least: usize) -> Vec<String> {
        let deadline = Instant::now() + PROMPTED;
        loop {
            let lines = self.lines(id, usize::MAX).await;
            let drawn = lines.len() >= at_least.max(1) && lines.last().is_some_and(|l| l.ends_with('$'));
            if drawn || Instant::now() >= deadline {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn start(
        &self,
        node: &NodeEntry,
        job: Value,
        cwd: Option<&str>,
        tags: &[String],
    ) -> anyhow::Result<String> {
        let mut op = json!({
            "op": "fleet.run",
            "node": node.id,
            "cohort": ulid::Ulid::generate().to_string(),
        });
        if let (Value::Object(op), Value::Object(job)) = (&mut op, job) {
            op.extend(job);
        }
        if let Some(cwd) = cwd {
            op["cwd"] = json!(cwd);
        }
        if !tags.is_empty() {
            op["tags"] = json!(tags);
        }
        let ack = self.manage(op).await?;
        let id = ack
            .id
            .ok_or_else(|| anyhow!("{} started the run and named no session", node.name))?;
        // A watch sent before the hub's herd has the pane is answered "no such pane", and is not
        // sent again: the pane would never be painted for this link.
        self.until(LISTED, |s| s.herd.pane(&id).map(|_| ()))
            .await
            .ok_or_else(|| anyhow!("{id} never appeared in the herd"))?;
        self.watch(&id);
        Ok(id)
    }

    /// Until the session ends or asks something, or `within` passes.
    pub async fn settle(&self, id: &str, within: Duration) -> anyhow::Result<Run> {
        let settled = |s: &State| match s.herd.pane(id) {
            None => Some(None),
            Some(pane) => {
                let state = pane.fleet.as_ref()?.state.as_str();
                matches!(state, "waiting" | "exited" | "idle").then(|| Some(pane.clone()))
            }
        };
        match self.until(within, settled).await {
            Some(Some(pane)) => Ok(Run::Live(Box::new(pane))),
            _ => self.session(id).await,
        }
    }

    /// The last `count` lines the session printed, scrollback first, then its screen.
    pub async fn lines(&self, id: &str, count: usize) -> Vec<String> {
        self.watch(id);
        // A fleet run publishes no `scrollback_rows`, and a ring nothing has scrolled into sends no
        // document, so only a screen with no room left can have history still on its way.
        self.until(PAINTED, |s| {
            let pane = s.pane(id).filter(|p| p.painted())?;
            let blank = pane.rows().iter().filter(|r| text(r).is_empty()).count();
            (pane.history().seen() || blank > 1).then_some(())
        })
        .await;
        let state = self.client.state();
        let Some(pane) = state.pane(id) else {
            return Vec::new();
        };
        let mut lines: Vec<String> = pane.history().doc().rows.iter().map(|r| text(&r.cells)).collect();
        lines.extend(pane.rows().iter().map(|r| text(r)));
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        let from = lines.len().saturating_sub(count);
        lines.split_off(from)
    }

    pub async fn find(&self, id: &str, query: &str) -> anyhow::Result<(u32, Vec<FindMatch>)> {
        let mut events = self.client.events();
        if !self.client.find(id, query, true, None) {
            bail!("the herd is not connected");
        }
        let deadline = Instant::now() + ANSWERED;
        loop {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Ok(Event::Found {
                    pane, matches, total, ..
                })) if pane == id => return Ok((total, matches)),
                Ok(Ok(Event::Error(failure)))
                    if failure.pane.as_deref() == Some(id) && !notice(&failure.code) =>
                {
                    bail!(failure.message)
                }
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
                Ok(Err(RecvError::Closed)) | Err(_) => {
                    bail!("{id} did not answer a search within {ANSWERED:?}")
                }
            }
        }
    }

    /// Typed input, or the node's refusal of it. Input the operator has to allow is sent again
    /// once they have.
    pub async fn input(&self, id: &str, text: &str) -> anyhow::Result<()> {
        match self.typed(id, text).await? {
            None => Ok(()),
            Some(approval) => {
                self.approved(&approval).await?;
                match self.typed(id, text).await? {
                    None => Ok(()),
                    Some(_) => bail!("the operator allowed this and the herd still asked again"),
                }
            }
        }
    }

    /// `Some` is the approval the input waits on.
    async fn typed(&self, id: &str, text: &str) -> anyhow::Result<Option<String>> {
        let mut events = self.client.events();
        if !self.client.input(id, text) {
            bail!("the herd is not connected");
        }
        let deadline = Instant::now() + HEARD;
        loop {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Ok(Event::Error(failure)))
                    if failure.pane.as_deref() == Some(id) && !notice(&failure.code) =>
                {
                    match (failure.code.as_str(), failure.approval) {
                        ("approval_required", Some(approval)) => return Ok(Some(approval)),
                        _ => bail!(failure.message),
                    }
                }
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
                Ok(Err(RecvError::Closed)) | Err(_) => return Ok(None),
            }
        }
    }

    /// A manage op, sent again once the operator has allowed it if the grant's mode asked them.
    pub(crate) async fn manage(&self, op: Value) -> anyhow::Result<Managed> {
        match self.client.manage(op.clone()).await {
            Err(ManageError::Refused {
                code,
                approval: Some(approval),
                ..
            }) if code == "approval_required" => {
                self.approved(&approval).await?;
                Ok(self.client.manage(op).await?)
            }
            answered => Ok(answered?),
        }
    }

    async fn approved(&self, id: &str) -> anyhow::Result<()> {
        let answered = self
            .until(APPROVAL, |s| {
                let approval = s.approvals.iter().find(|a| a.id == id)?;
                (approval.state != ApprovalState::Pending).then_some(approval.state)
            })
            .await;
        match answered {
            Some(ApprovalState::Allowed) => Ok(()),
            Some(ApprovalState::Denied) => bail!("the operator said no to this"),
            _ => bail!("not approved: the operator has not answered, so nothing was done"),
        }
    }

    /// Ends a session if it is still going, then removes it from the herd into its machine's
    /// history.
    pub async fn stop(&self, id: &str) -> anyhow::Result<Stopped> {
        let Run::Live(pane) = self.session(id).await? else {
            self.unwatched(id);
            return Ok(Stopped::AlreadyEnded);
        };
        let running = pane.fleet.as_ref().is_some_and(|f| f.state != "exited");
        if running {
            self.manage(json!({ "op": "fleet.stop", "at": id })).await?;
            self.until(LISTED, |s| {
                let state = s.herd.pane(id)?.fleet.as_ref()?.state.as_str();
                (state == "exited").then_some(())
            })
            .await
            .ok_or_else(|| anyhow!("{id} did not end within {LISTED:?}"))?;
        }
        self.manage(json!({ "op": "fleet.forget", "at": id })).await?;
        self.until(LISTED, |s| s.herd.pane(id).is_none().then_some(()))
            .await
            .ok_or_else(|| anyhow!("{id} was forgotten and is still in the herd"))?;
        self.unwatched(id);
        Ok(Stopped::Now)
    }

    fn unwatched(&self, id: &str) {
        if self.watched.lock().expect("watched").remove(id) {
            self.client.unwatch(id);
        }
    }

    fn watch(&self, id: &str) {
        if self.watched.lock().expect("watched").insert(id.to_string()) {
            self.client.watch(id, true, false);
        }
    }

    async fn until<T>(&self, within: Duration, mut found: impl FnMut(&State) -> Option<T>) -> Option<T> {
        let mut events = self.client.events();
        let deadline = Instant::now() + within;
        loop {
            if let Some(found) = found(&self.client.state()) {
                return Some(found);
            }
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
                Ok(Err(RecvError::Closed)) | Err(_) => return None,
            }
        }
    }
}

/// A notice about the pane's stream, such as a run not yet proven readable (probe #334), which
/// arrives on whatever the agent happened to be doing and refuses nothing.
fn notice(code: &str) -> bool {
    code == "stream_unavailable"
}

fn text(cells: &[kampr_term::Cell]) -> String {
    let mut text = String::with_capacity(cells.len());
    for cell in cells.iter().filter(|c| !c.is_tail()) {
        cell.push_cluster(&mut text);
    }
    text.trim_end().to_string()
}
