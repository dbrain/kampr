use super::App;
use crate::convo::{Held, Part, Sheet, SheetDo, SheetKind, SheetTook};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{ConvoUpdate, Event};
use kampr_core::conversation::InputAbility;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::sync::atomic::{AtomicU64, Ordering};

static MINTED: AtomicU64 = AtomicU64::new(0);

pub(super) fn mint() -> String {
    let n = MINTED.fetch_add(1, Ordering::Relaxed);
    format!("tui-{}-{n}", super::unix_now())
}

impl App {
    fn held(&self, pane: &str) -> Held {
        self.declared.get(pane).cloned().unwrap_or_default()
    }

    pub(super) fn absorb_declared(&mut self, event: &Event) {
        self.declared.absorb(event);
        if let Event::ConvoUpdate {
            update: ConvoUpdate::Acted { action, ok, text },
            ..
        } = event
        {
            let said = text.clone().unwrap_or_else(|| match ok {
                true => format!("{action} · done"),
                false => format!("{action} · refused"),
            });
            if let Some(sheet) = self.sheet.as_mut() {
                sheet.acted(said.clone());
            }
            self.note(said);
        }
        // A follow lives as long as one opening of the conversation.
        if let Event::ConvoUpdate {
            pane,
            update: ConvoUpdate::Abilities(_),
        } = event
            && let Some(task) = self.reading_output(pane)
        {
            self.client.convo_follow(pane, &task, 0);
        }
        if let Event::ConvoUpdate {
            pane,
            update: ConvoUpdate::Said { sub, id, ok, text },
        } = event
        {
            let why = text.as_deref().unwrap_or("refused");
            self.said(pane, sub, id, (!ok).then_some(why));
        }
        if let Event::ConvoUpdate {
            pane,
            update: ConvoUpdate::Input { id, state, text },
        } = event
        {
            self.input_stands(pane, id, state, text.as_deref());
        }
    }

    fn reading_output(&self, pane: &str) -> Option<String> {
        let sheet = self.sheet.as_ref().filter(|s| s.pane == pane)?;
        sheet.reading().map(str::to_string)
    }

    pub(super) fn refuses_follow(&mut self, failure: &kampr_client::Failure) -> bool {
        let Some(pane) = failure.pane.as_deref() else {
            return false;
        };
        self.reading_output(pane)
            .is_some_and(|task| self.declared.refuse_follow(pane, &task, &failure.code))
    }

    /// A taken-back message's words come to the box only once the source says it has let it go, so
    /// they are never both sent and waiting to be sent again.
    fn input_stands(&mut self, pane: &str, id: &str, state: &str, why: Option<&str>) {
        if state == "queued" {
            return;
        }
        if self.declared.entered(id) {
            if let Some(why) = why.filter(|_| state == "refused") {
                self.note(why);
            }
            return;
        }
        let Some(words) = self.declared.settled(pane, id) else {
            return;
        };
        match state {
            "withdrawn" | "refused" => self.composer.take(pane, &words),
            _ => {}
        }
        if let Some(why) = why {
            self.note(why);
        }
    }

    /// The keys the declared vocabulary answers in a conversation view, each only where the source
    /// declared what it drives (docs/27 § Keys).
    pub(super) fn declared_key(&mut self, pane: &str, key: KeyEvent) -> bool {
        let held = self.held(pane);
        let writes = self.writes();
        let own = self.worker(pane).is_none();
        if key.modifiers == KeyModifiers::ALT
            && let KeyCode::Char(c) = key.code
        {
            match c {
                'k' if writes && held.stops() => {
                    self.client.convo_steer(pane, "interrupt", None);
                    self.note("stop sent");
                    return true;
                }
                'n' if own && writes && held.running() && held.can(InputAbility::SendNow) => {
                    let text = self.composer.text(pane).trim().to_string();
                    if !text.is_empty()
                        && let Some(pieces) = self.carried(pane, &text)
                    {
                        let whole: String = pieces.iter().map(Part::text).collect();
                        self.composer.replace(pane, "");
                        self.say(pane, &text, &whole, Some("now"));
                    }
                    return true;
                }
                'u' if own && writes && held.can(InputAbility::Unqueue) => {
                    match self.declared.newest(pane) {
                        Some(id) => {
                            self.client.unqueue(pane, &id);
                        }
                        None => self.note("nothing of yours is queued"),
                    }
                    return true;
                }
                's' if held.has_session() => {
                    self.sheet = Some(Sheet::new(pane, SheetKind::Session));
                    return true;
                }
                't' if !held.tasks.is_empty() => {
                    self.sheet = Some(Sheet::new(pane, SheetKind::Tasks));
                    return true;
                }
                _ => {}
            }
        }
        if own
            && key.code == KeyCode::Tab
            && key.modifiers.is_empty()
            && let Some(done) = held.complete(self.composer.text(pane))
        {
            self.composer.replace(pane, &done);
            return true;
        }
        false
    }

    pub(super) fn attaches(&self, pane: &str) -> bool {
        self.held(pane).attaches()
    }

    /// A reply to a source that works a queue: one `input` with its own id, queued behind a running
    /// turn where the source takes that. `false` leaves the reply to the terminal's path.
    pub(super) fn say_queued(&mut self, pane: &str, text: &str, whole: &str) -> bool {
        let held = self.held(pane);
        if !held.queues() {
            return false;
        }
        let when = (held.running() && held.can(InputAbility::QueueNext)).then_some("next");
        self.say(pane, text, whole, when);
        true
    }

    /// The Enter of a reply typed into a terminal, under the message's own id, which its node answers
    /// with what the box did. A pane with no terminal reads an id as a whole message's.
    pub(super) fn enter(&mut self, pane: &str) -> bool {
        if !self.has_terminal(pane) {
            return self.client.input(pane, "\r");
        }
        let id = mint();
        let sent = self.client.say(pane, "\r", &id, None);
        self.declared.enter(id);
        sent
    }

    /// `whole` goes; `text`, with each picture as its label, is what a message taken back becomes.
    fn say(&mut self, pane: &str, text: &str, whole: &str, when: Option<&str>) {
        let id = mint();
        if !self.client.say(pane, whole, &id, when) {
            self.composer.take(pane, text);
            self.note("not delivered — the socket is down");
            return;
        }
        self.declared.sent(pane, id, text.to_string());
        self.note(match when {
            Some("next") => "queued",
            Some(_) => "sent now",
            None => "sent",
        });
    }

    pub(super) fn suggest(&mut self, pane: &str) {
        if !self.writes() {
            return;
        }
        if let Some((kind, query)) = self.held(pane).asking(self.composer.text(pane)) {
            self.client.convo_suggest(pane, kind, &query);
        }
    }

    pub(super) fn sheet_key(&mut self, key: KeyEvent) {
        let Some(sheet) = self.sheet.as_mut() else { return };
        let pane = sheet.pane.clone();
        let held = self.declared.get(&pane).cloned().unwrap_or_default();
        match sheet.key(key, &held) {
            SheetTook::Stay => {}
            SheetTook::Close => self.sheet = None,
            SheetTook::Do(act) => self.sheet_do(&pane, act),
        }
    }

    fn sheet_do(&mut self, pane: &str, act: SheetDo) {
        if !self.writes() && !matches!(act, SheetDo::Follow(_) | SheetDo::Sub { .. }) {
            self.note("this device is read-only");
            return;
        }
        let sent = match act {
            SheetDo::Set { control, value } => self.client.convo_set(pane, &control, value),
            SheetDo::Act { action, args } => self.client.convo_act(pane, &action, args),
            SheetDo::Steer { steer, text } => self.client.convo_steer(pane, &steer, text.as_deref()),
            SheetDo::Follow(id) => self.client.convo_follow(pane, &id, 0),
            SheetDo::Sub { id, head } => {
                self.sheet = None;
                self.convo
                    .open_launched(pane, &crate::convo::Launch { id: id.clone(), head });
                self.teardown();
                self.client.convo_sub(pane, &id, None)
            }
        };
        if !sent {
            self.note("not delivered — the socket is down");
        }
    }

    pub(super) fn draw_sheet(&self, area: Rect, buf: &mut Buffer) {
        let Some(sheet) = self.sheet.as_ref() else { return };
        let held = self.held(&sheet.pane);
        sheet.render(&held, area, buf, &self.options.theme);
    }
}
