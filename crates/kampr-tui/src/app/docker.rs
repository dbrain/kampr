use super::{App, Screen, unix_now};
use crate::docker::{Detail, Op, Took};
use crate::sidebar::Hit;
use crate::switcher::Pick;
use crossterm::event::KeyEvent;
use kampr_client::Managed;
use kampr_core::wire::ContainerEntry;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::time::Instant;

/// How long an ack stays worth opening what it made: past it, the operator is doing something else.
const OPENING: std::time::Duration = std::time::Duration::from_secs(15);

impl App {
    pub(super) fn hit(&mut self, hit: Hit) {
        match hit {
            Hit::Host { node } => self.host = Some(crate::host::HostMenu::new(&node)),
            Hit::Quick { node } => self.quick_session(&node),
            Hit::Make { node } => self.make_menu(&node),
            Hit::Area { node, area } => self.show_area(&node, area),
            Hit::Quiet { node } => {
                self.prefs.hosts.flip_quiet(node.as_deref());
                self.keep_prefs();
            }
            Hit::Stopped { node } => {
                self.prefs.hosts.flip_stopped(&node);
                self.keep_prefs();
            }
            Hit::Agents { node, grant, label } => {
                self.prefs.hosts.flip_agents(&node, &grant, label.as_deref());
                self.keep_prefs();
            }
            Hit::Container { node, id } => self.detail = Some(Detail::new(&node, &id)),
            Hit::Shell { node, id } => {
                let entry = self.container(&node, &id);
                self.docker_op(Op::Shell, &node, entry);
            }
        }
    }

    pub(super) fn go_to(&mut self, to: Pick) {
        match to {
            Pick::Pane(pane) => {
                self.focus(pane);
                self.open(Screen::Panes);
            }
            Pick::Container { node, id } => self.detail = Some(Detail::new(&node, &id)),
            Pick::Run(bind) => self.run_bind(bind),
            Pick::Output { pane, query, ended } => self.open_found(pane, &query, ended),
            Pick::Said {
                pane,
                query,
                hit,
                ended,
            } => self.open_said(pane, &query, hit, ended),
            Pick::File { node, path, line } => self.browse(&node, crate::files::Ask::File { path, line }),
            Pick::Everywhere => self.toggle_everywhere(),
            filtering => self.go_filter(filtering),
        }
    }

    fn container(&self, node: &str, id: &str) -> Option<ContainerEntry> {
        let state = self.client.state();
        state
            .herd
            .node(node)
            .and_then(|n| n.containers.iter().find(|c| c.id == id))
            .cloned()
    }

    pub(super) fn docker_key(&mut self, key: KeyEvent) {
        let Some(detail) = self.detail.as_mut() else {
            return;
        };
        match detail.key(key) {
            Took::Stay => {}
            Took::Close => self.detail = None,
            Took::Automate => {
                let (node, id) = (detail.node.clone(), detail.id.clone());
                let herd = self.container(&node, &id);
                match self.detail.as_ref().and_then(|d| d.entry(herd.as_ref())) {
                    // As a notification names one: a container made again is the same one to a rule.
                    Some(e) => self.automate(&format!("{node}/docker:{}", e.name), &e.name, None),
                    None => self.note("that container has gone"),
                }
            }
            Took::Act(op) => {
                let (node, id) = (detail.node.clone(), detail.id.clone());
                let herd = self.container(&node, &id);
                let entry = self.detail.as_ref().and_then(|d| d.entry(herd.as_ref()));
                self.docker_op(op, &node, entry);
            }
        }
    }

    pub(super) fn docker_on_pick(&mut self, op: Op) {
        match self.rows().get(self.pick).and_then(|r| r.hit()) {
            Some(Hit::Container { node, id }) => {
                let entry = self.container(&node, &id);
                self.docker_op(op, &node, entry);
            }
            _ => self.note_keys(
                "{container-shell/container-restart/container-power/container-adopt} act on a container row — {next-list} shows a host's containers",
            ),
        }
    }

    fn docker_op(&mut self, op: Op, node: &str, entry: Option<ContainerEntry>) {
        let Some(entry) = entry else {
            self.note("that container has gone");
            return;
        };
        if !op.applies(&entry) {
            self.note(match op {
                Op::Kill => "kill is for a container that is running",
                _ => "remove is for a container that has stopped",
            });
            return;
        }
        let (writes, manage) = {
            let state = self.client.state();
            (state.role.writes(), state.caps().manage)
        };
        if !writes {
            self.note("this device is read-only");
            return;
        }
        if !manage {
            self.note("this node does not claim manage");
            return;
        }
        let body = op.body(node, &entry);
        if self.manage.sent(body.clone()) {
            self.send_manage(body);
        }
    }

    /// `docker.detail` is this panel's own refresh, never an op the operator typed, so its acks stop
    /// here; a shell's ack names the pane the herd will bring.
    pub(super) fn docker_ack(&mut self, ack: &Managed) -> bool {
        if ack.op == "docker.shell" && ack.ok {
            self.open_when_listed(ack.id.clone());
        }
        if ack.op != "docker.detail" {
            return false;
        }
        if let Some(detail) = self.detail.as_mut() {
            match (&ack.detail, ack.ok) {
                (Some(data), true) if data["id"].as_str().is_none_or(|id| id == detail.id) => {
                    detail.answered(data, Instant::now())
                }
                (_, true) => detail.answered(&serde_json::Value::Null, Instant::now()),
                (_, false) => detail.refused(
                    ack.message
                        .clone()
                        .or_else(|| ack.code.clone())
                        .unwrap_or_default(),
                    Instant::now(),
                ),
            }
        }
        true
    }

    pub(super) fn open_when_listed(&mut self, made: Option<String>) {
        self.opening = made.map(|id| (id, Instant::now()));
    }

    pub(super) fn tick_docker(&mut self) {
        if self
            .opening
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > OPENING)
        {
            self.opening = None;
        }
        if let Some((id, _)) = self.opening.clone() {
            let found = {
                let state = self.client.state();
                state
                    .herd
                    .panes
                    .iter()
                    .find(|p| {
                        p.id == id
                            || [&p.tab_id, &p.workspace_id]
                                .into_iter()
                                .any(|at| at.as_deref() == Some(id.as_str()))
                    })
                    .map(|p| p.id.clone())
            };
            if let Some(pane) = found {
                self.opening = None;
                self.detail = None;
                self.router.leave();
                self.focus(pane);
                self.open(Screen::Panes);
            }
        }
        let gone = self.detail.as_ref().is_some_and(|d| {
            let state = self.client.state();
            state
                .herd
                .node(&d.node)
                .is_some_and(|n| n.containers.iter().all(|c| c.id != d.id))
        });
        if gone {
            self.detail = None;
        }
        let pushes = self.client.state().caps().docker_watch;
        let rid = self.docker_rids + 1;
        if let Some(watch) = self.detail.as_mut().and_then(|d| d.watch(pushes, rid)) {
            self.docker_rids = rid;
            self.client.send(watch);
        }
        let held = self.detail.as_ref().and_then(Detail::rid);
        if let Some(open) = self.docker_watched.filter(|open| Some(*open) != held) {
            self.client
                .send(serde_json::json!({ "t": "docker.unwatch", "rid": open }));
        }
        self.docker_watched = held;
        let now = Instant::now();
        if let Some(detail) = self.detail.as_mut().filter(|d| d.due(now)) {
            detail.asked(now);
            let body = detail.ask();
            self.send_manage(body);
        }
    }

    pub(super) fn docker_pushed(&mut self, frame: &serde_json::Value) {
        if let Some(detail) = self.detail.as_mut() {
            detail.pushed(frame, Instant::now());
        }
    }

    /// The socket that held the watch is gone, and the node forgot it with the socket.
    pub(super) fn docker_reconnected(&mut self) {
        self.docker_watched = None;
        if let Some(detail) = self.detail.as_mut() {
            detail.reconnected();
        }
    }

    pub(super) fn draw_docker(&mut self, area: Rect, buf: &mut Buffer) {
        let Some((node, id)) = self.detail.as_ref().map(|d| (d.node.clone(), d.id.clone())) else {
            return;
        };
        let herd = self.container(&node, &id);
        let theme = self.options.theme;
        let automates = self.automates();
        if let Some(detail) = self.detail.as_mut() {
            detail.automates = automates;
            detail.render(herd.as_ref(), unix_now(), area, buf, &theme);
        }
    }
}
