//! What the hub's rules have this device told (docs/16, docs/38 §5).

use super::App;
use kampr_client::{Notice, Role};
use serde_json::json;

impl App {
    pub(super) fn watch_alerts(&mut self) {
        // No node tells an agent's grant.
        let told = {
            let state = self.client.state();
            state.caps().notices && state.role != Role::Agent
        };
        self.alerts.follow(told);
        if told && !self.watching_notices {
            self.watching_notices = self.client.send(json!({ "t": "notices.watch" }));
            self.count_autos();
        }
        let on_screen = self.on_screen();
        let state = self.client.state();
        self.alerts.herd(&state.herd, &on_screen);
    }

    pub(super) fn notices_lost(&mut self) {
        self.watching_notices = false;
        self.alerts.lost();
    }

    pub(super) fn noticed(&mut self, note: &Notice) {
        let answer = match (&note.act, note.kind.as_str()) {
            (Some(_), _) => Some(("answer in Automations", "{automations}")),
            (None, "approval") => Some(("answer on the herd", "{herd}")),
            _ => None,
        };
        let answer = answer.map(|(place, key)| match self.router.keys.hint(key) {
            Some(key) => format!("{place}, {key}"),
            None => place.to_string(),
        });
        self.alerts.notice(note, answer);
        self.watch_alerts();
        if note.kind == "rule" {
            self.count_autos();
        }
    }
}
