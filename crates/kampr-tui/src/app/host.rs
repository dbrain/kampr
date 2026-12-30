use super::App;
use crate::host::{HostMenu, Offers, Took};
use crate::manage::Making;
use crate::sidebar::{self, Area, Row};
use crossterm::event::KeyEvent;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::json;

impl App {
    pub(super) fn show_area(&mut self, node: &str, area: Area) {
        self.prefs.hosts.show(node, area);
        self.keep_prefs();
    }

    pub(super) fn cycle_area(&mut self, by: i8) {
        let rows = self.rows();
        let Some((node, tabs, area, at)) = sidebar::host_of(&rows, self.pick) else {
            self.note_keys("{previous-list/next-list} switch a host's list");
            return;
        };
        let Some(next) = sidebar::step(&tabs, area, by.into()) else {
            self.note("terminals are all this host has");
            return;
        };
        self.show_area(&node, next);
        self.pick = at;
    }

    /// What some keys do where the navigator is, said to somebody who pressed one of them elsewhere.
    pub(super) fn note_keys(&mut self, template: &str) {
        let said = self.router.keys.hint(template);
        self.note(said.unwrap_or_else(|| "the navigator is on no host".into()));
    }

    pub(super) fn host_on_pick(&mut self) {
        let rows = self.rows();
        match sidebar::host_of(&rows, self.pick) {
            Some((node, ..)) => self.host = Some(HostMenu::new(&node)),
            None => self.note_keys("{host-menu} opens the menu of the host the navigator is on"),
        }
    }

    pub(super) fn add_on_pick(&mut self, add: fn(&mut Self, &str)) {
        let rows = self.rows();
        match sidebar::host_of(&rows, self.pick) {
            Some((node, ..)) => {
                self.router.leave();
                add(self, &node);
            }
            None => self.note_keys("{new-session/make-on-host} add to the machine the navigator is on"),
        }
    }

    /// The `+` beside a machine: a session there with nothing filled in, opened when it is listed.
    pub(super) fn quick_session(&mut self, node: &str) {
        let op = self.client.state().herd.node(node).map(crate::manage::quick);
        match op {
            Some(op) if self.may_manage() => {
                if self.manage.sent(op.clone()) {
                    self.send_manage(op);
                }
            }
            Some(_) => {}
            None => self.note("that machine has gone"),
        }
    }

    pub(super) fn make_menu(&mut self, node: &str) {
        if !self.may_manage() {
            return;
        }
        let opened = {
            let state = self.client.state();
            let caps = state.caps();
            self.manage
                .make_on(node, &state.herd, self.focus.as_deref(), &caps, state.role)
        };
        if !opened {
            self.note("nothing can be made there just now");
        }
    }

    pub(super) fn move_machine(&mut self, by: i8) {
        let rows = self.rows();
        let Some((node, _, _, at)) = sidebar::host_of(&rows, self.pick) else {
            self.note_keys("{machine-up/machine-down} move the machine the navigator is on");
            return;
        };
        if !self.may_manage() {
            return;
        }
        let order = {
            let state = self.client.state();
            match state.herd.node(&node) {
                _ if !state.caps().herd_order => Err("this node keeps no order of its machines"),
                Some(n) if state.herd.host(n).is_some() => {
                    Err("a machine another one reaches stays under its host")
                }
                _ => state.herd.moved(&node, by.into()).ok_or(match by < 0 {
                    true => "that machine is already the first",
                    false => "that machine is already the last",
                }),
            }
        };
        match order {
            Ok(order) => {
                self.pick = at;
                self.moving = Some(node);
                self.send_manage(json!({ "op": "herd.order", "nodes": order }));
            }
            Err(why) => self.note(why),
        }
    }

    pub(super) fn follow_moved(&mut self) {
        let Some(moving) = &self.moving else { return };
        let at = self
            .rows()
            .iter()
            .position(|row| matches!(row, Row::Node { id, .. } if id == moving));
        if let Some(at) = at {
            self.pick = at;
        }
    }

    fn offers_mcp(&self) -> bool {
        let state = self.client.state();
        state.role == kampr_client::Role::Full && state.caps().manage
    }

    fn may_manage(&mut self) -> bool {
        let (writes, manage) = {
            let state = self.client.state();
            (state.role.writes(), state.caps().manage)
        };
        match (writes, manage) {
            (false, _) => self.note("this device is read-only"),
            (_, false) => self.note("this node does not claim manage"),
            _ => return true,
        }
        false
    }

    pub(super) fn host_key(&mut self, key: KeyEvent) {
        let Some(mut menu) = self.host.take() else {
            return;
        };
        let node = menu.node.clone();
        let records = self.resumes.get(&node).cloned().unwrap_or_default();
        let offers = Offers {
            claude: self.offers_claude(&node),
            muffit: self.offers_muffit(&node),
            mcp: self.offers_mcp(),
            tags: self.tags_machines(),
            files: self.writes(),
            ports: self.listens(&node),
            autos: self.automates(),
            records: &records,
            folded: self.prefs.hosts.resumes_folded(&node),
        };
        match menu.key(key, &offers) {
            Took::Stay => self.host = Some(menu),
            Took::Close => {}
            Took::Quick => {
                self.router.leave();
                self.quick_session(&node);
            }
            Took::New => {
                self.router.leave();
                self.make_menu(&node);
            }
            Took::Claude => {
                self.router.leave();
                self.make(Making::Claude, &node);
            }
            Took::Muffit => {
                self.router.leave();
                self.make(Making::Muffit, &node);
            }
            Took::Resume(id) => {
                self.router.leave();
                self.spend_record(&node, &id, "native.resume");
            }
            Took::ResumeAll => {
                for record in &records {
                    self.spend(&node, &record.id);
                    let op = json!({ "op": "native.resume", "node": node, "id": record.id });
                    self.send_manage_about(op, node.clone());
                }
                self.host = Some(menu);
            }
            Took::Unread => {
                self.note("the whole command has to be on screen before it runs");
                self.host = Some(menu);
            }
            Took::Dismiss(id) => {
                self.spend_record(&node, &id, "native.resume.dismiss");
                self.host = Some(menu);
            }
            Took::DismissAll => {
                for record in &records {
                    self.spend_record(&node, &record.id, "native.resume.dismiss");
                }
                self.host = Some(menu);
            }
            Took::InstallMcp => {
                self.router.leave();
                let op = json!({ "op": "mcp.install", "node": node });
                if self.manage.sent(op.clone()) {
                    self.send_manage(op);
                }
            }
            Took::FocusMachine => self.focus_machine(&node),
            Took::Tags => {
                self.router.leave();
                self.open_machine_tags(&node);
            }
            Took::Automate => {
                self.router.leave();
                let named = self.client.state().herd.node(&node).map(|n| n.name.clone());
                self.automate(&node, &named.unwrap_or_default(), None);
            }
            Took::Ports => {
                self.router.leave();
                self.list_ports(&node, &[]);
            }
            Took::Files => {
                self.router.leave();
                self.browse(&node, crate::files::Ask::Dir("~".into()));
            }
            Took::Fold => {
                self.prefs.hosts.flip_resumes(&node);
                self.keep_prefs();
                self.host = Some(menu);
            }
        }
    }

    pub(super) fn draw_host(&mut self, area: Rect, buf: &mut Buffer) {
        let Some(menu) = self.host.as_ref() else {
            return;
        };
        let offers = Offers {
            claude: self.offers_claude(&menu.node),
            muffit: self.offers_muffit(&menu.node),
            mcp: self.offers_mcp(),
            tags: self.tags_machines(),
            files: self.writes(),
            ports: self.listens(&menu.node),
            autos: self.automates(),
            records: self
                .resumes
                .get(&menu.node)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            folded: self.prefs.hosts.resumes_folded(&menu.node),
        };
        let state = self.client.state();
        menu.render(
            state.herd.node(&menu.node),
            &offers,
            area,
            buf,
            &self.options.theme,
        );
    }
}
