use super::App;
use crate::headless::{NewClaude, Stored, Went};
use crate::manage::Making;
use crate::muffit::NewMuffit;
use crate::resume;
use crossterm::event::KeyEvent;
use kampr_client::Managed;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::json;
use std::collections::HashSet;

/// Ops whose ack names the pane they made, which this client then opens.
const OPENS: [&str; 12] = [
    "native.create",
    "workspace.create",
    "tab.create",
    "pane.split",
    "agent.start",
    "worktree.create",
    "claude.create",
    "claude.resume",
    "claude.to_terminal",
    "claude.from_terminal",
    "muffit.create",
    "native.resume",
];

impl App {
    pub(super) fn offers_claude(&self, node: &str) -> bool {
        let state = self.client.state();
        state.role.writes()
            && state.caps().manage
            && state.herd.node(node).is_some_and(|n| n.claude == Some(true))
    }

    pub(super) fn offers_muffit(&self, node: &str) -> bool {
        let state = self.client.state();
        state.role.writes()
            && state.caps().manage
            && state.herd.node(node).is_some_and(|n| n.muffit == Some(true))
    }

    pub(super) fn make(&mut self, making: Making, node: &str) {
        match making {
            Making::Claude => self.new_claude = Some(NewClaude::new(node)),
            Making::Muffit => self.new_muffit = Some(NewMuffit::new(node)),
        }
    }

    pub(super) fn new_muffit_key(&mut self, key: KeyEvent) {
        let Some(modal) = self.new_muffit.as_mut() else {
            return;
        };
        match modal.key(key) {
            crate::muffit::Went::Stay => {}
            crate::muffit::Went::Close => self.new_muffit = None,
            crate::muffit::Went::Send(op) => {
                self.new_muffit = None;
                self.manage.sent(op.clone());
                self.send_manage(op);
            }
        }
    }

    /// Once per socket for each node that keeps sessions, and again when one leaves the herd and
    /// comes back or loses a session (docs/04 § native.resumable).
    pub(super) fn ask_resumes(&mut self) {
        let (ask, gone): (Vec<(String, HashSet<String>)>, Vec<String>) = {
            let state = self.client.state();
            if !state.caps().manage || !state.role.writes() {
                return;
            }
            let keeps: Vec<(String, HashSet<String>)> = state
                .herd
                .nodes
                .iter()
                .filter(|n| n.resume == Some(true) && n.is_serving())
                .map(|n| {
                    let lost =
                        state.herd.panes.iter().filter(|p| {
                            p.node_id == n.id && p.exited.as_ref().is_some_and(|e| e.code.is_none())
                        });
                    (n.id.clone(), lost.map(|p| p.id.clone()).collect())
                })
                .collect();
            let gone = self.asked_resumes.keys();
            let gone = gone.filter(|n| !keeps.iter().any(|(id, _)| id == *n));
            let gone = gone.cloned().collect();
            let mut ask = keeps;
            ask.retain(|(n, lost)| !self.asked_resumes.get(n).is_some_and(|told| lost.is_subset(told)));
            (ask, gone)
        };
        for node in gone {
            self.asked_resumes.remove(&node);
            self.resumes.remove(&node);
        }
        for (node, lost) in ask {
            self.asked_resumes.insert(node.clone(), lost);
            self.send_manage_about(json!({ "op": "native.resumable", "node": node }), node);
        }
    }

    pub(super) fn spend_record(&mut self, node: &str, id: &str, op: &str) {
        if let Some(records) = self.resumes.get_mut(node) {
            records.retain(|r| r.id != id);
        }
        self.send_manage(json!({ "op": op, "node": node, "id": id }));
    }

    /// `true` for an ack this surface answers and the manage strip does not.
    pub(super) fn headless_ack(&mut self, ack: &Managed, about: Option<String>) -> bool {
        match ack.op.as_str() {
            "native.resumable" => {
                if let Some(node) = about {
                    match ack.ok {
                        true => self
                            .resumes
                            .insert(node, crate::resume::records(ack.resumable.as_ref())),
                        false => self.resumes.remove(&node),
                    };
                }
                true
            }
            "claude.resumable" => {
                if let Some(modal) = self.new_claude.as_mut() {
                    modal.found(match ack.ok {
                        true => Ok(ack
                            .resumable
                            .clone()
                            .and_then(|v| serde_json::from_value::<Vec<Stored>>(v).ok())
                            .unwrap_or_default()),
                        false => Err(ack
                            .message
                            .clone()
                            .or_else(|| ack.code.clone())
                            .unwrap_or_default()),
                    });
                }
                true
            }
            op if ack.ok && OPENS.contains(&op) => {
                self.open_when_listed(ack.id.clone());
                false
            }
            _ => false,
        }
    }

    pub(super) fn new_claude_key(&mut self, key: KeyEvent) {
        let Some(modal) = self.new_claude.as_mut() else {
            return;
        };
        match modal.key(key) {
            Went::Stay => {}
            Went::Close => self.new_claude = None,
            Went::Ask(op) => self.send_manage(op),
            Went::Send(op) => {
                self.new_claude = None;
                self.manage.sent(op.clone());
                self.send_manage(op);
            }
        }
    }

    pub(super) fn draw_new(&self, area: Rect, buf: &mut Buffer) {
        if let Some(modal) = self.new_muffit.as_ref() {
            modal.render(area, buf, &self.options.theme);
        }
        if let Some(modal) = self.new_claude.as_ref() {
            modal.render(area, buf, &self.options.theme);
        }
    }

    pub(super) fn resume_lines(&self, node: &str, width: u16) -> Vec<String> {
        let Some(records) = self.resumes.get(node).filter(|r| !r.is_empty()) else {
            return Vec::new();
        };
        let keys = &self.router.keys;
        let how = keys.hint(" · {navigate-mode} then {host-menu} on the host");
        let n = records.len();
        let mut lines = vec![format!(
            "  ↻ resume after reboot · {n}{}",
            how.unwrap_or_default()
        )];
        if self.prefs.hosts.resumes_folded(node) {
            return lines;
        }
        let room = usize::from(width).saturating_sub(4);
        lines.extend(records[resume::window(n, 0)].iter().map(|r| {
            let line = r.line(super::unix_now());
            format!("    {}", crate::sidebar::elide(&line, room))
        }));
        if n > resume::ROWS {
            lines.push(format!("    … {} more", n - resume::ROWS));
        }
        lines
    }
}
