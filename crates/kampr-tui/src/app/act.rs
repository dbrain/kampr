//! What a bind does. The keymap is herdr's, the router is [`crate::input`], and this is the far
//! end of both: one arm per [`Action`], plus the surfaces a key reaches before the pane does.

use super::{Acked, App, Asker, Claim, Screen, View, navigable};
use crate::convo::{Part, box_of};
use crate::input::Outcome;
use crate::keymap::{Action, Bind, Dir, Mode};
use crate::manage::{MATCH_MIN_COLS, MATCH_MIN_ROWS, Progress};
use crate::mosaic::Axis;
use crate::mouse::Link;
use crate::render::fit;
use crate::sidebar::{self, Row};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Event, ManageError, Managed};
use kampr_term::Cell;
use serde_json::json;
use std::time::Duration;

/// How long the window has to hold still before its size is asked for.
const MATCH_SETTLE: Duration = Duration::from_millis(250);

/// How many times a refused claim is asked again before the window stops asking about that pane at
/// that size. A refusal is something else holding the pane (#21) or a link that dropped under the
/// op, which is seconds; asking for ever is a hot loop, and asking once gives up on a controller
/// that was a moment from letting go.
const MATCH_TRIES: u8 = 3;

impl App {
    pub fn key(&mut self, key: KeyEvent) {
        self.settle_manage();
        // **The panel keeps the keyboard while it is open.** Any key used to dismiss it, so it
        // could not be paged through even once it had more than a screen in it.
        if self.keybinds {
            self.help_key(key);
            return;
        }
        if self.pairing.as_mut().is_some_and(|pairing| pairing.key(key)) {
            return;
        }
        if self.overlay.is_some() && !self.manage.active() {
            self.overlay_key(key);
            return;
        }
        if self.detail.is_some() && !self.manage.active() {
            self.docker_key(key);
            return;
        }
        if self.host.is_some() && !self.manage.active() {
            self.host_key(key);
            return;
        }
        if self.new_claude.is_some() && !self.manage.active() {
            self.new_claude_key(key);
            return;
        }
        if self.new_muffit.is_some() && !self.manage.active() {
            self.new_muffit_key(key);
            return;
        }
        if self.sheet.is_some() && !self.manage.active() {
            self.sheet_key(key);
            return;
        }
        if self.admin.is_some() && !self.manage.active() {
            self.admin_key(key);
            return;
        }
        if self.viewer.is_some() && !self.manage.active() {
            self.viewer_key(key);
            return;
        }
        if self.switcher.active() {
            if self.router.keys.is(self.router.keys.goto, key) {
                self.switcher.close();
                return;
            }
            if crate::switcher::everywhere(key) && !self.switcher.commanding() {
                self.toggle_everywhere();
                return;
            }
            let items = self.switch_items();
            if let crate::switcher::Went::To(to) = self.switcher.key(key, &items) {
                self.go_to(to);
            }
            return;
        }

        // The modal has the keyboard while it is open, and it has it **first**: a digit typed
        // into a manage prompt, on a pane in conversation view with an outstanding question,
        // would otherwise be eaten as the answer to that question.
        if self.manage.active() {
            let went = self.manage.key(key);
            if !matches!(went, Progress::Idle) {
                self.manage_went(went);
                return;
            }
        }
        // The find prompt takes the keyboard the same way the modal above it does, and for the
        // same reason: every character of a query is a character some other surface would claim.
        match self.find.key(key) {
            crate::find::Took::Ignored => {}
            crate::find::Took::Consumed => return,
            crate::find::Took::Search { query, backward } => {
                self.search_scrollback(&query, backward);
                return;
            }
        }
        // The transcript's search prompt, for the same reason the one above it takes the keyboard:
        // every character of a query is a character the reply box would otherwise claim.
        match self.search.key(key) {
            crate::convo::Searched::Ignored => {}
            crate::convo::Searched::Consumed => return,
            crate::convo::Searched::Search(query) => {
                self.search_transcript(&query);
                return;
            }
        }
        if self.router.mode() == Mode::Pane && self.router.keys.is(self.router.keys.goto, key) {
            self.open_goto();
            return;
        }
        if self.router.mode() == Mode::Pane && self.files.is_some() && !self.router.prefixes(key) {
            self.with_files(|files| files.key(key));
            return;
        }
        if self.router.mode() == Mode::Pane && self.screen != Screen::Panes && !self.router.prefixes(key) {
            self.board_key(key);
            return;
        }
        // Only where there are two views: everywhere else the chord is the pane's.
        if self.router.mode() == Mode::Pane
            && self.router.keys.is(self.router.keys.swap, key)
            && self
                .focus
                .as_ref()
                .is_some_and(|pane| self.has_terminal(pane) && self.converses(pane))
        {
            self.toggle_view();
            return;
        }
        if self.router.mode() == Mode::Pane
            && key.code == KeyCode::Char('v')
            && key.modifiers == KeyModifiers::CONTROL
            && self.paste_picture()
        {
            return;
        }
        if self.router.mode() == Mode::Pane && !self.router.prefixes(key) && self.conversation_key(key) {
            return;
        }
        let before = self.router.mode();
        if before == Mode::Copy && (self.reading_key(key) || self.copy_key(key)) {
            return;
        }
        let outcome = self.router.key(key);
        self.carry_out(outcome, before);
    }

    /// A command picked from the box: what pressing its keys would have done.
    pub(super) fn run_bind(&mut self, bind: Bind) {
        let before = self.router.mode();
        let outcome = self.router.apply(bind);
        self.carry_out(outcome, before);
    }

    fn carry_out(&mut self, outcome: Outcome, before: Mode) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redrew => {}
            Outcome::Do(action) => self.act(action),
            Outcome::ToPane(text) => self.send(&text),
            Outcome::ToKeys(keys) => self.send_keys(&keys),
        }
        self.copy_follows(before);
        self.reading_follows(before);
        // The navigator has to have something to navigate, and the sidebar may be hidden.
        if before != Mode::Navigate && self.router.mode() == Mode::Navigate {
            self.sidebar_open = true;
        }
        if before == Mode::Navigate && self.router.mode() != Mode::Navigate {
            self.moving = None;
        }
        // Leaving the results puts the line down with them: a standing count over a transcript
        // nothing is stepping any more is a surface that looks live and answers no key.
        if before == Mode::Results && self.router.mode() != Mode::Results {
            self.search.close();
        }
    }

    fn help_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.scroll_help(-1),
            KeyCode::Down => self.scroll_help(1),
            KeyCode::PageUp => self.scroll_help(-10),
            KeyCode::PageDown => self.scroll_help(10),
            KeyCode::Home => self.scroll_help(i32::MIN / 2),
            KeyCode::End => self.scroll_help(i32::MAX / 2),
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') | KeyCode::Char('?') => {
                self.keybinds = false;
                self.help_top = 0;
            }
            _ => {}
        }
    }

    /// The chips last drawn for the question `pane` is asking now.
    fn chips(&self, pane: &str) -> Option<&super::chrome::Chips> {
        let asking = self.convo.pending(pane)?;
        let chips = self.layout.chips.iter().find(|chips| chips.pane == pane)?;
        (chips.id == asking.id).then_some(chips)
    }

    fn drawn_option(&self, pane: &str, key: &str) -> bool {
        self.chips(pane).is_some_and(|chips| {
            let mut drawn = chips.options.iter().zip(&chips.rects);
            drawn.any(|(option, rect)| option.key == key && !rect.is_empty())
        })
    }

    /// The conversation surface gets the keyboard before the pane does, and this is the order it
    /// hands it on in: a pending prompt, then the transcript's own scrolling, then the reply box.
    ///
    /// **Nothing here falls through to the PTY.** It used to: a key the conversation did not claim
    /// went straight to the pane, blind, with no box on screen to say where it had gone — which is
    /// what made "there is no clear way to enter a message" the right complaint about a surface
    /// that was in fact typing every character straight into the agent.
    fn conversation_key(&mut self, key: KeyEvent) -> bool {
        let Some(pane) = self.focus.clone() else {
            return false;
        };
        if self.view(&pane) != View::Conversation {
            return false;
        }
        let worker = self.worker(&pane);
        // **A prompt's keys are only the prompt's while the box is empty.** Once there is a draft,
        // `1` is a character somebody is writing and not an answer to a question behind it. A box
        // talking to a worker is never the question's: its first character may be the `1`.
        if worker.is_none()
            && self.composer.idle(&pane)
            && let KeyCode::Char(c) = key.code
            && let Some(offered) = self.convo.answer(&pane, c)
        {
            match self.drawn_option(&pane, &offered) {
                true => {
                    let id = self.convo.pending(&pane).and_then(|p| p.id.clone());
                    self.press(&pane, &offered, id);
                }
                false => self.note("that answer is not on screen here"),
            }
            return true;
        }
        if worker.is_none()
            && self.composer.idle(&pane)
            && key.code == KeyCode::Enter
            && key.modifiers.is_empty()
            && let Some((id, ticked)) = self
                .convo
                .pending(&pane)
                .filter(|p| p.multi)
                .map(|p| (p.id.clone(), p.options.iter().any(|o| o.chosen)))
        {
            match ticked && self.chips(&pane).is_none_or(|chips| chips.submit.is_none()) {
                true => self.note("submit is not on screen here"),
                false => self.submit(&pane, id.as_deref()),
            }
            return true;
        }
        if key.modifiers == KeyModifiers::ALT && key.code == KeyCode::Char('r') {
            self.start_reading();
            return true;
        }
        if key.modifiers == KeyModifiers::ALT
            && key.code == KeyCode::Char('o')
            && self.convo.open_context(&pane)
        {
            self.teardown();
            return true;
        }
        if self.composer.answering(&pane).is_none() && self.declared_key(&pane, key) {
            return true;
        }
        let role = self.client.state().role;
        if key.modifiers == KeyModifiers::ALT
            && let KeyCode::Char(c) = key.code
            && let Some(choice) = self.convo.hook_key(&pane, c, role)
        {
            let drawn = self
                .layout
                .hooks
                .iter()
                .any(|(at, shown, rect)| *at == pane && shown.key == choice.key && !rect.is_empty());
            match drawn {
                true => self.hooks(&pane, choice.act),
                false => self.note("that choice is not on screen here"),
            }
            return true;
        }
        // **Back out of a launched conversation before the box gets the key.** A draft the
        // composer would have cleared is kept: the reader is leaving a surface, not abandoning
        // what they were writing to the pane underneath it.
        if key.code == KeyCode::Esc
            && self.composer.answering(&pane).is_none()
            && self.convo.reading(&pane).is_some()
        {
            self.leave_thinking(&pane);
            self.convo.leave_launched(&pane);
            self.teardown();
            return true;
        }
        // The transcript's own scrolling, which is a different surface from the pane's ring and
        // from the box below it. Left and right are the box's, so they are not offered here.
        if matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
        ) {
            if key.code == KeyCode::PageUp
                && let Some(more) = self.convo.load_more(&pane)
            {
                self.load(&pane, more);
                return true;
            }
            if self.convo.key(&pane, key) {
                self.teardown();
                return true;
            }
        }
        if let Some(worker) = worker {
            self.worker_key(&pane, &worker, key);
            return true;
        }
        match self.composer.key(&pane, key) {
            crate::convo::Typed::Ignored => false,
            crate::convo::Typed::Changed => {
                self.suggest(&pane);
                true
            }
            crate::convo::Typed::Send(text) => {
                self.reply(&pane, &text);
                true
            }
            crate::convo::Typed::Answer(answering, text) => {
                if !self
                    .client
                    .answer(&pane, &answering.key, answering.id.as_deref(), Some(&text))
                {
                    self.note("not delivered — the socket is down");
                }
                true
            }
            crate::convo::Typed::Filled(answering, values) => {
                if !self
                    .client
                    .answer_form(&pane, &answering.key, answering.id.as_deref(), values)
                {
                    self.note("not delivered — the socket is down");
                }
                true
            }
            crate::convo::Typed::Refused(why) => {
                self.note(why);
                true
            }
        }
    }

    /// Only the key that was offered. The node decides whether a submit key follows, per harness,
    /// and an Enter is never synthesised (#43). An option answered with words opens the box for
    /// them instead, and sends nothing until they are written.
    pub(super) fn press(&mut self, pane: &str, key: &str, id: Option<String>) {
        let Some(pending) = self.convo.pending(pane) else {
            return;
        };
        let Some(option) = pending.options.iter().find(|o| o.key == key) else {
            return;
        };
        // A form's `1` is its submit, sent with the values of its fields.
        let form = (pending.form() && key == "1").then(|| crate::convo::Form::new(pending.fields.clone()));
        if !option.text && form.is_none() {
            self.client.answer(pane, key, id.as_deref(), None);
            return;
        }
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        let answering = crate::convo::Answering {
            key: key.to_string(),
            label: option.label.clone(),
            id,
            multi: pending.multi,
            form,
        };
        self.composer.answer_with(pane, answering);
    }

    pub(super) fn submit(&mut self, pane: &str, id: Option<&str>) {
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        if !self.convo.submittable(pane) {
            self.note("tick an answer first");
            return;
        }
        if !self.client.answer_submit(pane, id) {
            self.note("not delivered — the socket is down");
        }
    }

    pub(super) fn hooks(&mut self, pane: &str, act: crate::convo::Hooking) {
        use crate::convo::Hooking;
        let op = match act {
            Hooking::Later => {
                self.convo.later(pane);
                return;
            }
            Hooking::Install(mode) => {
                serde_json::json!({ "op": "claude.hooks.install", "at": pane, "mode": mode })
            }
            Hooking::Never => serde_json::json!({ "op": "claude.hooks.decline", "at": pane }),
        };
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        self.send_manage(op);
    }

    /// The text, then the carriage return, as **two** messages — so a harness that debounces sees
    /// the words settle before the newline that submits them. `pane.send_text` writes raw bytes
    /// with no framing (#9), which is why a multi-line reply goes as a paste.
    /// Answers whether it went.
    pub(super) fn reply(&mut self, pane: &str, text: &str) -> bool {
        if self.read_only(pane) {
            return false;
        }
        if !self.writes() {
            self.note("this device is read-only");
            return false;
        }
        let Some(pieces) = self.carried(pane, text) else {
            self.composer.replace(pane, text);
            return false;
        };
        let whole: String = pieces.iter().map(Part::text).collect();
        if self.say_queued(pane, text, &whole) {
            return true;
        }
        let sent = match text.contains('\n') {
            false => self.client.input(pane, &whole),
            true => pieces.iter().all(|piece| match piece {
                Part::Words(words) if words.contains('\n') => self.client.pasted(pane, words, false),
                piece => self.client.input(pane, piece.text()),
            }),
        };
        if !sent || !self.enter(pane) {
            self.composer.take(pane, text);
            self.note("not delivered — the socket is down");
            return false;
        }
        self.note("sent");
        true
    }

    /// The reply as it goes, or nothing while a picture in it is still on its way to the node.
    pub(super) fn carried(&mut self, pane: &str, text: &str) -> Option<Vec<Part>> {
        match self.composer.pictures.carry(pane, text) {
            Ok(pieces) => Some(pieces),
            Err(label) => {
                self.note(format!("{label} is still on its way"));
                None
            }
        }
    }

    pub fn paste(&mut self, data: &str) {
        if self.switcher.active() {
            self.switcher.insert(data);
            return;
        }
        if self.prompted(data) {
            return;
        }
        if self.files.is_some() {
            self.with_files(|files| files.paste(data));
            return;
        }
        if self.screen != Screen::Panes {
            return;
        }
        let pictures = crate::picture::dropped(data);
        if !pictures.is_empty() {
            self.send_pictures(pictures);
            return;
        }
        let Some(pane) = self.focus.clone() else { return };
        if self.read_only(&pane) {
            return;
        }
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        if let Some(worker) = self.worker(&pane) {
            let text = data.replace("\r\n", "\n").replace('\r', "\n");
            self.composer.insert(&box_of(&pane, Some(&worker.id)), &text);
            return;
        }
        // The box on screen is what is being written in; the pane's own line is behind it.
        if self.view(&pane) == View::Conversation {
            let text = data.replace("\r\n", "\n").replace('\r', "\n");
            self.composer.insert(&pane, &text);
            self.suggest(&pane);
            return;
        }
        if !self.client.pasted(&pane, data, true) {
            self.note("not delivered — the socket is down");
        }
    }

    /// Whether something over the pane has the keyboard, which a paste belongs to as a key does: the
    /// line being typed takes it, and a menu takes nothing.
    fn prompted(&mut self, data: &str) -> bool {
        let line = data.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.keybinds {
            return true;
        }
        if let Some(admin) = self.admin.as_mut().filter(|_| !self.manage.active()) {
            admin.paste(&line);
            return true;
        }
        if let Some(pairing) = self.pairing.as_mut() {
            let taken = line
                .chars()
                .map(|c| pairing.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)));
            if taken.fold(false, |any, took| any | took) {
                return true;
            }
        }
        if self.manage.active() {
            self.manage.paste(&line);
            return true;
        }
        if let Some(modal) = self.new_claude.as_mut() {
            modal.paste(&line);
            return true;
        }
        if let Some(modal) = self.new_muffit.as_mut() {
            modal.paste(&line);
            return true;
        }
        if self.overlay_paste(&line) {
            return true;
        }
        if self.detail.is_some() || self.host.is_some() || self.sheet.is_some() {
            return true;
        }
        self.find.paste(&line) || self.search.paste(&line)
    }

    /// Whether the clipboard held a picture to send; a `ctrl+v` with none is the pane's own key.
    fn paste_picture(&mut self) -> bool {
        let Some(bytes) = (self.pictures)() else {
            return false;
        };
        self.send_pictures(vec![(bytes, "clipboard".to_string())]);
        true
    }

    /// Typed into a terminal as they come; held in a reply box until the reply goes.
    fn send_pictures(&mut self, pictures: Vec<(Vec<u8>, String)>) {
        let Some(pane) = self.focus.clone() else { return };
        if self.read_only(&pane) {
            return;
        }
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        if self.talking_past(&pane, "a picture") {
            return;
        }
        let held = self.view(&pane) == View::Conversation;
        if held && self.composer.answering(&pane).is_some() {
            self.note("an answer takes words · esc first");
            return;
        }
        if held && !self.attaches(&pane) {
            self.note("this conversation takes no pictures");
            return;
        }
        let many = pictures.len();
        let bytes: usize = pictures.iter().map(|(bytes, _)| bytes.len()).sum();
        for (bytes, name) in pictures {
            let sent = match held {
                true => {
                    let id = super::declared::mint();
                    let sent = self.client.hand_over(&pane, &bytes, &name, &id);
                    if sent {
                        self.composer.attach(&pane, &id, &name);
                    }
                    sent
                }
                false => self.client.paste(&pane, &bytes, &name),
            };
            if !sent {
                self.note("not delivered — the socket is down");
                return;
            }
        }
        let what = match many {
            1 => "a picture".to_string(),
            n => format!("{n} pictures"),
        };
        let verb = if held { "attached" } else { "sent" };
        self.note(format!("{verb} {what} · {} KB", bytes.div_ceil(1024)));
    }

    pub(super) fn picture_answered(&mut self, answer: &kampr_client::Pasted) {
        if let Some((label, why)) = self.composer.pictures.answered(answer) {
            self.composer.detach(&answer.pane, &label);
            self.note(format!("{label} was refused · {why}"));
        }
    }

    pub(super) fn pictures_lost(&mut self, pane: Option<&str>) {
        for (pane, label) in self.composer.pictures.lost(pane) {
            self.composer.detach(&pane, &label);
            self.note(format!("{label} was not delivered"));
        }
    }

    fn send(&mut self, text: &str) {
        let Some(pane) = self.focus.clone() else { return };
        if self.read_only(&pane) {
            return;
        }
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        if self.talking_past(&pane, "that key") {
            return;
        }
        if !self.client.typed(&pane, text) {
            self.note("not delivered — the socket is down");
        }
    }

    fn send_keys(&mut self, keys: &[String]) {
        let Some(pane) = self.focus.clone() else { return };
        if self.read_only(&pane) {
            return;
        }
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        if self.talking_past(&pane, "that key") {
            return;
        }
        let names: Vec<&str> = keys.iter().map(String::as_str).collect();
        if !self.client.keys(&pane, &names) {
            self.note("not delivered — the socket is down");
        }
    }

    /// The ack is carried back rather than dropped. A **successful** op produces no frame the
    /// manage surface can otherwise see, so its in-flight notice would age out instead of
    /// resolving — and `layout.export`'s tree would never arrive.
    /// Sends one op — or, for a fleet run, the one op per host it expands into.
    ///
    /// **The expansion happens here rather than in the panel** because it needs the herd as it is
    /// at the moment of sending, and because one instruction reaching several machines is worth
    /// having in exactly one place.
    pub(super) fn manage_went(&mut self, went: Progress) {
        match went {
            Progress::Idle | Progress::Consumed | Progress::Cancelled => {}
            Progress::Make(making, node) => self.make(making, &node),
            Progress::Browse { node, ask } => self.browse(&node, ask),
            Progress::Port(target) => self.open_port(target),
            Progress::Automate(pane) => {
                let named = self
                    .client
                    .state()
                    .herd
                    .pane(&pane)
                    .map(|p| sidebar::row_name(p, false));
                self.automate(&pane, &named.unwrap_or_default(), None);
            }
            Progress::Copy(text) => {
                self.clip(&text);
                self.note(format!("copied {text}"));
            }
            Progress::Send(op) => self.dispatch(op),
        }
    }

    pub(super) fn dispatch(&mut self, op: serde_json::Value) {
        if op["op"] == "fleet.run" && op["node"].is_null() {
            let command = op["command"].as_str().unwrap_or_default().to_string();
            let ops = {
                let state = self.client.state();
                kampr_client::fleet::fan_out(&command, op["cwd"].as_str(), &state.herd)
            };
            match ops {
                Ok(ops) => {
                    self.open(Screen::Fleet);
                    for one in ops {
                        self.send_manage(one);
                    }
                }
                Err(e) => self.manage.refused("fleet.run", &e.to_string()),
            }
            return;
        }
        // **The off switch, and it is a real op rather than a switch with no wire behind it.** The
        // size menu's release is what an operator presses to stop a pane being matched, so this is
        // where the answer is remembered — otherwise the next `fit` would claim it straight back.
        if op["op"] == "pane.size"
            && let Some(at) = op["at"].as_str()
        {
            match op["mode"].as_str() {
                Some("release") => {
                    self.unmatched.insert(at.to_string());
                    if self.matching.as_ref().is_some_and(|(p, _, _)| p == at) {
                        self.matching = None;
                    }
                    if self.asking.as_ref().is_some_and(|(p, _, _)| p == at) {
                        self.asking = None;
                    }
                    self.declined = None;
                    self.settling = None;
                }
                Some("match") => {
                    self.unmatched.remove(at);
                }
                _ => {}
            }
        }
        self.send_manage(op);
    }

    /// The standing intent to hold the focused pane at this window's own size, and the one place
    /// in this client that asks for a resize nobody typed.
    ///
    /// It is ADR 0012's op under a setting, not a second path: the same `pane.size`, the same
    /// 80x24 floor, and a hold the node ties to this websocket so that a client which dies takes
    /// the hold with it. See [ADR 0013](../../../../docs/adr/0013-a-standing-intent-to-match-the-view.md).
    ///
    /// **A board run is skipped and needs to be.** It is a pty this node forked for a job of its
    /// own, sized when the run started, with no operator desk to trample — rule 3's other half. A
    /// live agent run is held like any session: the operator takes it over (docs/28).
    pub fn match_view(&mut self, pane: Option<&str>, cols: u16, rows: u16) {
        self.matching_step(pane, cols, rows);
        // What the size menu offers, and whether it offers "start" or "stop".
        self.manage.observing(crate::manage::Matched {
            cols,
            rows,
            on: self.matching.is_some(),
        });
    }

    /// Whether this window holds `pane` at its own `cols` by `rows`, or will once the size settles.
    pub(super) fn matches(&self, pane: &str, cols: u16, rows: u16) -> bool {
        self.options.match_view
            && !self.unmatched.contains(pane)
            && cols >= MATCH_MIN_COLS
            && rows >= MATCH_MIN_ROWS
            && self
                .client
                .state()
                .herd
                .pane(pane)
                .is_some_and(|entry| !crate::kind::own_geometry(entry))
    }

    fn matching_step(&mut self, pane: Option<&str>, cols: u16, rows: u16) {
        let want = pane.filter(|pane| self.matches(pane, cols, rows));
        let target = want.map(|pane| (pane.to_string(), cols, rows));
        if self
            .declined
            .as_ref()
            .is_some_and(|(claim, _)| Some(claim) != target.as_ref())
        {
            self.declined = None;
        }
        // What this window is holding or has asked to hold, which are the same answer to "is this
        // target already spoken for" and never both at once.
        let standing = self.matching.as_ref().or(self.asking.as_ref()).cloned();
        if standing != target
            && let Some((held, _, _)) = self.matching.take().or_else(|| self.asking.take())
        {
            self.spawn_manage(
                json!({ "op": "pane.size", "at": held, "mode": "release" }),
                Asker::Release,
                None,
            );
        }
        if self.lost.is_some() && self.lost != target {
            self.lost = None;
        }
        let Some(target) = target else {
            self.settling = None;
            return;
        };
        if self.lost.as_ref() == Some(&target) {
            return;
        }
        // An ask already out, or one the node has refused often enough to stop asking about, is
        // not asked again by the next redraw.
        if standing.as_ref() == Some(&target)
            || self
                .declined
                .as_ref()
                .is_some_and(|(claim, tries)| *claim == target && *tries >= MATCH_TRIES)
        {
            return;
        }
        // The window has to hold still first. A drag arrives as a run of `Resize` events and every
        // one of them would otherwise claim the PTY again.
        let now = std::time::Instant::now();
        match &self.settling {
            Some((seen, since)) if *seen == target => {
                if now.duration_since(*since) < MATCH_SETTLE {
                    return;
                }
            }
            _ => {
                self.settling = Some((target, now));
                return;
            }
        }
        let claim = self.settling.take().expect("a settled size").0;
        let (pane, cols, rows) = claim.clone();
        self.asking = Some(claim.clone());
        self.spawn_manage(
            json!({ "op": "pane.size", "at": pane, "cols": cols, "rows": rows, "mode": "match" }),
            Asker::Claim(claim),
            None,
        );
    }

    pub(super) fn send_manage(&mut self, op: serde_json::Value) {
        self.spawn_manage(op, Asker::Operator, None);
    }

    pub(super) fn send_manage_about(&mut self, op: serde_json::Value, about: String) {
        self.spawn_manage(op, Asker::Operator, Some(about));
    }

    pub(super) fn spawn_manage(&mut self, op: serde_json::Value, asker: Asker, about: Option<String>) {
        let client = self.client.clone();
        let acked = self.acked.clone();
        let name = op["op"].as_str().unwrap_or_default().to_string();
        tokio::spawn(async move {
            let ack = match client.manage(op).await {
                Ok(ack) => ack,
                Err(ManageError::Refused {
                    op, code, message, ..
                }) => Managed {
                    op,
                    ok: false,
                    code: Some(code),
                    message: Some(message),
                    ..Managed::default()
                },
                Err(e) => Managed {
                    op: name,
                    ok: false,
                    message: Some(e.to_string()),
                    ..Managed::default()
                },
            };
            let _ = acked.send(Acked { ack, asker, about });
        });
    }

    /// #241 sanctions this: a session ack is a promise the host already agrees, and the kinds and
    /// sessions a menu draws come from `caps` alone — so an op that changed them asks again.
    pub(super) fn settle_manage(&mut self) {
        while let Ok(Acked { ack, asker, about }) = self.acks.try_recv() {
            let refresh = ack.ok && ack.op.starts_with("session.");
            // **And it stops there.** The manage panel reports ops the operator typed; the
            // standing hold is not one, and putting its ack on the panel's strip covered the
            // sentence that says the pane is being held with a notice about an op nobody asked
            // for, for eight seconds, on every window resize.
            match asker {
                Asker::Operator => {}
                Asker::Claim(claim) => {
                    self.claim_answered(claim, ack.ok);
                    continue;
                }
                Asker::Release => continue,
                Asker::Search { generation, place } => {
                    self.searches
                        .answered(generation, place, ack, std::time::Instant::now());
                    continue;
                }
                Asker::Away { since, node, machine } => {
                    self.away_told(since, &node, &machine, ack);
                    continue;
                }
                Asker::Summary { pane } => {
                    self.away_summarised(&pane, ack);
                    continue;
                }
                Asker::Pulls(about) => {
                    self.pulls_told(about, ack);
                    continue;
                }
                Asker::Autos(about) => {
                    self.autos_told(about, ack);
                    continue;
                }
                Asker::History { node } => {
                    self.ended.insert(node, ack.history.unwrap_or_default());
                    continue;
                }
            }
            if self.docker_ack(&ack) || self.headless_ack(&ack, about) {
                continue;
            }
            self.manage.observe(&Event::Managed(Box::new(ack)));
            if refresh {
                self.client.request_caps();
            }
        }
    }

    /// A pane is held when the node says it is. A refusal is a contended controller rather than a
    /// wrong size — herdr refuses the second one outright (#21) — so it is asked again a few times
    /// and then left to the next thing that moves the window or the pane.
    fn claim_answered(&mut self, claim: Claim, ok: bool) {
        if self.asking.as_ref() != Some(&claim) {
            return;
        }
        self.asking = None;
        if ok {
            self.declined = None;
            self.matching = Some(claim);
            return;
        }
        let tries = match &self.declined {
            Some((declined, tries)) if *declined == claim => tries + 1,
            _ => 1,
        };
        self.declined = Some((claim, tries));
    }

    pub(super) fn act(&mut self, action: Action) {
        use Action::*;
        match action {
            Detach => {
                if let Some(pane) = self.focus.clone() {
                    self.visit(&pane);
                }
                self.quit = true;
            }
            Keybinds => self.keybinds = true,
            ToggleSidebar => self.toggle_sidebar(),
            HerdView => self.open(match self.screen {
                Screen::Herd => Screen::Panes,
                Screen::Panes | Screen::Fleet => Screen::Herd,
            }),
            FleetView => self.open(match self.screen {
                Screen::Fleet => Screen::Panes,
                Screen::Panes | Screen::Herd => Screen::Fleet,
            }),
            // Zoom narrows the mosaic to one pane and widens it back to the tab's, so it moves
            // the subscription the same way a focus does.
            ZoomPane => {
                self.zoomed = !self.zoomed;
                self.sync_watches();
            }
            LastPane => {
                if let Some(last) = self.last.clone() {
                    self.focus(last);
                }
            }
            CyclePaneNext => self.cycle(1),
            CyclePanePrevious => self.cycle(-1),
            FocusPane(dir) => self.focus_toward(dir),
            NextTab => self.tab(1),
            PreviousTab => self.tab(-1),
            SwitchTab(n) => self.switch_tab(n),
            Scroll(dir) => {
                if !self.walk(action) {
                    self.scroll(dir);
                }
            }
            // Vertical movement scrolls the surface rather than panning a second axis: history
            // and the live grid are one window, not two panels.
            Pan(Dir::Up) => self.scroll(Dir::Up),
            Pan(Dir::Down) => self.scroll(Dir::Down),
            Pan(dir) => self.pan(dir, 4),
            PanEdge(dir) => self.pan(dir, u16::MAX),
            PanReset => {
                if let Some(pane) = self.focus.clone() {
                    self.pans.insert(pane.clone(), fit::Pan::default());
                    self.scrolls.insert(pane, 0);
                }
            }
            // The navigator's `Move` walks the sidebar; copy mode's walks its cursor over the
            // surface. A conversation has no cursor, and there moving the view is what is left.
            Move(dir) => match self.router.mode() {
                Mode::Navigate => self.move_pick(dir),
                _ if self.walk(action) => {}
                _ => match dir {
                    Dir::Up | Dir::Down => self.scroll(dir),
                    Dir::Left | Dir::Right => self.pan(dir, 1),
                },
            },
            WordNext | WordBack | WordEnd | ParagraphNext | ParagraphBack | LineStart | FirstNonBlank
            | LineEnd | HistoryTop | HistoryBottom | HalfPageUp | HalfPageDown => {
                self.walk(action);
            }
            OpenWorkspace => self.open_pick(),
            ToggleOrder => self.list(self.prefs.list.flip()),
            Switcher => self.open_goto(),
            Commands => self.switcher.open_commands(),
            PairDevice => self.open_pair_device(),
            Settings => self.open_admin(crate::admin::Section::Node),
            PinPane => self.pin(),
            ClearMosaic => {
                self.pinned.clear();
                self.sync_watches();
                self.mosaic_moved();
                self.note("the mosaic is this tab's panes again");
            }
            SwitchWorkspace(n) => {
                let machine = self
                    .rows()
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| matches!(row, Row::Node { .. }))
                    .nth(n as usize - 1)
                    .map(|(i, _)| i);
                if let Some(at) = machine {
                    self.moving = None;
                    self.pick = at;
                }
            }
            Wider => self.resize(Axis::Across, true),
            Narrower => self.resize(Axis::Across, false),
            Taller => self.resize(Axis::Down, true),
            Shorter => self.resize(Axis::Down, false),
            Arrange => self.arrange(),
            Docker(op) => self.docker_on_pick(op),
            Files => self.browse_here(false),
            Changes => self.browse_here(true),
            Ports => self.ports_here(),
            Away => self.open_away(),
            Pulls => self.open_pulls(),
            Automations => self.open_autos(),
            CycleArea(by) => self.cycle_area(by),
            HostMenu => self.host_on_pick(),
            FocusMachine => self.focus_machine_on_pick(),
            ClearFocus => self.clear_focus(),
            MoveMachine(by) => self.move_machine(by),
            QuickSession => self.add_on_pick(Self::quick_session),
            MakeOnHost => self.add_on_pick(Self::make_menu),
            CopyReply => self.copy_reply(),
            CopyExchange => self.copy_exchange(),
            FoldAll => self.fold_all(),
            ToggleWrap => self.toggle_wrap(),
            Pictures => self.open_pictures(),
            Usage => self.open_usage(),
            PlayPause => self.turn(crate::sound::Knob::Toggle),
            SeekBack => self.turn(crate::sound::Knob::By(-15)),
            SeekOn => self.turn(crate::sound::Knob::By(15)),
            StopSound => self.turn(crate::sound::Knob::Stop),
            ListMatches => self.search.list(),
            OpenLaunched => self.open_launched(),
            TakeDeskLine => self.take_desk_line(),
            ToggleView => self.toggle_view(),
            ToggleMouse => self.toggle_mouse(),
            Copy => self.copy(),
            Select | SelectLine => {
                let kind = match action {
                    SelectLine => crate::copy::Kind::Lines,
                    _ => crate::copy::Kind::Chars,
                };
                if !self.copy_select(kind) {
                    let copies = self.router.keys.hint(" — {copy} copies the code block here");
                    self.note(format!(
                        "copy mode selects on a terminal{}",
                        copies.unwrap_or_default()
                    ));
                }
            }
            // The one gesture that navigates a URL a pane's output offered, and it is the
            // operator's rather than the pane's.
            OpenNotificationTarget => match self.offered.take() {
                Some(link) => self.open_link(&link.url, link.node.as_deref()),
                None => self.note("no link has been offered"),
            },
            SearchForward => self.open_find(false),
            SearchBack => self.open_find(true),
            RepeatSearch => self.step_search(true),
            RepeatSearchBack => self.step_search(false),
            NeedsYou => self.needs_you(),
            StepMachine(by) => self.step_machine(by),
            Themes => self.open_themes(),
            Layouts => self.open_layouts(),
            ReloadConfig | EditScrollback => self.note("not in this build"),
            other => self.begin_manage(other),
        }
    }

    pub(super) fn begin_manage(&mut self, action: Action) {
        let pane = self.focus.clone();
        let state = self.client.state();
        let caps = state.caps();
        let role = state.role;
        let opened = self
            .manage
            .begin(action, &state.herd, pane.as_deref(), &caps, role);
        drop(state);
        match opened {
            Some(prompt) => {
                if let Some(op) = prompt.op {
                    self.dispatch(op);
                }
            }
            None if !role.writes() => self.note("this device is read-only"),
            None if !caps.manage => self.note("this node does not claim manage"),
            None => self.note("not in this build"),
        }
    }

    pub(super) fn toggle_view(&mut self) {
        let Some(pane) = self.focus.clone() else { return };
        if !self.has_terminal(&pane) {
            self.note("this pane has no terminal");
            return;
        }
        if !self.converses(&pane) {
            self.note("no conversation here");
            return;
        }
        let next = match self.view(&pane) {
            View::Terminal => View::Conversation,
            View::Conversation => View::Terminal,
        };
        self.views.insert(pane.clone(), next);
        if next == View::Conversation {
            self.convo.reopened(&pane);
        }
        self.teardown();
        let name = match next {
            View::Terminal => "terminal",
            View::Conversation => "conversation",
        };
        // A merge, so storing the view does not forget anything else this pane's blob holds.
        self.client
            .write_prefs(&pane, serde_json::json!({ "view": name }));
    }

    fn toggle_mouse(&mut self) {
        let Some(pane) = self.focus.clone() else { return };
        let on = !self.mouse.passes_through(&pane);
        self.mouse.set_passthrough(&pane, on);
        self.client.write_prefs(&pane, serde_json::json!({ "mouse": on }));
        // Armed, the borrowed row carries `mouse → pane` for as long as it is armed, and a note
        // saying the same thing for five seconds would only outrank it. Disarming has no standing
        // indicator, so it is the half that still needs saying.
        if !on {
            self.note("the mouse stays with kampr");
        }
    }

    /// **The selection, not the grid.** A whole-screen copy is not what `prefix [ y` means at a
    /// desk, and it is not what the operator dragged over.
    /// **One key, two surfaces.** On the grid it is the selection a drag left behind; on a
    /// transcript there is no selection to have — the mouse is captured and copy mode walks the
    /// pane's ring, not the conversation — so it is the code block the reader is looking at.
    fn copy(&mut self) {
        let Some(pane) = self.focus.clone() else { return };
        if self.view(&pane) == View::Conversation {
            match self.convo.code(&pane) {
                Some(text) => {
                    self.clip(&text);
                    self.note(format!("copied {} lines of code", text.lines().count()));
                }
                None => self.note("no code block above the fold to copy"),
            }
            return;
        }
        let text = {
            let state = self.client.state();
            let Some(held) = state.pane(&pane) else { return };
            let ring = self.rings.get(&pane).map(Vec::as_slice).unwrap_or_default();
            let surface: Vec<&[Cell]> = ring
                .iter()
                .map(Vec::as_slice)
                .chain(held.rows().iter().map(Vec::as_slice))
                .collect();
            let (cols, _) = held.geometry();
            self.mouse.selected_text(&surface, cols)
        };
        let Some(text) = text else {
            self.note("nothing is selected — v selects, or drag over the grid");
            return;
        };
        self.clip(&text);
        match text.lines().count() {
            0 | 1 => self.note(format!("copied {} characters", text.chars().count())),
            lines => self.note(format!("copied {lines} lines")),
        }
        if self.router.mode() == Mode::Copy {
            self.router.leave();
        }
    }

    /// Takes what is half-typed at the pane's own keyboard, because `input` **appends** to it: a
    /// sentence begun at the desk and a reply sent from here submit as one run-on line, and the
    /// strip that says so is the only warning there has ever been.
    ///
    /// The words arrive in the box **before** the pane is emptied, so a dropped socket costs a
    /// clear that did not happen rather than a sentence that is nowhere.
    fn take_desk_line(&mut self) {
        let Some(pane) = self.focus.clone() else { return };
        let Some((line, clear)) = self
            .convo
            .desk_line(&pane)
            .map(|(l, c)| (l.to_string(), c.map(str::to_string)))
        else {
            self.note("nothing is half-typed at that pane's own keyboard");
            return;
        };
        let Some(clear) = clear else {
            self.note("nobody has measured how to empty this harness's composer — left alone");
            return;
        };
        if !self.writes() {
            self.note("this device is read-only");
            return;
        }
        self.composer.take(&pane, &line);
        match self.client.input(&pane, &clear) {
            true => self.note("taken — the pane's own line is yours now"),
            false => self.note("not delivered — the socket is down"),
        }
    }

    /// The conversation the pane's agent launched, opened for reading.
    ///
    /// **Newest first, then back through the older ones**, because a turn that launched three
    /// subagents at once gives a reader no other way to name which one they want, and the newest
    /// is the one the question is nearly always about. The node follows one at a time, so opening
    /// another is what replaces it.
    fn open_launched(&mut self) {
        let Some(pane) = self.focus.clone() else { return };
        if self.view(&pane) != View::Conversation {
            self.note(match self.router.keys.swapping() {
                Some(keys) => format!("{keys} for the conversation first"),
                None => "open the conversation first".into(),
            });
            return;
        }
        let launches = self.convo.launches(&pane);
        if launches.is_empty() {
            self.note("this agent has not launched a conversation");
            return;
        }
        let at = match self.convo.reading(&pane).and_then(|open| {
            launches
                .iter()
                .position(|launch| launch.id == open)
                .map(|at| at.checked_sub(1).unwrap_or(launches.len() - 1))
        }) {
            Some(at) => at,
            None => launches.len() - 1,
        };
        let launch = launches[at].clone();
        self.leave_thinking(&pane);
        self.convo.open_launched(&pane, &launch);
        self.client.convo_sub(&pane, &launch.id, None);
        match launches.len() {
            1 => self.note(format!("{} · esc to come back", launch.head)),
            total => self.note(format!(
                "{} · {} of {total} launched · esc to come back",
                launch.head,
                total - at
            )),
        }
    }

    /// What the pointer left behind on the pane that was just drawn: the text of a finished drag,
    /// and the link under the cell that was clicked.
    ///
    /// A **declared** OSC 8 URI opens; a **detected** bare URL is offered and never followed,
    /// because pane output is attacker-influenceable. A declared one is narrowed to the two
    /// schemes a terminal client has any business handing to a desktop opener, for the same
    /// reason: a harness declares the URI, but so can anything else writing to that PTY.
    pub(super) fn pointed(&mut self, pane: &str, copied: Option<String>, link: Option<Link>) {
        if let Some(text) = copied {
            self.clip(&text);
            self.note(format!("copied {} characters", text.chars().count()));
        }
        // **Declared is offered, not followed.** A harness declares an OSC 8 URI and so does
        // anything else writing to that PTY, so a pane can wrap its whole visible region in one
        // link and turn every click — including the one that only meant to focus it — into a
        // navigation it chose. `prefix o` is the single gesture that navigates, and it is the
        // operator's.
        match link {
            Some(Link::Declared(url)) | Some(Link::Detected(url)) => {
                // A navigable one is carried by `offered` on the borrowed row until it is
                // replaced; only the refusal needs a note of its own.
                if !navigable(&url) {
                    let keys = self.router.keys.keys("open-link").unwrap_or("open-link".into());
                    self.note(format!("{url} — not a web link; {keys} will not open it"));
                }
                self.offered = Some(super::Offered {
                    url,
                    node: self.machine_of(pane),
                });
            }
            None => {}
        }
    }

    fn cycle(&mut self, by: i32) {
        let mosaic = self.mosaic();
        if mosaic.len() < 2 {
            return;
        }
        let at = mosaic
            .iter()
            .position(|p| Some(p.as_str()) == self.focus.as_deref())
            .unwrap_or(0);
        let next = (at as i32 + by).rem_euclid(mosaic.len() as i32) as usize;
        self.focus(mosaic[next].clone());
    }

    pub(super) fn tabs(&self) -> Vec<(String, String)> {
        let Some(focus) = self.focus.clone() else {
            return Vec::new();
        };
        let state = self.client.state();
        let Some(entry) = state.herd.pane(&focus) else {
            return Vec::new();
        };
        let mut seen: Vec<(String, String)> = Vec::new();
        for pane in state
            .herd
            .panes
            .iter()
            .filter(|p| entry.workspace_id.is_some() && p.workspace_id == entry.workspace_id)
        {
            let Some(id) = pane.tab_id.clone() else { continue };
            if seen.iter().any(|(t, _)| *t == id) {
                continue;
            }
            let name = pane.tab.clone().unwrap_or_else(|| sidebar::row_name(pane, true));
            seen.push((id, name));
        }
        seen
    }

    fn tab(&mut self, by: i32) {
        let tabs = self.tabs();
        if tabs.is_empty() {
            return;
        }
        let here = self
            .focus
            .as_ref()
            .and_then(|f| self.client.state().herd.pane(f).and_then(|p| p.tab_id.clone()));
        let at = here
            .and_then(|id| tabs.iter().position(|(t, _)| *t == id))
            .unwrap_or(0);
        let next = (at as i32 + by).rem_euclid(tabs.len() as i32) as usize;
        self.open_tab(&tabs[next].0);
    }

    fn switch_tab(&mut self, n: u8) {
        let tabs = self.tabs();
        if let Some((id, _)) = tabs.get(n as usize - 1) {
            let id = id.clone();
            self.open_tab(&id);
        }
    }

    pub(super) fn open_tab(&mut self, tab: &str) {
        let pick = self
            .client
            .state()
            .herd
            .panes
            .iter()
            .find(|p| p.tab_id.as_deref() == Some(tab))
            .map(|p| p.id.clone());
        if let Some(pick) = pick {
            self.focus(pick);
        }
    }

    fn pan(&mut self, dir: Dir, by: u16) {
        let Some(pane) = self.focus.clone() else { return };
        let pan = self.pans.entry(pane).or_default();
        match dir {
            Dir::Left => pan.col = pan.col.saturating_sub(by),
            Dir::Right => pan.col = pan.col.saturating_add(by),
            Dir::Up => pan.row = pan.row.saturating_sub(by),
            Dir::Down => pan.row = pan.row.saturating_add(by),
        }
    }

    /// A `scrollback` message landed: decode this pane's ring once, here, so the draw path only
    /// ever reads it.
    pub fn absorb_ring(&mut self, pane: &str) {
        let state = self.client.state();
        let Some(held) = state.pane(pane) else { return };
        let rows: Vec<Vec<kampr_term::Cell>> =
            held.history().doc().rows.into_iter().map(|r| r.cells).collect();
        let end = held.history().end();
        drop(state);
        self.hidden.held(pane, end, std::time::Instant::now());
        self.rings.insert(pane.to_string(), rows);
    }

    /// Hidden rather than disabled when the node has no verb for it, which is the rule every other
    /// affordance here follows. A prompt that took a query and then waited for ever would be worse
    /// than saying so, and a client newer than the node it dialled is ordinary.
    /// **Two histories, one key.** A pane's scrollback is what was drawn on it; its transcript is
    /// what the agent recorded, which outlives any number of `clear`s — so the surface on screen
    /// decides which of them `/` is about. Copy mode walks the grid whatever view is under it, so
    /// a search opened from inside it is the grid's.
    fn open_find(&mut self, backward: bool) {
        let conversation = self
            .focus
            .clone()
            .is_some_and(|pane| self.view(&pane) == View::Conversation);
        if conversation && self.router.mode() != Mode::Copy {
            self.search.open();
            return;
        }
        if !self.client.state().caps().find {
            self.note("this node has no search — it is older than this client");
            return;
        }
        self.find.open(backward);
    }

    /// The whole transcript where the node has the verb, and the turns held here where it has
    /// not. **The count says which**, because one that covers the page the reader opened on must
    /// never read as though it covered the conversation.
    fn search_transcript(&mut self, query: &str) {
        let Some(pane) = self.focus.clone() else {
            self.note("no pane to search");
            return;
        };
        self.router.enter(Mode::Results);
        // **Only about the pane's own conversation.** There is no verb that searches a launched
        // one, and an answer about the pane would name turns the transcript on screen does not
        // hold and never will — a walk that cannot end. What is on screen is searched here.
        let whole = self.convo.reading(&pane).is_none() && self.client.state().caps().convo_find;
        if whole && self.client.convo_find(&pane, query) {
            self.search.asking(&pane, query);
            return;
        }
        let matches = self.convo.search_held(&pane, query);
        let total = matches.len() as u32;
        self.search.found(&pane, query, matches, total, false);
        self.aim_at_match(&pane);
    }

    /// Puts the transcript on the turn the search is standing on, walking back through pages
    /// where the hit is older than anything held.
    pub(super) fn aim_at_match(&mut self, pane: &str) {
        let Some(turn) = self.search.at(pane).map(|hit| hit.turn.clone()) else {
            return;
        };
        match self.convo.aim(pane, &turn) {
            crate::convo::Aimed::Shown => {}
            crate::convo::Aimed::Paging(before) => {
                self.client.convo_load(pane, Some(&before));
            }
            crate::convo::Aimed::Gone => self.note("that turn is older than this transcript goes"),
        }
    }

    /// Sends the query to the node, which is the only thing that can answer it: this client holds
    /// a window on the pane's history and the search is of the whole of it (#511).
    pub(super) fn search_scrollback(&mut self, query: &str, backward: bool) {
        let Some(pane) = self.focus.clone() else {
            self.note("no pane to search");
            return;
        };
        if !self.client.find(&pane, query, backward, None) {
            self.note("not delivered — the socket is down");
        }
    }

    fn step_search(&mut self, forward: bool) {
        let Some(pane) = self.focus.clone() else { return };
        if self.router.mode() == Mode::Results {
            match self.search.step(&pane, forward).is_some() {
                true => self.aim_at_match(&pane),
                false => self.note("nothing to step through"),
            }
            return;
        }
        match self.find.step(&pane, forward) {
            Some(from_bottom) => self.show_match(&pane, from_bottom),
            None => self.note("nothing to step through — search first"),
        }
    }

    /// Puts the matched row on screen with a little history above it, because a match pinned to
    /// the top edge is a match with no context, and the context is what somebody searching wants.
    pub(super) fn show_match(&mut self, pane: &str, from_bottom: u32) {
        const CONTEXT: u32 = 3;
        let at = u16::try_from(from_bottom.saturating_sub(CONTEXT)).unwrap_or(u16::MAX);
        self.scrolls.insert(pane.to_string(), at);
    }

    fn scroll(&mut self, dir: Dir) {
        let Some(pane) = self.focus.clone() else { return };
        let by = self
            .layout
            .pane(&pane)
            .map(|placed| placed.rect.height.saturating_sub(2).max(1))
            .unwrap_or(10);
        let at = self.scrolls.entry(pane).or_default();
        *at = match dir {
            Dir::Up | Dir::Left => at.saturating_add(by),
            Dir::Down | Dir::Right => at.saturating_sub(by),
        };
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let state = self.client.state();
        let in_force = self.in_force();
        let narrowed = (!in_force.is_empty()).then(|| crate::filter::narrow(&state.herd, &in_force));
        let mut rows = sidebar::rows(
            narrowed.as_ref().unwrap_or(&state.herd),
            self.prefs.list,
            self.hub_row(),
            &self.prefs.hosts,
            super::unix_now(),
            &self.sections,
        );
        self.ended_rows(&mut rows, &state.herd, &in_force);
        if !state.caps().manage || !state.role.writes() {
            rows.iter_mut().for_each(Row::makes_nothing);
        }
        rows
    }

    fn move_pick(&mut self, dir: Dir) {
        self.moving = None;
        let rows = self.rows();
        let step = |from: usize, by: i32| -> usize {
            let mut at = from as i32;
            for _ in 0..rows.len() {
                at = (at + by).rem_euclid(rows.len() as i32);
                if rows[at as usize].selectable() {
                    break;
                }
            }
            at as usize
        };
        self.pick = match dir {
            Dir::Up | Dir::Left => step(self.pick, -1),
            Dir::Down | Dir::Right => step(self.pick, 1),
        };
    }

    /// Panes from two hosts side by side is what a herdr at one desk structurally cannot do: it
    /// attaches to exactly one server (ADR 0002).
    fn pin(&mut self) {
        let rows = self.rows();
        let Some(pane) = rows.get(self.pick).and_then(|r| r.pane()).map(str::to_string) else {
            return;
        };
        let mut pinned = match self.pinned.is_empty() {
            true => self.mosaic(),
            false => self.pinned.clone(),
        };
        if !pinned.contains(&pane) {
            pinned.push(pane.clone());
        }
        if pinned.len() > super::MOSAIC_MOST {
            self.note(format!("a mosaic holds {} panes at most", super::MOSAIC_MOST));
            return;
        }
        self.pinned = pinned;
        self.zoomed = false;
        self.focus(pane);
        self.keep_mosaic();
        self.note(format!("{} panes side by side", self.pinned.len()));
    }

    fn open_pick(&mut self) {
        let rows = self.rows();
        if matches!(rows.get(self.pick), Some(Row::Pair(_))) {
            self.router.leave();
            self.open_pairing();
            return;
        }
        if let Some(hit) = rows.get(self.pick).and_then(|r| r.hit()) {
            self.hit(hit);
            return;
        }
        if let Some(pane) = rows.get(self.pick).and_then(|r| r.pane()).map(str::to_string) {
            self.focus(pane);
            self.router.leave();
            self.screen = Screen::Panes;
        }
    }
}
