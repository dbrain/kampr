//! The top row: which machine the operator is typing into, and everything this client has to say.
//! It is spent already, so nothing said here covers a pane.

use super::chrome::{Layout, label};
use super::{App, Screen, View};
use crate::sidebar;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};

const ADD: &str = " + ";
const DRAWER: &str = " ≡ ";
const TAB_MOST: usize = 24;
const NAME_LEAST: u16 = 8;

fn cols(text: &str) -> u16 {
    Span::raw(text).width() as u16
}

impl App {
    pub(super) fn draw_strip(&self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let t = self.options.theme;
        let bar = Style::default().bg(t.bar);
        let mut spans = Vec::new();
        let mut x = area.x;
        if layout.sidebar.width == 0 || self.drawer() {
            let width = cols(DRAWER);
            layout.drawer = Some(Rect { x, width, ..area });
            x = x.saturating_add(width);
            spans.push(Span::styled(
                DRAWER,
                bar.fg(t.accent).add_modifier(Modifier::BOLD),
            ));
        }
        // One tab is the workspace, and the sidebar already says that.
        let tabs = Some(self.tabs())
            .filter(|tabs| tabs.len() > 1)
            .unwrap_or_default();
        let here = self
            .focus
            .as_ref()
            .and_then(|f| self.client.state().herd.pane(f).and_then(|p| p.tab_id.clone()));
        for (id, name) in tabs {
            let on = Some(id.as_str()) == here.as_deref();
            let text = format!(" {} ", sidebar::elide(&name, TAB_MOST));
            let width = cols(&text);
            layout.tabs.push((
                id,
                Rect {
                    x,
                    y: area.y,
                    width,
                    height: 1,
                },
            ));
            x = x.saturating_add(width);
            spans.push(Span::styled(
                text,
                match on {
                    true => Style::default()
                        .fg(t.on_accent)
                        .bg(t.accent)
                        .add_modifier(Modifier::BOLD),
                    false => bar.fg(t.dim),
                },
            ));
        }
        let mut right = area.right();
        // A write affordance a read-only device cannot use is absent, not disabled.
        let adds = self.manages();
        if adds {
            right = right.saturating_sub(cols(ADD)).max(area.x);
            layout.add = Some(Rect {
                x: right,
                y: area.y,
                width: area.right() - right,
                height: 1,
            });
        }
        let swap = self.swap(layout.narrow);
        let swap_to = right;
        if let Some(swap) = &swap {
            right = right.saturating_sub(cols(swap)).max(area.x);
            layout.swap = Some(Rect {
                x: right,
                width: swap_to - right,
                ..area
            });
        }
        let said = self.standing(layout);
        let said_at = right.saturating_sub(said.width() as u16).max(area.x);
        let place = self.place(said_at.saturating_sub(x));
        x += place.iter().map(Span::width).sum::<usize>() as u16;
        spans.extend(place);
        for (node, port) in self.serving() {
            let text = format!(" :{port}");
            let width = cols(&text);
            if x + width >= said_at {
                break;
            }
            layout.ports.push((node, port, Rect { x, width, ..area }));
            x += width;
            spans.push(Span::styled(text, bar.fg(t.accent)));
        }
        Paragraph::new(Line::from(spans))
            .style(bar)
            .render(area, frame.buffer_mut());
        for (line, from, to) in [
            (said, said_at, right),
            (
                Line::from(Span::styled(swap.unwrap_or_default(), bar.fg(t.accent))),
                right,
                swap_to,
            ),
            (
                Line::from(Span::styled(ADD, bar.fg(t.accent).add_modifier(Modifier::BOLD))),
                swap_to,
                area.right(),
            ),
        ] {
            if to > from && line.width() > 0 {
                Paragraph::new(line).style(bar).render(
                    Rect {
                        x: from,
                        width: to - from,
                        ..area
                    },
                    frame.buffer_mut(),
                );
            }
        }
    }

    fn serving(&self) -> Vec<(String, u16)> {
        let state = self.client.state();
        let pane = self.focus.as_deref().and_then(|pane| state.herd.pane(pane));
        pane.into_iter()
            .flat_map(|p| p.ports.iter().flatten().map(|port| (p.node_id.clone(), *port)))
            .collect()
    }

    /// The other view of the pane on screen, where it has two.
    fn swap(&self, narrow: bool) -> Option<String> {
        let pane = self.focus.as_deref()?;
        if self.screen != Screen::Panes || self.drawer() || !self.has_terminal(pane) || !self.converses(pane)
        {
            return None;
        }
        let (mark, name) = match self.view(pane) {
            View::Terminal => ("▤", "conversation"),
            View::Conversation => ("›_", "terminal"),
        };
        Some(match narrow {
            true => format!(" {mark} "),
            false => match self.router.keys.swapping() {
                Some(keys) => format!(" {mark} {name} {keys} "),
                None => format!(" {mark} {name} "),
            },
        })
    }

    /// The pane, its machine and its directory, giving up the directory and then the machine where
    /// there is no room: the name, with whatever OSC 7501 says of it, is the half worth keeping.
    fn place(&self, room: u16) -> Vec<Span<'static>> {
        let t = self.options.theme;
        let mute = Style::default().fg(t.mute).bg(t.bar);
        let board = match self.screen {
            Screen::Panes => None,
            Screen::Herd => Some(" the herd"),
            Screen::Fleet => Some(" fleet runs"),
        };
        if let Some(board) = board {
            return vec![
                Span::styled(board, mute.fg(t.accent).add_modifier(Modifier::BOLD)),
                Span::styled(
                    match self.screen == Screen::Fleet && self.manages() {
                        true => " · enter opens or runs · n run · x stop, forget · s keep · esc back",
                        false => " · ↑↓ enter opens · esc back",
                    },
                    mute,
                ),
            ];
        }
        let state = self.client.state();
        let Some(entry) = self.focus.as_ref().and_then(|pane| state.herd.pane(pane)) else {
            let ended = self.focus.as_ref().and_then(|pane| self.archived.get(pane));
            return ended
                .map(|title| vec![Span::styled(format!(" {title} · ended, read-only"), mute)])
                .unwrap_or_default();
        };
        let glyph = format!(" {} ", sidebar::glyph(entry.agent_status));
        let name = label(entry);
        let node = state
            .herd
            .node(&entry.node_id)
            .map(|n| format!(" · {}", n.name))
            .unwrap_or_default();
        let cwd = entry
            .cwd
            .as_deref()
            .map(|cwd| format!(" · {}", kampr_core::naming::home_relative(cwd)))
            .unwrap_or_default();
        let left = room.saturating_sub(cols(&glyph) + 1);
        if left < NAME_LEAST {
            return Vec::new();
        }
        let rest = [format!("{node}{cwd}"), node, String::new()]
            .into_iter()
            .find(|rest| cols(&name) + cols(rest) <= left)
            .unwrap_or_default();
        vec![
            Span::styled(glyph, mute.fg(t.status(entry.agent_status))),
            Span::styled(sidebar::elide(&name, left as usize), mute.fg(t.text)),
            Span::styled(rest, mute),
        ]
    }

    /// What has just happened, then every departure from steady state. Something passing never
    /// replaces what is standing: "sent" must not be why the operator stops seeing `disconnected`.
    fn standing(&self, layout: &Layout) -> Line<'static> {
        let t = self.options.theme;
        let mute = Style::default().fg(t.dim).bg(t.bar);
        let alarm = Style::default()
            .fg(t.blocked)
            .bg(t.bar)
            .add_modifier(Modifier::BOLD);
        let fresh = Style::default().fg(t.accent_hi).bg(t.bar);
        let mut parts: Vec<(String, Style)> = Vec::new();
        // Reads the state for itself, which the guard below would hold it out of.
        let offer = self.away_offer();
        let state = self.client.state();
        if !state.connected {
            parts.push(("disconnected".into(), alarm));
        }
        if !state.role.writes() {
            parts.push(("readonly".into(), alarm));
        }
        if let Some(pane) = &self.focus {
            if let Some(watchers) = state.herd.pane(pane).and_then(|e| e.watchers).filter(|w| *w > 1) {
                parts.push((format!("{watchers} watching"), mute));
            }
            if let Some(held) = state.pane(pane) {
                let (wide, _) = held.geometry();
                let pan = self.pans.get(pane).copied().unwrap_or_default();
                // Never derive the window from the rect: the border it does or does not have is
                // the difference, and the placement is the only thing that knows (#68, #84, #230).
                let shown = layout
                    .pane(pane)
                    .and_then(|placed| placed.placement)
                    .map(|placement| placement.grid.width)
                    .unwrap_or(wide);
                if shown < wide {
                    parts.push((
                        format!(
                            "\u{21f1} {}\u{2013}{}/{wide}",
                            pan.col + 1,
                            (pan.col + shown).min(wide)
                        ),
                        mute,
                    ));
                }
                match self.scrolls.get(pane).copied().unwrap_or_default() {
                    0 => {}
                    up => parts.push((format!("\u{2191} {up} back"), mute)),
                }
            }
            if let Some(footer) = self.mouse.footer(pane) {
                parts.push((footer, mute));
            }
        }
        if let Some(super::Offered { url, .. }) = &self.offered {
            let opens = self
                .router
                .keys
                .hint(" \u{b7} {open-link} opens it")
                .unwrap_or_default();
            parts.push((format!("link {url}{opens}"), fresh));
        }
        let managed = self.manage.notice().filter(|_| !self.manage.active());
        // A refusal reaches both the panel and the note, and the panel's names the op.
        if !self.note.is_empty()
            && self.noted.elapsed() < super::NOTE_LIFETIME
            && !managed.as_ref().is_some_and(|m| m.contains(&self.note))
        {
            parts.push((self.note.clone(), fresh));
        }
        if let Some(managed) = managed {
            parts.push((managed, fresh));
        }
        if let Some(offer) = offer {
            parts.push((offer, fresh));
        }
        let mut spans = Vec::new();
        for (i, (text, style)) in parts.into_iter().enumerate() {
            spans.push(Span::styled(if i == 0 { " " } else { " \u{b7} " }, mute));
            spans.push(Span::styled(text, style));
        }
        if !spans.is_empty() {
            spans.push(Span::styled(" ", mute));
        }
        Line::from(spans)
    }
}
