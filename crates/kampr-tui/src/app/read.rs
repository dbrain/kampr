//! Reading a conversation with the keyboard and the mouse: a place in the transcript, what is on it
//! opened, folded and copied. Copy mode's keys, on the surface that has no cells to walk.

use super::{App, View};
use crate::convo::{Go, Pressed, Spot, resolve};
use crate::files::{Ask, place_in};
use crate::image::{Protocol, image_mime};
use crate::keymap::Mode;
use crate::sound::{Knob, named};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{ConvoUpdate, Event};

const SEEK: i32 = 5;

impl App {
    pub(super) fn conversing(&self) -> Option<String> {
        self.focus
            .clone()
            .filter(|pane| self.view(pane) == View::Conversation)
    }

    fn reading(&self) -> Option<String> {
        self.conversing().filter(|_| self.router.mode() == Mode::Copy)
    }

    /// The reader's place comes and goes with the mode, however it was entered and left.
    pub(super) fn reading_follows(&mut self, before: Mode) {
        let Some(pane) = self.conversing() else { return };
        match (before == Mode::Copy, self.router.mode()) {
            (false, Mode::Copy) => self.convo.start_reading(&pane),
            (true, Mode::Copy) => {}
            (true, _) => self.convo.stop_reading(&pane),
            _ => {}
        }
    }

    pub(super) fn start_reading(&mut self) {
        let before = self.router.mode();
        self.router.enter(Mode::Copy);
        self.reading_follows(before);
    }

    pub(super) fn reading_footer(&self) -> Option<String> {
        self.reading()?;
        let sound = match self.sounds.playing() {
            Some(_) => "p pause · < > seek · x stop · ",
            None => "",
        };
        Some(format!(
            "READ  j/k move · enter open · y/Y copy it/all · q done · {sound}z fold · w wrap · h/l sideways · i pictures · s save · / search"
        ))
    }

    /// Every key but the ones that leave the mode, which the router has.
    pub(super) fn reading_key(&mut self, key: KeyEvent) -> bool {
        let Some(pane) = self.reading() else {
            return false;
        };
        let half = (self.layout.pane(&pane).map_or(10, |p| p.inner.height) / 2).max(1) as isize;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && !matches!(key.code, KeyCode::Char('d' | 'u')) {
            return false;
        }
        let go = match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return false,
            KeyCode::Char('d') if ctrl => Go::Rows(half),
            KeyCode::Char('u') if ctrl => Go::Rows(-half),
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => Go::Next,
            KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => Go::Back,
            KeyCode::PageDown => Go::Rows(2 * half),
            KeyCode::PageUp => Go::Rows(-2 * half),
            KeyCode::Char('g') | KeyCode::Home => Go::Top,
            KeyCode::Char('G') | KeyCode::End => Go::Bottom,
            code => {
                self.reading_verb(&pane, code);
                return true;
            }
        };
        if go != Go::Next
            && go != Go::Bottom
            && self.convo.at_top(&pane)
            && let Some(more) = self.convo.load_more(&pane)
        {
            self.load(&pane, more);
        }
        self.convo.go(&pane, go);
        self.teardown();
        true
    }

    fn reading_verb(&mut self, pane: &str, code: KeyCode) {
        let at = self.convo.pointed(pane);
        match code {
            KeyCode::Enter | KeyCode::Char(' ' | 'o') => {
                if let Some(spot) = at {
                    self.touch(pane, &spot);
                }
            }
            KeyCode::Char('y') => match at.and_then(|spot| self.convo.source(pane, &spot)) {
                Some(text) => self.take(&text),
                None => self.note("nothing there to copy"),
            },
            KeyCode::Char('Y') => self.copy_exchange(),
            KeyCode::Char('s') => match at {
                Some(Spot::Attachment(id)) => self.save(pane, &id),
                Some(Spot::Path(path)) => self.fetch_path(pane, &path, true),
                _ => self.note("s saves an attachment or a file"),
            },
            KeyCode::Char('z') => self.fold_all(),
            KeyCode::Char('w') => self.toggle_wrap(),
            KeyCode::Char('h') | KeyCode::Left => self.sideways(false),
            KeyCode::Char('l') | KeyCode::Right => self.sideways(true),
            KeyCode::Char('i') => self.open_pictures(),
            KeyCode::Char('/' | '?') => {
                self.router.leave();
                self.reading_follows(Mode::Copy);
                self.search.open();
            }
            KeyCode::Char('p') => self.turn(Knob::Toggle),
            KeyCode::Char('x') => self.turn(Knob::Stop),
            KeyCode::Char('<' | ',') => self.turn(Knob::By(-SEEK)),
            KeyCode::Char('>' | '.') => self.turn(Knob::By(SEEK)),
            _ => {}
        }
    }

    fn sideways(&mut self, right: bool) {
        if !self.convo.sideways(right) {
            self.note("long lines are wrapped · w keeps each on one row");
        }
    }

    pub(super) fn toggle_wrap(&mut self) {
        let wraps = self.convo.toggle_wrap();
        self.note(match wraps {
            true => "long lines wrap",
            false => "a row a line · h/l move sideways while reading",
        });
    }

    pub(super) fn fold_all(&mut self) {
        match self.conversing() {
            Some(pane) => {
                self.convo.fold_all(&pane);
                self.teardown();
            }
            None => self.note("open the conversation first"),
        }
    }

    pub(super) fn copy_exchange(&mut self) {
        let said = self.conversing().and_then(|pane| self.convo.exchange(&pane));
        match said {
            Some(text) => self.take(&text),
            None => self.note("nothing said here to copy"),
        }
    }

    pub(super) fn copy_reply(&mut self) {
        let said = self.conversing().and_then(|pane| self.convo.last_message(&pane));
        match said {
            Some(text) => self.take(&text),
            None => self.note("no reply here to copy"),
        }
    }

    fn take(&mut self, text: &str) {
        self.clip(text);
        self.note(match text.lines().count() {
            0 | 1 => format!("copied {} characters", text.chars().count()),
            lines => format!("copied {lines} lines"),
        });
    }

    /// A press on something in the transcript, by a key or a click.
    pub(super) fn touch(&mut self, pane: &str, spot: &Spot) {
        match self.convo.press(pane, spot) {
            Pressed::Nothing => {}
            Pressed::Moved => {
                self.ask_rest(pane);
                self.teardown();
            }
            Pressed::Think { id, open } => {
                let sub = self.convo.reading(pane).map(str::to_string);
                if !self.client.convo_think(pane, sub.as_deref(), &id, open) {
                    self.note("not delivered — the socket is down");
                }
            }
            Pressed::Copy(text) => self.take(&text),
            Pressed::Url(url) => {
                let node = self.machine_of(pane);
                self.open_link(&url, node.as_deref());
            }
            Pressed::Path(path) => self.fetch_path(pane, &path, false),
            Pressed::Launch(launch) => {
                self.leave_thinking(pane);
                self.convo.open_launched(pane, &launch);
                self.client.convo_sub(pane, &launch.id, None);
                self.teardown();
                self.note(format!("{} · esc to come back", launch.head));
            }
            Pressed::Attachment(id) => self.open_attachment(pane, &id),
        }
    }

    /// A file a transcript named, on the machine its pane is on. The one place a path is opened: a
    /// sound and a picture this terminal can show are fetched, and anything else is read as a file.
    fn fetch_path(&mut self, pane: &str, said: &str, save: bool) {
        let at = {
            let state = self.client.state();
            state
                .herd
                .pane(pane)
                .map(|entry| (entry.node_id.clone(), entry.cwd.clone()))
        };
        let Some((node, cwd)) = at else { return };
        let (path, line) = place_in(said);
        let shown = image_mime(&path).is_some() && self.images.protocol() != Protocol::None;
        if !save && !shown && !named(None, Some(&path)) {
            let before = self.router.mode();
            if before == Mode::Copy {
                self.router.leave();
                self.reading_follows(before);
            }
            let near = cwd.unwrap_or_else(|| "~".into());
            self.browse(&node, Ask::Look { path, near, line });
            return;
        }
        let path = resolve(&path, cwd.as_deref());
        let role = self.client.state().role;
        match self.images.request_file(pane, &path, role) {
            Some(id) => self.await_file(pane, &id, save),
            None => self.note("this device is read-only"),
        }
    }

    /// The next part of each cut block the reader has opened.
    pub(super) fn ask_rest(&mut self, pane: &str) {
        for rest in self.convo.rest(pane) {
            self.client
                .convo_whole(pane, rest.sub.as_deref(), &rest.turn, rest.block, rest.at);
        }
    }

    pub(super) fn rest_follows(&mut self, event: &Event) {
        let pane = match event {
            Event::ConvoUpdate {
                pane,
                update: ConvoUpdate::Abilities(_),
            } => {
                self.convo.ask_again(pane);
                pane
            }
            Event::ConvoUpdate {
                pane,
                update: ConvoUpdate::Piece(_),
            }
            | Event::ConvoTurn { pane, .. } => pane,
            Event::Convo(page) => &page.pane,
            _ => return,
        };
        self.ask_rest(pane);
    }

    /// The node forgets which thoughts are open with each opening of their conversation.
    pub(super) fn ask_thoughts_again(&mut self, event: &Event) {
        let (pane, sub) = match event {
            Event::ConvoUpdate {
                pane,
                update: ConvoUpdate::Abilities(_),
            } => (pane, None),
            Event::Convo(page) if page.fresh && page.sub.is_some() => (&page.pane, page.sub.as_deref()),
            _ => return,
        };
        for (sub, id) in self.convo.standing_thoughts(pane, sub) {
            self.client.convo_think(pane, sub.as_deref(), &id, true);
        }
    }

    pub(super) fn leave_thinking(&mut self, pane: &str) {
        if let Some((sub, id)) = self.convo.left_thinking(pane) {
            self.client.convo_think(pane, sub.as_deref(), &id, false);
        }
    }

    pub(super) fn open_usage(&mut self) {
        let Some(pane) = self.conversing() else {
            self.note("open the conversation first");
            return;
        };
        match self
            .declared
            .get(&pane)
            .is_some_and(|held| !held.usage().is_empty())
        {
            true => self.sheet = Some(crate::convo::Sheet::new(&pane, crate::convo::SheetKind::Usage)),
            false => self.note("this source says nothing of its usage"),
        }
    }
}
