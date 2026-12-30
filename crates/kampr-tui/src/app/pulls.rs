//! docs/37 at this desk: asking the node connected to for the list, and what a row opened or a
//! setting changed sends back.

use super::overlay::Overlay;
use super::{App, Asker, NOTE_LIFETIME, unix_now};
use crate::keymap::{Action, Bind};
use crate::pulls::{Around, Pulls, Took, opens};
use crate::sidebar;
use crate::switcher::{Item, Mark, Pick};
use kampr_client::Managed;
use serde_json::json;
use std::time::Instant;

/// What an ack is of.
pub(crate) enum About {
    List(Instant),
    Set(String),
    Seen(String),
}

impl App {
    pub(super) fn lists_pulls(&self) -> bool {
        let caps = self.client.state().caps();
        caps.prs_list && caps.manage
    }

    pub(super) fn pulls_item() -> Item {
        Item {
            to: Pick::Run(Bind::Do(Action::Pulls)),
            name: "Pull requests".into(),
            place: "GitHub: what waits on you, and yours".into(),
            mark: Mark::Command,
            hidden: false,
        }
    }

    pub(super) fn open_pulls(&mut self) {
        if !self.lists_pulls() {
            self.note("the node this is connected to does not list pull requests");
            return;
        }
        let mut pulls = Box::new(Pulls::new(self.pulls.of(&self.origin())));
        self.ask_pulls(&mut pulls, false);
        self.overlay = Some(Overlay::Pulls(pulls));
    }

    fn ask_pulls(&mut self, pulls: &mut Pulls, fresh: bool) {
        if !self.client.connected() || !self.lists_pulls() {
            return;
        }
        let at = Instant::now();
        pulls.ask.ask(at);
        let mut op = json!({ "op": "prs.list" });
        if fresh {
            op["mode"] = json!("fresh");
        }
        self.ask_hub(op, Asker::Pulls(About::List(at)));
    }

    /// These ops name the node connected to, and no machine behind it.
    pub(super) fn ask_hub(&mut self, mut op: serde_json::Value, asker: Asker) {
        let hub = self.client.state().hello.as_ref().map(|h| h.node_id.clone());
        op["node"] = json!(hub.unwrap_or_default());
        self.spawn_manage(op, asker, None);
    }

    pub(super) fn settle_pulls(&mut self) {
        let Some(Overlay::Pulls(mut pulls)) = self.overlay.take_if(|o| matches!(o, Overlay::Pulls(_))) else {
            return;
        };
        if pulls.due(Instant::now()) {
            self.ask_pulls(&mut pulls, false);
        }
        if !self.writes() {
            pulls.only_reads();
        }
        self.overlay = Some(Overlay::Pulls(pulls));
    }

    pub(super) fn pulls_lost(&mut self) {
        if let Some(Overlay::Pulls(pulls)) = self.overlay.as_mut() {
            pulls.ask.lost();
        }
    }

    pub(super) fn pulls_told(&mut self, about: About, ack: Managed) {
        let why = ack.message.unwrap_or_default();
        match about {
            About::List(at) => self.pulls_listed(at, ack.pulls.filter(|_| ack.ok).ok_or(why)),
            About::Set(name) if !ack.ok => self.note(format!("{name} is as it was · {why}")),
            About::Set(_) => self.ask_pulls_again(),
            About::Seen(url) if !ack.ok => {
                self.pulls.unseen(&url);
                self.note(format!("not marked as seen · {why}"));
                self.ask_pulls_again();
            }
            About::Seen(_) => {}
        }
    }

    fn ask_pulls_again(&mut self) {
        if let Some(Overlay::Pulls(mut pulls)) = self.overlay.take_if(|o| matches!(o, Overlay::Pulls(_))) {
            self.ask_pulls(&mut pulls, false);
            self.overlay = Some(Overlay::Pulls(pulls));
        }
    }

    fn pulls_listed(&mut self, at: Instant, told: Result<kampr_client::PullList, String>) {
        let herd = self.origin();
        // Closed before it was answered: the next opening draws it.
        let shown = match self.overlay.as_mut() {
            Some(Overlay::Pulls(pulls)) => Some(pulls),
            _ => None,
        };
        if shown.as_ref().is_some_and(|pulls| !pulls.ask.answers(at)) {
            return;
        }
        match told {
            Ok(list) => {
                self.pulls.take(&herd, list);
                if let (Some(pulls), Some(list)) = (shown, self.pulls.of(&herd)) {
                    pulls.told(list);
                }
                self.keep_pulls();
            }
            Err(why) => shown.into_iter().for_each(|pulls| pulls.ask.refused(why.clone())),
        }
    }

    fn keep_pulls(&mut self) {
        if let Some(Err(e)) = self.remembered.as_deref().map(|dir| self.pulls.save(dir)) {
            self.note(format!("could not keep the pull requests · {e}"));
        }
    }

    pub(super) fn pulls_took(&mut self, mut pulls: Box<Pulls>, took: Took) {
        match took {
            Took::Stay => {}
            Took::Back => return,
            Took::Go(pane) => return self.go_to(Pick::Pane(pane)),
            Took::Refresh => self.ask_pulls(&mut pulls, true),
            Took::Open(url) if !opens(&url) => {
                self.note("that one has no https address, so it is not opened")
            }
            Took::Open(url) => {
                self.open_link(&url, None);
                if self.writes() {
                    self.pulls.opened(&self.origin(), &url);
                    pulls.show(self.pulls.of(&self.origin()));
                    self.keep_pulls();
                    let op = json!({ "op": "prs.seen", "args": [&url] });
                    self.ask_hub(op, Asker::Pulls(About::Seen(url)));
                }
            }
            Took::Automate { url, title } => {
                pulls.ask.lost();
                return self.automate(&url, &title, Some(pulls));
            }
            Took::Set { name, mode } => {
                let mut op = json!({ "op": "prs.notify", "name": &name });
                if let Some(mode) = mode {
                    op["mode"] = json!(mode);
                }
                self.ask_hub(op, Asker::Pulls(About::Set(name)));
            }
        }
        self.overlay = Some(Overlay::Pulls(pulls));
    }

    pub(super) fn around_pulls(&self) -> Around {
        let automates = self.automates();
        let note = !self.note.is_empty() && self.noted.elapsed() < NOTE_LIFETIME;
        let state = self.client.state();
        let herd = &state.herd;
        let nodes = herd.nodes.iter();
        let sessions = herd.panes.iter().map(|pane| {
            let machine = herd.node(&pane.node_id).map_or("", |node| &node.name);
            let name = format!("{} on {machine}", sidebar::row_name(pane, false));
            (pane.id.clone(), name)
        });
        Around {
            connected: state.connected,
            lists: state.caps().prs_list && state.caps().manage,
            writes: state.role.writes(),
            automates,
            note: note.then(|| self.note.clone()),
            machines: nodes.map(|n| (n.id.clone(), n.name.clone())).collect(),
            sessions: sessions.collect(),
            now: unix_now(),
        }
    }
}
