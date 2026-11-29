use super::{App, View};
use crate::convo::{Typed, Worker, box_of};
use crossterm::event::KeyEvent;
use kampr_core::conversation::InputAbility;

impl App {
    /// Who the pane's reply box is talking to when it is not the pane: the launched conversation
    /// open on screen, where the source takes messages for one. A box collecting an answer's words
    /// is the pane's.
    pub(super) fn worker(&self, pane: &str) -> Option<Worker> {
        if self.view(pane) != View::Conversation || self.composer.answering(pane).is_some() {
            return None;
        }
        let held = self
            .declared
            .get(pane)
            .filter(|held| held.can(InputAbility::Workers))?;
        let (id, head) = self.convo.open_worker(pane)?;
        Some(Worker {
            id: id.to_string(),
            head: head.to_string(),
            running: held.works(id),
        })
    }

    pub(super) fn worker_key(&mut self, pane: &str, worker: &Worker, key: KeyEvent) {
        let typing = box_of(pane, Some(&worker.id));
        if let Typed::Send(text) = self.composer.key(&typing, key)
            && let Err(why) = self.say_to(pane, worker, &text)
        {
            self.composer.replace(&typing, &text);
            self.note(why);
        }
    }

    fn say_to(&mut self, pane: &str, worker: &Worker, text: &str) -> Result<(), String> {
        if !self.writes() {
            return Err("this device is read-only".into());
        }
        if !worker.running {
            return Err(format!("not sent · {} has finished", worker.head));
        }
        let id = self
            .convo
            .again(pane, &worker.id, text)
            .unwrap_or_else(super::declared::mint);
        if !self.client.convo_say(pane, &worker.id, text, &id) {
            return Err("not delivered — the socket is down".into());
        }
        self.convo.saying(pane, &worker.id, id, text.to_string());
        self.note(format!("sent to {}", worker.head));
        Ok(())
    }

    pub(super) fn said(&mut self, pane: &str, sub: &str, id: &str, refused: Option<&str>) {
        let Some(why) = refused else {
            self.convo.handed(pane, sub, id);
            return;
        };
        if let Some(text) = self.convo.refused(pane, sub, id) {
            self.give_back(pane, sub, &text);
            self.note(format!("not sent · {why}"));
        }
    }

    /// Puts back what nothing has answered, for one pane or for all of them.
    pub(super) fn unanswered(&mut self, pane: Option<&str>) {
        for lost in self.convo.lost(pane) {
            self.give_back(&lost.pane, &lost.sub, &lost.text);
        }
    }

    fn give_back(&mut self, pane: &str, sub: &str, text: &str) {
        self.composer.take(&box_of(pane, Some(sub)), text);
    }

    /// A new socket follows no launched conversation, and the one on screen is what clears the
    /// messages waiting at its foot.
    pub(super) fn follow_workers(&self) {
        for (pane, id) in self.convo.reading_workers() {
            if self.worker(&pane).is_some() {
                self.client.convo_sub(&pane, &id, None);
            }
        }
    }

    /// What goes to the pane's terminal, refused while the box on screen is a worker's.
    pub(super) fn talking_past(&mut self, pane: &str, what: &str) -> bool {
        let Some(worker) = self.worker(pane) else {
            return false;
        };
        self.note(format!(
            "{what} goes to the pane, not {} · esc first",
            worker.head
        ));
        true
    }
}
