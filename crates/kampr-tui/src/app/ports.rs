//! What a machine in the herd listens on, opened in a browser: straight where this client is on that
//! machine, else through the node's forward (docs/31).

use super::{App, navigable};
use kampr_client::PairError;
use kampr_client::forward::{self, Target};
use tokio::sync::oneshot;

pub(super) struct Opening {
    said: String,
    answer: oneshot::Receiver<Result<String, PairError>>,
}

impl App {
    /// What a browser is opened with, in place of this desk's own.
    pub fn open_with(&mut self, opener: fn(&str) -> bool, remote: bool) {
        self.opener = opener;
        self.remote = remote;
    }

    /// The machine the focused pane is on, and that pane's own ports first.
    pub(super) fn ports_here(&mut self) {
        let at = {
            let state = self.client.state();
            let pane = self.focus.as_deref().and_then(|pane| state.herd.pane(pane));
            pane.map(|p| (p.node_id.clone(), p.ports.clone().unwrap_or_default()))
        };
        match at {
            Some((node, own)) => self.list_ports(&node, &own),
            None => self.note("no pane here to take a machine from"),
        }
    }

    pub(super) fn list_ports(&mut self, node: &str, own: &[u16]) {
        let listed = {
            let state = self.client.state();
            state
                .herd
                .node(node)
                .map(|n| (n.name.clone(), forward::ports(n), n.addrs.clone()))
        };
        let Some((name, mut ports, addrs)) = listed else {
            self.note("that machine has gone");
            return;
        };
        if ports.is_empty() && addrs.iter().flatten().next().is_none() {
            self.note(format!("nothing on {name} is serving a page"));
            return;
        }
        ports.sort_by_key(|p| (!own.contains(&p.port), p.port));
        self.manage
            .list_ports(node, &name, &ports, own, &addrs.unwrap_or_default());
    }

    /// How many there are to list, for a menu that offers them only where there are some.
    pub(super) fn listens(&self, node: &str) -> bool {
        let state = self.client.state();
        state
            .herd
            .node(node)
            .is_some_and(|n| !forward::ports(n).is_empty() || n.addrs.iter().flatten().next().is_some())
    }

    /// A link as a pane or a transcript printed it, from the machine it was printed on.
    pub fn open_link(&mut self, url: &str, printed_on: Option<&str>) {
        let target = {
            let state = self.client.state();
            printed_on.and_then(|node| forward::target(url, node, &state.herd.nodes))
        };
        match target.filter(|target| !self.on(&target.node)) {
            Some(target) => self.open_port(target),
            None => self.browser(url, &format!("opened {url}")),
        }
    }

    pub(super) fn machine_of(&self, pane: &str) -> Option<String> {
        self.client.state().herd.pane(pane).map(|p| p.node_id.clone())
    }

    fn on(&self, node: &str) -> bool {
        let state = self.client.state();
        let here = state
            .herd
            .node(node)
            .is_some_and(|n| forward::runs_on(&self.client.session().origin, n));
        here && !self.remote
    }

    pub(super) fn open_port(&mut self, target: Target) {
        let port = target.port;
        if self.on(&target.node) {
            self.browser(&format!("http://localhost:{port}/"), &format!("opened :{port}"));
            return;
        }
        let (writes, forwards, name) = {
            let state = self.client.state();
            let name = state.herd.node(&target.node).map(|n| n.name.clone());
            (state.role.writes(), state.caps().forward, name)
        };
        if !writes {
            self.note("this device is read-only, so it cannot open a port");
            return;
        }
        if !forwards {
            self.note("this node serves no forwards: its config needs a [forward] domain");
            return;
        }
        let (tell, answer) = oneshot::channel();
        let session = self.client.session().clone();
        tokio::spawn(async move {
            let _ = tell.send(forward::open(&session, &target).await);
        });
        self.port = Some(Opening {
            said: format!("opened :{port} on {}", name.unwrap_or_default()),
            answer,
        });
        self.note(format!("asking for :{port}"));
    }

    pub(super) fn settle_port(&mut self) {
        let Some(asked) = self.port.as_mut() else { return };
        let answer = match asked.answer.try_recv() {
            Ok(answer) => answer,
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => {
                self.port = None;
                return;
            }
        };
        let said = self.port.take().map(|asked| asked.said).unwrap_or_default();
        match answer {
            Ok(url) => self.browser(&url, &said),
            Err(why) => self.note(why.to_string()),
        }
    }

    /// Over ssh the browser is at the other end, and the clipboard is the only way there.
    fn browser(&mut self, url: &str, said: &str) {
        if navigable(url) && (self.remote || !(self.opener)(url)) {
            self.clip(url);
            self.note("no browser here, so the link is on your clipboard · a port's is good for a minute");
        } else if navigable(url) {
            self.note(said.to_string());
        } else {
            self.note(format!("nothing here could open {url}"));
        }
    }
}
