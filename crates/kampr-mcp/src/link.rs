use anyhow::{anyhow, bail};
use kampr_client::{Client, Event, ManageError, Managed, Session, State};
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
const ANSWERED: Duration = Duration::from_secs(5);
/// How long a refusal of typed input has to arrive before the input is taken as delivered.
const HEARD: Duration = Duration::from_millis(800);
/// As long as the hub keeps an approval pending (`kampr_node::approvals::PATIENCE`).
pub(crate) const APPROVAL: Duration = Duration::from_secs(600);

/// The hub turned this grant away: it was revoked, or ran out.
#[derive(Debug, thiserror::Error)]
#[error("the herd refused this agent's grant: it was revoked, or it ran out")]
pub struct Refused;

/// One agent's socket to the herd, as the grant's own device.
pub struct Link {
    client: Client,
    grant: String,
    watched: Mutex<HashSet<String>>,
}

impl Link {
    /// `label` tells the operator which of this machine's agents is asking.
    pub async fn open(session: Session, grant: String, label: Option<String>) -> anyhow::Result<Self> {
        let link = Self {
            client: Client::labelled(session, label),
            grant,
            watched: Mutex::new(HashSet::new()),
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
        bail!("no node is called {wanted:?}; the herd has {}", names.join(", "))
    }

    pub fn node_name(&self, id: &str) -> String {
        self.client
            .state()
            .herd
            .node(id)
            .map_or_else(|| id.to_string(), |n| n.name.clone())
    }

    pub fn pane(&self, id: &str) -> anyhow::Result<PaneEntry> {
        self.client
            .state()
            .herd
            .pane(id)
            .cloned()
            .ok_or_else(|| anyhow!("{id} is not a session in the herd"))
    }

    /// The sessions this grant started, in the order they were started.
    pub fn own(&self) -> Vec<PaneEntry> {
        let mut own: Vec<PaneEntry> = self
            .client
            .state()
            .herd
            .panes
            .iter()
            .filter(|p| p.fleet.as_ref().and_then(|f| f.grant.as_deref()) == Some(self.grant.as_str()))
            .cloned()
            .collect();
        own.sort_by_key(|p| p.fleet.as_ref().map(|f| f.started_unix));
        own
    }

    pub async fn run(&self, node: &NodeEntry, command: &str, cwd: Option<&str>) -> anyhow::Result<String> {
        let mut op = json!({
            "op": "fleet.run",
            "node": node.id,
            "cohort": ulid::Ulid::generate().to_string(),
            "command": command,
        });
        if let Some(cwd) = cwd {
            op["cwd"] = json!(cwd);
        }
        let ack = self.manage(op).await?;
        let id = ack
            .id
            .ok_or_else(|| anyhow!("{} started the run and named no session", node.name))?;
        self.watch(&id);
        self.until(LISTED, |s| s.herd.pane(&id).map(|_| ()))
            .await
            .ok_or_else(|| anyhow!("{id} never appeared in the herd"))?;
        Ok(id)
    }

    /// Until the session ends or asks something, or `within` passes.
    pub async fn settle(&self, id: &str, within: Duration) -> anyhow::Result<PaneEntry> {
        let settled = |s: &State| {
            let pane = s.herd.pane(id)?;
            let state = pane.fleet.as_ref()?.state.as_str();
            matches!(state, "waiting" | "exited").then(|| pane.clone())
        };
        match self.until(within, settled).await {
            Some(pane) => Ok(pane),
            None => self.pane(id),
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
                Ok(Ok(Event::Error(failure))) if failure.pane.as_deref() == Some(id) => {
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
                Ok(Ok(Event::Error(failure))) if failure.pane.as_deref() == Some(id) => {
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
    async fn manage(&self, op: Value) -> anyhow::Result<Managed> {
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

    /// Ends a session if it is still going, then removes it from the herd.
    pub async fn stop(&self, id: &str) -> anyhow::Result<()> {
        let pane = self.pane(id)?;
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
        self.client.unwatch(id);
        self.watched.lock().expect("watched").remove(id);
        Ok(())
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

fn text(cells: &[kampr_term::Cell]) -> String {
    let mut text = String::with_capacity(cells.len());
    for cell in cells.iter().filter(|c| !c.is_tail()) {
        cell.push_cluster(&mut text);
    }
    text.trim_end().to_string()
}
