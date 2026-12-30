//! docs/38 at this desk: asking the node connected to for its rules, and what a key on them sends back.

use super::overlay::Overlay;
use super::{App, Asker, NOTE_LIFETIME, unix_now};

use crate::autos::{Around, Autos, Place, Sent, Took};
use crate::keymap::{Action, Bind};
use crate::pulls::{Pulls, opens};
use crate::sidebar;
use crate::switcher::{Item, Mark, Pick};
use kampr_client::{Managed, Role, autos};
use std::time::Instant;

/// What an ack is of.
pub(crate) enum About {
    List(Instant),
    /// How many wait, with no page open to say so.
    Count,
    Thing(Instant),
    Sent(Sent),
}

impl App {
    pub(super) fn offers_autos(&self) -> bool {
        let caps = self.client.state().caps();
        caps.autos && caps.manage
    }

    /// An agent's grant never covers them.
    pub(super) fn automates(&self) -> bool {
        self.offers_autos() && self.client.state().role == Role::Full
    }

    pub(super) fn autos_item() -> Item {
        Item {
            to: Pick::Run(Bind::Do(Action::Automations)),
            name: "Automations".into(),
            place: "rules: what is done when something happens".into(),
            mark: Mark::Command,
            hidden: false,
        }
    }

    pub(super) fn open_autos(&mut self) {
        match self.offers_autos() {
            true => self.overlay = Some(Overlay::Autos(Box::default())),
            false => self.note("the node this is connected to keeps no automations"),
        }
    }

    /// The rules about one thing: a pull request's address, or a pane, machine or container id.
    pub(super) fn automate(&mut self, key: &str, title: &str, over: Option<Box<Pulls>>) {
        self.overlay = Some(Overlay::Autos(Box::new(Autos::about(key, title, over))));
    }

    fn ask_autos(&mut self, page: &mut Autos) {
        let at = Instant::now();
        if !self.client.connected() || !self.offers_autos() {
            return;
        }
        if page.due(at) {
            page.ask.ask(at);
            self.ask_hub(autos::list(), Asker::Autos(About::List(at)));
        }
        if let Some(key) = page.about_due(at) {
            self.ask_hub(autos::about(&key), Asker::Autos(About::Thing(at)));
        }
    }

    pub(super) fn count_autos(&mut self) {
        if self.automates() && !matches!(self.overlay, Some(Overlay::Autos(_))) {
            self.ask_hub(autos::list(), Asker::Autos(About::Count));
        }
    }

    /// Those waiting on whoever is here, for the mark at the foot of the sidebar.
    pub(super) fn autos_waiting(&self) -> usize {
        match self.automates() {
            true => self.autos_waiting,
            false => 0,
        }
    }

    pub(super) fn settle_autos(&mut self) {
        let Some(Overlay::Autos(mut page)) = self.overlay.take_if(|o| matches!(o, Overlay::Autos(_))) else {
            return;
        };
        if self.client.state().connected && !self.automates() {
            page.only_reads();
        }
        self.ask_autos(&mut page);
        self.overlay = Some(Overlay::Autos(page));
    }

    pub(super) fn autos_lost(&mut self) {
        if let Some(Overlay::Autos(page)) = self.overlay.as_mut() {
            page.lost();
        }
    }

    pub(super) fn autos_told(&mut self, about: About, ack: Managed) {
        if let Some(list) = ack.autos.as_ref().filter(|_| ack.ok) {
            self.autos_waiting = list.waiting.len();
        }
        let around = self.around_autos();
        let why = ack.message.unwrap_or_default();
        let done = |said: &str| match &ack.queued {
            Some(held) => crate::autos::words::held(held),
            None => said.to_string(),
        };
        let mut open = match self.overlay.as_mut() {
            Some(Overlay::Autos(page)) => Some(page),
            _ => None,
        };
        let mut said = None;
        match about {
            About::List(at) => {
                let page = open.filter(|page| page.ask.answers(at));
                match (page, ack.autos.filter(|_| ack.ok)) {
                    (Some(page), Some(list)) => page.told(list, &around),
                    (Some(page), None) => page.ask.refused(why),
                    _ => {}
                }
                return;
            }
            About::Count => return,
            About::Thing(at) => {
                if let Some(page) = open {
                    page.about_told(at, ack.about.filter(|_| ack.ok).ok_or(why));
                }
                return;
            }
            About::Sent(Sent::Tried(at)) => {
                if let Some(page) = open {
                    page.tried(at, ack.would.filter(|_| ack.ok).ok_or(why));
                }
                return;
            }
            About::Sent(Sent::Saved(at)) => {
                let refused = (!ack.ok).then_some(why.as_str());
                let waited = open.as_mut().is_some_and(|page| page.saved(at, refused));
                said = match (ack.ok, waited) {
                    (true, _) => Some("saved".to_string()),
                    (false, true) => None,
                    (false, false) => Some(format!("not saved · {why}")),
                };
            }
            About::Sent(Sent::Quick(at)) => {
                if let Some(page) = open.as_mut() {
                    page.quick_sent(at, ack.ok);
                }
                said.replace(match ack.ok {
                    true => done("done"),
                    false => format!("not done · {why}"),
                });
            }
            About::Sent(Sent::Did(did)) => {
                said.replace(match ack.ok {
                    true => done(did),
                    false => format!("not done · {why}"),
                });
            }
        }
        match open {
            Some(page) => {
                page.ask.lost();
                page.changed();
            }
            None => self.count_autos(),
        }
        if let Some(said) = said {
            self.note(said);
        }
    }

    pub(super) fn autos_took(&mut self, mut page: Box<Autos>, took: Took) {
        match took {
            Took::Stay => {}
            Took::Back => {
                self.overlay = page.over.take().map(Overlay::Pulls);
                return;
            }
            Took::Refresh => page.ask.lost(),
            Took::Go { pane, url } => {
                let open = pane.filter(|pane| self.client.state().herd.pane(pane).is_some());
                if let Some(pane) = open {
                    return self.go_to(Pick::Pane(pane));
                }
                match url.filter(|url| opens(url)) {
                    Some(url) => self.open_link(&url, None),
                    None => self.note("there is nothing left of that one to open"),
                }
            }
            Took::Send(op, sent) => self.ask_hub(op, Asker::Autos(About::Sent(sent))),
        }
        self.overlay = Some(Overlay::Autos(page));
    }

    pub(super) fn around_autos(&self) -> Around {
        let note = !self.note.is_empty() && self.noted.elapsed() < NOTE_LIFETIME;
        let state = self.client.state();
        let herd = &state.herd;
        let machines = herd.ordered_nodes().into_iter().map(|n| Place {
            id: n.id.clone(),
            name: n.name.clone(),
            note: crate::host::reach(n),
        });
        let agents = sidebar::triage(herd).into_iter().map(|p| {
            let machine = herd.node(&p.node_id).map_or("", |n| &n.name);
            let agent = p.agent.as_deref().unwrap_or_default();
            Place {
                id: p.id.clone(),
                name: sidebar::row_name(p, false),
                note: format!("{agent} on {machine}"),
            }
        });
        Around {
            connected: state.connected,
            offered: state.caps().autos && state.caps().manage,
            full: state.role == Role::Full,
            note: note.then(|| self.note.clone()),
            machines: machines.collect(),
            agents: agents.collect(),
            now: unix_now(),
        }
    }
}
