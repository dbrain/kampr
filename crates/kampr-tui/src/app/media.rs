//! What a conversation carries besides words: its pictures one at a time over the whole pane, its
//! recordings played here, and anything else saved.

use super::App;
use crate::convo::clip;
use crate::image::{Attachment, Protocol};
use crate::sound::{Knob, named};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

pub(super) struct Viewer {
    pane: String,
    shown: Vec<Attachment>,
    at: usize,
}

/// A file asked for by a press, which is acted on once it lands.
pub(super) struct Awaited {
    pane: String,
    id: String,
    save: bool,
}

/// Where the row of the recording being played answers a click.
#[derive(Debug, Clone, Copy)]
pub struct SoundRow {
    pub toggle: Rect,
    pub bar: Rect,
    pub stop: Rect,
}

impl SoundRow {
    pub fn knob(&self, (x, y): (u16, u16)) -> Option<Knob> {
        let on = |rect: Rect| rect.contains((x, y).into());
        match () {
            _ if on(self.toggle) => Some(Knob::Toggle),
            _ if on(self.stop) => Some(Knob::Stop),
            _ if on(self.bar) => {
                let part = u32::from(x - self.bar.x) * 1000 / u32::from(self.bar.width);
                Some(Knob::To(part as u16))
            }
            _ => None,
        }
    }

    pub(super) fn on(self, y: u16) -> Self {
        let put = |rect: Rect| Rect { y, ..rect };
        Self {
            toggle: put(self.toggle),
            bar: put(self.bar),
            stop: put(self.stop),
        }
    }
}

impl App {
    pub(super) fn open_attachment(&mut self, pane: &str, id: &str) {
        let Some(offer) = self.images.offer(pane, id) else {
            self.note("nothing has landed for that attachment");
            return;
        };
        let (ready, too_large) = (offer.ready, offer.too_large);
        let sound = named(offer.mime, offer.name);
        let picture = offer.mime.is_some_and(|m| m.starts_with("image/"));
        match () {
            _ if too_large => self.note("too large to fetch here"),
            _ if !ready && self.images.gone(pane, id) => self.note("that attachment is no longer there"),
            _ if !ready => self.await_file(pane, id, false),
            _ if sound => self.play(pane, id),
            _ if picture && self.images.protocol() != Protocol::None => self.view_picture(pane, id),
            _ => self.save(pane, id),
        }
    }

    pub(super) fn await_file(&mut self, pane: &str, id: &str, save: bool) {
        self.awaited = Some(Awaited {
            pane: pane.to_string(),
            id: id.to_string(),
            save,
        });
        self.settle_media();
        if self.awaited.is_some() {
            self.note("fetching it");
        }
    }

    pub(super) fn settle_media(&mut self) {
        self.images.collect();
        if let Some(why) = self.sounds.poll() {
            self.note(why);
        }
        let landed = self.awaited.as_ref().is_some_and(|a| {
            self.images.gone(&a.pane, &a.id) || self.images.offer(&a.pane, &a.id).is_some_and(|o| o.ready)
        });
        if !landed {
            return;
        }
        let Some(Awaited { pane, id, save }) = self.awaited.take() else {
            return;
        };
        if self
            .images
            .offer(&pane, &id)
            .is_some_and(|o| !o.ready && !o.too_large)
        {
            // Asked again, the node may have it: a path is not a record that was rewritten.
            self.images.forget(&pane, &id);
            self.note("the node could not read that file");
            return;
        }
        match save {
            true => self.save(&pane, &id),
            false => self.open_attachment(&pane, &id),
        }
    }

    fn play(&mut self, pane: &str, id: &str) {
        let name = self
            .images
            .offer(pane, id)
            .and_then(|o| o.name.map(str::to_string));
        let name = name.unwrap_or_else(|| "a recording".to_string());
        let Some(bytes) = self.images.bytes(pane, id) else {
            return;
        };
        match self.sounds.play(&name, bytes) {
            Ok(()) => self.note(format!("playing {name}")),
            Err(why) => {
                self.save(pane, id);
                let saved = std::mem::take(&mut self.note);
                self.note(format!("{saved} · {why}"));
            }
        }
    }

    pub(super) fn turn(&mut self, knob: Knob) {
        if self.sounds.playing().is_none() {
            self.note("nothing is playing");
        } else if !self.sounds.turn(knob) {
            self.note("this player cannot do that");
        }
    }

    pub(super) fn sound_line(&self, at: Rect) -> Option<(Line<'static>, SoundRow)> {
        let playing = self.sounds.playing()?;
        let t = self.options.theme;
        let clock = |d: std::time::Duration| format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60);
        let time = match playing.length() {
            Some(length) => format!(" {} / {} ", clock(playing.at()), clock(length)),
            None => format!(" {} ", clock(playing.at())),
        };
        let toggle = if playing.paused() { " ▶ " } else { " ⏸ " };
        let width = at.width as usize;
        let name = clip(&playing.name, (width / 3).max(8));
        let used = 3 + Span::raw(&name).width() + time.len() + 3;
        let bar = match playing.length().is_some() {
            true => width.saturating_sub(used + 1),
            false => 0,
        };
        let done = playing.length().map_or(0, |length| {
            let part = playing.at().as_secs_f64() / length.as_secs_f64().max(0.001);
            (part * bar as f64) as usize
        });
        let ink = |color| Style::default().fg(color);
        let row = |x: usize, width: usize| {
            Rect {
                x: at.x + x.min(at.width as usize) as u16,
                y: at.y,
                width: width as u16,
                height: 1,
            }
            .intersection(at)
        };
        let from = used - 3;
        let spots = SoundRow {
            toggle: row(0, 3),
            bar: match playing.seeks() {
                true => row(from, bar),
                false => Rect::default(),
            },
            stop: row(from + bar, 3),
        };
        let line = Line::from(vec![
            Span::styled(toggle, ink(t.accent).add_modifier(Modifier::BOLD)),
            Span::styled(name, ink(t.text)),
            Span::styled(time, ink(t.dim)),
            Span::styled("━".repeat(done.min(bar)), ink(t.accent)),
            Span::styled("─".repeat(bar.saturating_sub(done)), ink(t.line)),
            Span::styled(" ✕ ", ink(t.mute)),
        ]);
        Some((line, spots))
    }

    pub(super) fn open_pictures(&mut self) {
        let Some(pane) = self.conversing() else {
            self.note("open the conversation first");
            return;
        };
        let shown = self.convo.pictures(&pane);
        if shown.is_empty() {
            self.note("no pictures in this conversation");
            return;
        }
        self.teardown();
        let at = shown.len() - 1;
        self.viewer = Some(Viewer { pane, shown, at });
    }

    fn view_picture(&mut self, pane: &str, id: &str) {
        let mut shown = self.convo.pictures(pane);
        let at = shown.iter().position(|att| att.id == id).unwrap_or_else(|| {
            let offer = self.images.offer(pane, id);
            shown.push(Attachment {
                id: id.to_string(),
                kind: "image".into(),
                name: offer.and_then(|o| o.name.map(str::to_string)),
                ..Attachment::default()
            });
            shown.len() - 1
        });
        self.teardown();
        self.viewer = Some(Viewer {
            pane: pane.to_string(),
            shown,
            at,
        });
    }

    pub(super) fn viewer_key(&mut self, key: KeyEvent) {
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        let last = viewer.shown.len() - 1;
        let was = viewer.at;
        match key.code {
            KeyCode::Left | KeyCode::Up | KeyCode::Char('h' | 'k') => viewer.at = was.saturating_sub(1),
            KeyCode::Right | KeyCode::Down | KeyCode::Char('l' | 'j' | ' ') => {
                viewer.at = (was + 1).min(last)
            }
            KeyCode::Home | KeyCode::Char('g') => viewer.at = 0,
            KeyCode::End | KeyCode::Char('G') => viewer.at = last,
            KeyCode::Char('s') => {
                let (pane, id) = (viewer.pane.clone(), viewer.shown[was].id.clone());
                self.save(&pane, &id);
                return;
            }
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                self.teardown();
                self.viewer = None;
                return;
            }
            _ => return,
        }
        if viewer.at != was {
            self.teardown();
        }
    }

    pub(super) fn draw_viewer(&mut self, frame: &mut Frame, area: Rect) {
        let t = self.options.theme;
        let Some(viewer) = self.viewer.as_ref() else {
            return;
        };
        let (pane, att) = (viewer.pane.clone(), viewer.shown[viewer.at].clone());
        let place = format!("{} of {}", viewer.at + 1, viewer.shown.len());
        self.images.request(&pane, &att);
        self.images.collect();
        Clear.render(area, frame.buffer_mut());
        if area.height < 3 {
            return;
        }
        let row = |y: u16| Rect { y, height: 1, ..area };
        let name = att.name.clone().unwrap_or_else(|| "picture".into());
        let head = Line::from(vec![
            Span::styled(
                format!(" {} ", clip(&name, (area.width as usize).saturating_sub(16))),
                Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {place}"), Style::default().fg(t.mute)),
        ]);
        head.render(row(area.y), frame.buffer_mut());
        let room = Rect {
            y: area.y + 1,
            height: area.height - 2,
            ..area
        };
        let drawn = self.images.draw(frame.buffer_mut(), room, &pane, &att.id);
        if !drawn {
            let offer = self.images.offer(&pane, &att.id);
            let ready = offer.as_ref().is_some_and(|o| o.ready);
            let says = match offer {
                Some(o) if o.too_large => "it is too large to fetch",
                _ if ready && self.images.protocol() == Protocol::None => {
                    "this terminal draws no pictures · s saves it"
                }
                _ if ready => "it could not be drawn · s saves it",
                _ if self.images.gone(&pane, &att.id) => "it is no longer there",
                _ => "fetching it",
            };
            let says = Line::styled(format!(" {says}"), Style::default().fg(t.mute));
            says.render(row(area.y + area.height / 2), frame.buffer_mut());
        }
        let keys = Line::styled(
            " ←/→ the others · s save · esc close",
            Style::default().fg(t.mute),
        );
        keys.render(row(area.bottom() - 1), frame.buffer_mut());
    }
}
