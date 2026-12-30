//! A pane's title, which is its only header, and the lines between panes. The focused one's carries
//! the controls and everything this client has to say, so nothing said here covers a pane.

use super::chrome::{Layout, label};
use super::{App, Screen, View};
use crate::sidebar;
use kampr_core::provider::AgentStatus;
use ratatui::Frame;
use ratatui::buffer::Buffer;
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

/// One box's title as the last frame laid it out.
pub(super) struct Title {
    pub pane: String,
    pub row: Rect,
    pub rect: Rect,
    /// The panes this one stands in front of, on a screen with no room to tile them.
    pub beside: Vec<String>,
}

/// A title too short for the other view's name beside the pane's own.
const SHORT: u16 = 70;

type Parts = Vec<(String, Style)>;

fn said(parts: Parts, between: Style) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, (text, style)) in parts.into_iter().enumerate() {
        spans.push(Span::styled(if i == 0 { " " } else { " \u{b7} " }, between));
        spans.push(Span::styled(text, style));
    }
    if !spans.is_empty() {
        spans.push(Span::styled(" ", between));
    }
    Line::from(spans)
}

impl App {
    /// Answers what had no room on the focused title and is over in a moment.
    pub(super) fn draw_titles(
        &self,
        frame: &mut Frame,
        body: Rect,
        titles: &[Title],
        layout: &mut Layout,
    ) -> Option<Line<'static>> {
        let mut passing = None;
        for title in titles {
            if self.focus.as_deref() == Some(title.pane.as_str()) {
                passing = self.draw_title(frame, title.row, Some(title), layout);
                continue;
            }
            let mut row = title.row;
            if (row.x, row.y) == (body.x, body.y) {
                let drawer = self.drawer_button(row, layout);
                row.x += drawer.width() as u16;
                row.width = row.width.saturating_sub(drawer.width() as u16);
                Paragraph::new(drawer).render(title.row, frame.buffer_mut());
            }
            Paragraph::new(self.ruled(self.place(&title.pane, row.width), row.width, false))
                .style(Style::default().bg(self.options.theme.bar))
                .render(row, frame.buffer_mut());
        }
        passing
    }

    fn drawer_button(&self, area: Rect, layout: &mut Layout) -> Line<'static> {
        let t = self.options.theme;
        if layout.sidebar.width > 0 && !self.drawer() {
            return Line::default();
        }
        let text = match self.news() {
            Some(news) => format!("{DRAWER}{} ", news.count),
            None => DRAWER.to_string(),
        };
        layout.drawer = Some(Rect {
            width: cols(&text).min(area.width),
            ..area
        });
        Line::from(Span::styled(
            text,
            Style::default()
                .bg(t.bar)
                .fg(t.accent)
                .add_modifier(Modifier::BOLD),
        ))
    }

    /// `spans`, then the pane's top edge for whatever is left of `width`.
    fn ruled(&self, mut spans: Vec<Span<'static>>, width: u16, focused: bool) -> Line<'static> {
        let t = self.options.theme;
        let taken: usize = spans.iter().map(Span::width).sum();
        let line = if focused { t.accent } else { t.line };
        spans.push(Span::styled(
            "─".repeat((width as usize).saturating_sub(taken)),
            Style::default().fg(line).bg(t.bar),
        ));
        Line::from(spans)
    }

    /// The title in hand, or without one the header of whatever stands where the panes do.
    pub(super) fn draw_title(
        &self,
        frame: &mut Frame,
        area: Rect,
        title: Option<&Title>,
        layout: &mut Layout,
    ) -> Option<Line<'static>> {
        let t = self.options.theme;
        let bar = Style::default().bg(t.bar);
        let mut spans = Vec::new();
        let mut x = area.x;
        // Only the top left box's title is where a list that opens over the panes is asked for.
        if title.is_none_or(|title| title.rect.y == 0 && title.rect.x == 0) {
            let drawer = self.drawer_button(area, layout);
            x = x.saturating_add(drawer.width() as u16);
            spans.extend(drawer.spans);
        }
        // One tab is the workspace, and the sidebar already says that.
        let tabs = Some(self.tabs())
            .filter(|tabs| tabs.len() > 1)
            .unwrap_or_default();
        let here = self
            .focus
            .as_ref()
            .and_then(|f| self.client.state().herd.pane(f).and_then(|p| p.tab_id.clone()));
        let beside: Vec<(String, String)> = title
            .iter()
            .flat_map(|title| &title.beside)
            .map(|pane| {
                let state = self.client.state();
                (
                    pane.clone(),
                    state.herd.pane(pane).map_or_else(|| pane.clone(), label),
                )
            })
            .collect();
        let chip_text = |name: &str| format!(" {} ", sidebar::elide(name, TAB_MOST));
        let chips: u16 = tabs
            .iter()
            .chain(&beside)
            .map(|(_, name)| cols(&chip_text(name)))
            .sum();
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
        let swap = self.swap(layout.narrow || area.width < SHORT);
        let swap_to = right;
        if let Some(swap) = &swap {
            right = right.saturating_sub(cols(swap)).max(area.x);
            layout.swap = Some(Rect {
                x: right,
                width: swap_to - right,
                ..area
            });
        }
        let mute = bar.fg(t.dim);
        let (lasting, passing) = self.standing(layout);
        let together = said(lasting.iter().chain(&passing).cloned().collect(), mute);
        let room = right.saturating_sub(x + chips + NAME_LEAST + 4) as usize;
        let (told, left_over) = match together.width() <= room || passing.is_empty() {
            true => (together, None),
            // The last row is the footer's while there is one, so what just happened leads here.
            false if self.router.modal() || self.router.footer().is_some() => {
                (said(passing.into_iter().chain(lasting).collect(), mute), None)
            }
            false => (said(lasting, mute), Some(said(passing, mute))),
        };
        let told_at = right.saturating_sub(told.width() as u16).max(area.x);
        let whole = told_at.saturating_sub(x);
        let named = match title {
            Some(title) => {
                let beside_chips = whole.saturating_sub(chips);
                let room = if beside_chips < 2 * NAME_LEAST {
                    whole
                } else {
                    beside_chips
                };
                self.place(&title.pane, room)
            }
            None => self.board(),
        };
        x += named.iter().map(Span::width).sum::<usize>() as u16;
        spans.extend(named);
        let mut chip = |id: String, name: &str, on: bool, into: &mut Vec<(String, Rect)>| {
            let text = chip_text(name);
            let width = cols(&text);
            if x + width > told_at {
                return;
            }
            into.push((
                id,
                Rect {
                    x,
                    width,
                    height: 1,
                    ..area
                },
            ));
            x += width;
            spans.push(Span::styled(
                text,
                match on {
                    true => bar.fg(t.text).bg(t.raise).add_modifier(Modifier::BOLD),
                    false => bar.fg(t.dim),
                },
            ));
        };
        for (id, name) in tabs {
            let on = Some(id.as_str()) == here.as_deref();
            chip(id, &name, on, &mut layout.tabs);
        }
        for (pane, name) in beside {
            chip(pane, &name, false, &mut layout.beside);
        }
        for (node, port) in self.serving() {
            let text = format!(" :{port}");
            let width = cols(&text);
            if x + width >= told_at {
                break;
            }
            layout.ports.push((node, port, Rect { x, width, ..area }));
            x += width;
            spans.push(Span::styled(text, bar.fg(t.accent)));
        }
        if x < told_at && title.is_some() {
            spans.push(Span::styled(" ", bar));
        }
        let many = layout.panes.len() > 1;
        Paragraph::new(self.ruled(spans, area.width, many))
            .style(bar)
            .render(area, frame.buffer_mut());
        for (line, from, to) in [
            (told, told_at, right),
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
        left_over
    }

    /// One line between neighbours, the sidebar's edge among them, joined where a title meets it.
    pub(super) fn draw_rules(&self, buf: &mut Buffer, body: Rect, titles: &[Title], layout: &Layout) {
        let t = self.options.theme;
        let mut lines: Vec<Rect> = titles
            .iter()
            .filter(|title| title.rect.right() < body.right())
            .map(|title| Rect {
                x: title.rect.right() - 1,
                width: 1,
                ..title.rect
            })
            .collect();
        lines.extend(layout.edge);
        let tops: Vec<Rect> = match titles.is_empty() {
            true => vec![Rect { height: 1, ..body }],
            false => titles.iter().map(|title| title.row).collect(),
        };
        let within = |rects: &[Rect], x: Option<u16>, y: Option<u16>| {
            x.zip(y).is_some_and(|(x, y)| {
                rects
                    .iter()
                    .any(|r| r.contains(ratatui::layout::Position { x, y }))
            })
        };
        let focused = titles
            .iter()
            .find(|title| titles.len() > 1 && self.focus.as_deref() == Some(title.pane.as_str()))
            .map(|title| title.rect);
        for line in &lines {
            for y in line.top()..line.bottom() {
                let x = line.x;
                let joint = match (
                    within(&lines, Some(x), y.checked_sub(1)),
                    within(&lines, Some(x), y.checked_add(1)),
                    within(&tops, x.checked_sub(1), Some(y)),
                    within(&tops, x.checked_add(1), Some(y)),
                ) {
                    (true, true, true, true) => "┼",
                    (true, true, true, false) => "┤",
                    (true, true, false, true) => "├",
                    (true, true, false, false) => "│",
                    (false, _, true, true) => "┬",
                    (false, _, true, false) => "┐",
                    (false, _, false, true) => "┌",
                    (true, false, true, true) => "┴",
                    (true, false, true, false) => "┘",
                    (true, false, false, true) => "└",
                    _ => "│",
                };
                let lit = focused.is_some_and(|f| {
                    (x + 1 == f.x || x + 1 == f.right()) && (f.top()..f.bottom()).contains(&y)
                });
                buf[(x, y)]
                    .set_symbol(joint)
                    .set_style(Style::default().fg(if lit { t.accent } else { t.line }).bg(t.bar));
            }
        }
    }

    /// The foot of the sidebar: the newest change, and how many more there are.
    pub(super) fn draw_news(&self, frame: &mut Frame, area: Rect, layout: &mut Layout) -> Rect {
        if area.height < 3 {
            return area;
        }
        let t = self.options.theme;
        let bar = Style::default().bg(t.bar);
        let row = Rect {
            y: area.bottom() - 1,
            height: 1,
            ..area
        };
        let asks = match self.autos_waiting() {
            0 => String::new(),
            n => format!("{n} waiting "),
        };
        let asks = Span::styled(asks, bar.fg(t.mute));
        let width = (row.width as usize).saturating_sub(asks.width());
        let mut line = match self.news() {
            Some(news) => {
                let more = match news.count {
                    1 => " ".to_string(),
                    n => format!("  +{} ", n - 1),
                };
                let room = width.saturating_sub(more.chars().count() + 3);
                let text = sidebar::elide(&news.said, room);
                vec![
                    Span::styled(
                        format!(" {} ", sidebar::glyph(news.status)),
                        bar.fg(match news.status {
                            AgentStatus::Blocked => t.blocked,
                            _ => t.done,
                        }),
                    ),
                    Span::styled(format!("{text:<room$}"), bar.fg(t.text)),
                    Span::styled(more, bar.fg(t.mute)),
                ]
            }
            None => vec![Span::styled(
                format!("{:<width$}", " nothing new"),
                bar.fg(t.mute),
            )],
        };
        let mark = asks.width().min(row.width.into()) as u16;
        layout.autos = (mark > 0).then_some(Rect {
            x: row.right() - mark,
            width: mark,
            ..row
        });
        line.push(asks);
        Paragraph::new(Line::from(line))
            .style(bar)
            .render(row, frame.buffer_mut());
        layout.news = Some(row);
        Rect {
            height: area.height - 1,
            ..area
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

    /// What a screen that is not a pane's is called.
    fn board(&self) -> Vec<Span<'static>> {
        let t = self.options.theme;
        let mute = Style::default().fg(t.mute).bg(t.bar);
        let board = match self.screen {
            Screen::Panes => return Vec::new(),
            Screen::Herd => " the herd",
            Screen::Fleet => " fleet runs",
        };
        vec![
            Span::styled(board, mute.fg(t.accent).add_modifier(Modifier::BOLD)),
            Span::styled(
                match self.screen == Screen::Fleet && self.manages() {
                    true => " · enter opens or runs · n run · x stop, forget · s keep · esc back ",
                    false => " · ↑↓ enter opens · esc back ",
                },
                mute,
            ),
        ]
    }

    /// The pane, its machine and its directory, giving up the directory and then the machine where
    /// there is no room: the name, with whatever OSC 7501 says of it, is the half worth keeping.
    fn place(&self, pane: &str, room: u16) -> Vec<Span<'static>> {
        let t = self.options.theme;
        let mute = Style::default().fg(t.mute).bg(t.bar);
        let absent = self.absence(pane);
        let state = self.client.state();
        let Some(entry) = state.herd.pane(pane) else {
            let called = match self.archived.get(pane) {
                Some(title) => format!(" {title} · ended, read-only "),
                None => format!(
                    " {} ",
                    absent.map_or_else(|| pane.to_string(), |(called, _)| called)
                ),
            };
            return vec![Span::styled(sidebar::elide(&called, room as usize), mute)];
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
        let stale = state.pane(pane).is_some_and(|p| p.stale());
        let node = if stale { format!(" · stale{node}") } else { node };
        let focused = self.focus.as_deref() == Some(pane);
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
            Span::styled(
                sidebar::elide(&name, left as usize),
                match focused {
                    true => mute.fg(t.text).add_modifier(Modifier::BOLD),
                    false => mute.fg(t.dim).add_modifier(Modifier::BOLD),
                },
            ),
            Span::styled(format!("{rest} "), mute),
        ]
    }

    /// Every departure from steady state, and apart from it what has just happened. Something passing
    /// never replaces what is standing: "sent" must not be why the operator stops seeing
    /// `disconnected`.
    fn standing(&self, layout: &Layout) -> (Parts, Parts) {
        let t = self.options.theme;
        let mute = Style::default().fg(t.dim).bg(t.bar);
        let alarm = Style::default()
            .fg(t.blocked)
            .bg(t.bar)
            .add_modifier(Modifier::BOLD);
        let fresh = Style::default().fg(t.accent_hi).bg(t.bar);
        let mut parts = Parts::new();
        let mut passing = Parts::new();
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
            passing.push((format!("link {url}{opens}"), fresh));
        }
        let managed = self.manage.notice().filter(|_| !self.manage.active());
        // A refusal reaches both the panel and the note, and the panel's names the op.
        if !self.note.is_empty()
            && self.noted.elapsed() < super::NOTE_LIFETIME
            && !managed.as_ref().is_some_and(|m| m.contains(&self.note))
        {
            passing.push((self.note.clone(), fresh));
        }
        if let Some(managed) = managed {
            passing.push((managed, fresh));
        }
        (parts, passing)
    }
}
