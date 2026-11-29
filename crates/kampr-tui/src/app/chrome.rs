//! What the last frame actually drew, and the rectangles a click resolves against.
//!
//! Splitting the draw path out of [`super::App`] is only a file boundary: these are inherent
//! methods on the same type, and a child module can still see its parent's fields. The seam is
//! state and input on one side, paint on the other.

use super::{App, Screen, View};
use crate::convo::box_of;
use crate::keymap::Mode;
use crate::render::fit::{self, Pan, Placement};
use crate::render::grid::{self, Grid, Highlight};
use crate::sidebar::{self, Sidebar};
use crate::theme::Theme;
use kampr_client::PendingOption;
use kampr_core::wire::PaneEntry;
use kampr_term::Cell;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout as Split, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};

/// Below this a box's grid is a column or two of every line, which reads as nothing; the tab is
/// one session at a time instead, with a strip naming the others.
const LEAST_BOX: (u16, u16) = (24, 6);

/// One pane as the last frame drew it: the box it was given, and where its live grid landed
/// inside it. **The rect is not the grid** — a pan and a scroll move the columns and rows under
/// it, so a click worked out of the rect alone names the wrong cell (#68, #84, #205).
#[derive(Debug, Clone)]
pub struct Placed {
    pub pane: String,
    pub rect: Rect,
    /// Inside the border, when there is one: the cells the pane's own grid has to fit.
    pub inner: Rect,
    /// How many rows of ring sit above the live grid, which is where the surface's row numbering
    /// starts from.
    pub ring: u16,
    /// `None` for a pane drawing something that is not a grid: a conversation, a reason, or the
    /// wait for the first frame.
    pub placement: Option<Placement>,
}

/// A pending prompt's option chips, hit-tested by [`crate::mouse::Mouse::answer`].
#[derive(Debug, Clone)]
pub struct Chips {
    pub pane: String,
    pub options: Vec<PendingOption>,
    pub rects: Vec<Rect>,
    pub submit: Option<Rect>,
    /// The question these chips were drawn for, so a click answers that one and no later one.
    pub id: Option<String>,
}

/// The rectangles the last frame actually drew, so a click resolves against what is on screen
/// rather than against a layout recomputed from stale state. W5's hit testing reads this.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub sidebar: Rect,
    /// Every sidebar line in the order it was drawn, and the pane it opens when it opens one.
    pub rows: Vec<(Option<String>, Rect)>,
    pub order: Option<Rect>,
    pub pair: Option<Rect>,
    /// The `prefix g` box while it is up, and the row each of its panes is on.
    pub switcher: Option<(Rect, Vec<(Rect, crate::switcher::Pick)>)>,
    pub tabs: Vec<(String, Rect)>,
    pub panes: Vec<Placed>,
    /// The herd view's pane rows — the triage screen a desk cannot draw.
    pub herd: Vec<(String, Rect)>,
    pub chips: Vec<Chips>,
    pub hooks: Vec<(String, crate::convo::HookChoice, Rect)>,
    /// An attachment's marker: pane, id, and the row it was drawn on.
    pub attachments: Vec<(String, String, Rect)>,
    pub status: Rect,
    pub footer: Rect,
    /// The boundaries between mosaic boxes a press may take hold of, before the pane under it.
    pub dividers: Vec<crate::mosaic::Divider>,
    /// The sidebar's last column, which a drag resizes it by.
    pub edge: Option<Rect>,
    pub hits: Vec<(sidebar::Hit, Rect)>,
}

impl Layout {
    pub fn pane(&self, id: &str) -> Option<&Placed> {
        self.panes.iter().find(|placed| placed.pane == id)
    }
}

fn rows_of(area: Rect, from: usize, count: usize) -> Vec<Rect> {
    (0..count.min(area.height as usize))
        .map(|i| Rect {
            x: area.x,
            y: area.y + (from + i) as u16,
            width: area.width,
            height: 1,
        })
        .collect()
}

impl App {
    pub fn draw(&mut self, frame: &mut Frame) {
        self.settle_manage();
        self.settle_pairing();
        self.follow_route();
        self.tick_docker();
        let area = frame.area();
        let t = self.options.theme;
        let mut layout = Layout::default();
        let body = if self.sidebar_open && area.width > sidebar::WIDTH * 2 {
            let width = self.sidebar_width().min(area.width / 2);
            let [left, right] =
                Split::horizontal([Constraint::Length(width), Constraint::Min(10)]).areas(area);
            layout.sidebar = left;
            layout.edge = Some(Rect {
                x: left.right().saturating_sub(1),
                width: left.width.min(1),
                ..left
            });
            let rows = self.rows();
            let selected = matches!(self.router.mode(), Mode::Navigate).then_some(self.pick);
            let top = self.sidebar_view(rows.len(), left.height as usize, selected);
            Sidebar {
                rows: &rows,
                theme: &t,
                selected,
                focused: self.focused(),
                top,
            }
            .render(left, frame.buffer_mut());
            for (row, rect) in
                rows.iter()
                    .skip(top)
                    .take(left.height as usize)
                    .zip(rows_of(left, 0, left.height as usize))
            {
                match row {
                    sidebar::Row::Header(_) => {
                        let at = sidebar::switch(rect.width);
                        layout.order = Some(Rect {
                            x: rect.x + at.start,
                            width: at.end - at.start,
                            ..rect
                        });
                    }
                    sidebar::Row::Pair(_) => layout.pair = Some(rect),
                    _ => {}
                }
                layout.hits.extend(row.spots(rect));
                if let Some(hit) = row.hit() {
                    layout.hits.push((hit, rect));
                }
                layout.rows.push((row.pane().map(str::to_string), rect));
            }
            right
        } else {
            area
        };
        let [strip, panes] = Split::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(body);
        // **The bottom row is the pane's, and it is only ever borrowed.** herdr reserves nothing
        // below its tab strip — at a 100x30 client the pane's own `tput lines` is 29 and the shell
        // prompt sits on the last one (#373) — and it draws no hint bar in the pane keymap at all;
        // its PREFIX, COPY and RESIZE footers paint *over* live content and vanish with the mode
        // (#374). A row reserved for them is a row the pane never gets, and kampr was spending two.
        let borrowed = Rect {
            y: panes.bottom().saturating_sub(1),
            height: panes.height.min(1),
            ..panes
        };
        layout.status = borrowed;
        layout.footer = borrowed;
        self.draw_strip(frame, strip, &mut layout);
        match self.screen {
            Screen::Panes => self.draw_panes(frame, panes, &mut layout),
            Screen::Herd => self.draw_herd(frame, panes, &mut layout),
            Screen::Fleet => self.draw_fleet(frame, panes, &mut layout),
        }
        self.draw_borrowed(frame, self.copy_dodge(borrowed, panes));
        let modal = Rect {
            height: panes.height.saturating_sub(1),
            ..panes
        };
        self.draw_docker(modal, frame.buffer_mut());
        self.draw_host(modal, frame.buffer_mut());
        self.draw_sheet(modal, frame.buffer_mut());
        self.draw_new_claude(modal, frame.buffer_mut());
        if self.keybinds {
            self.draw_keybinds(frame, area);
        }
        self.manage.render(frame.buffer_mut(), panes, &t);
        // Under the manage strip in the draw order, so a modal that is up covers it rather than
        // the other way round: the modal has the keyboard, and a line under it that looks live
        // would be a control the operator cannot reach.
        if !self.manage.active() {
            self.find
                .render(frame.buffer_mut(), panes, self.focus.as_deref(), &t);
            self.search
                .render(frame.buffer_mut(), panes, self.focus.as_deref(), &t);
            if let Some(pairing) = &self.pairing {
                pairing.render(frame.buffer_mut(), panes, &t);
            }
        }
        if self.switcher.active() {
            let items = self.switch_items();
            layout.switcher = self.switcher.render(frame.buffer_mut(), area, &items, &t);
        }
        if let Some(invite) = self.invite.as_mut() {
            invite.render(frame.buffer_mut(), area, &t);
        }
        self.layout = layout;
    }

    fn draw_strip(&self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let t = self.options.theme;
        let here = self
            .focus
            .as_ref()
            .and_then(|f| self.client.state().herd.pane(f).and_then(|p| p.tab_id.clone()));
        let mut spans = Vec::new();
        let mut x = area.x;
        for (id, name) in self.tabs() {
            let on = Some(id.as_str()) == here.as_deref();
            let text = match on {
                true => format!(" ❰ {name} ❱ "),
                false => format!("  {name}  "),
            };
            let width = text.chars().count() as u16;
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
                    false => Style::default().fg(t.dim).bg(t.bar),
                },
            ));
            spans.push(Span::styled("│", Style::default().fg(t.line).bg(t.bar)));
        }
        // A write affordance a read-only device cannot use is absent, not disabled.
        if self.writes() && self.client.state().caps().manage {
            spans.push(Span::styled(" + ", Style::default().fg(t.mute).bg(t.bar)));
            x = x.saturating_add(3);
        }
        // **Which machine am I typing into.** herdr never has to answer it — a herdr TUI attaches
        // to exactly one server (ADR 0002) — and kampr always does, so the strip's empty right
        // half carries the host and the pane's directory. It costs no row: the strip is already
        // spent, and the pane below it keeps every line down to the last (#373).
        //
        // It leads with the pane's own name because a lone pane is flush and has no border title
        // to carry it — a `pane.rename` would otherwise land nowhere the operator can see.
        // The pane's own name, with whatever OSC 7501 says of it, outlasts the host and directory
        // when the strip is too narrow for all of it: a failure is the half worth keeping.
        let here: Vec<String> = self
            .focus
            .as_ref()
            .and_then(|pane| {
                let state = self.client.state();
                let entry = state.herd.pane(pane)?;
                let mut parts = vec![label(entry)];
                if let Some(node) = state.herd.node(&entry.node_id) {
                    parts.push(node.name.clone());
                }
                if let Some(cwd) = entry.cwd.as_deref() {
                    parts.push(kampr_core::naming::home_relative(cwd).into_owned());
                }
                Some(vec![
                    format!("{} ", parts.join(" \u{b7} ")),
                    format!("{} ", label(entry)),
                ])
            })
            .unwrap_or_default();
        Paragraph::new(Line::from(spans))
            .style(Style::default().bg(t.bar))
            .render(area, frame.buffer_mut());
        // Right-aligned, and only where it does not reach the tabs: a truncated hostname is worse
        // than none, and the tabs are the half that is navigable.
        if let Some(here) = here
            .into_iter()
            .find(|here| area.width > x.saturating_add(here.chars().count() as u16))
        {
            let width = here.chars().count() as u16;
            Paragraph::new(Line::from(Span::styled(
                here,
                Style::default().fg(t.mute).bg(t.bar),
            )))
            .render(
                Rect {
                    x: area.x + area.width - width,
                    width,
                    ..area
                },
                frame.buffer_mut(),
            );
        }
    }

    fn draw_panes(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let (mosaic, shape) = self.shape();
        if mosaic.is_empty() {
            let t = self.options.theme;
            let state = self.client.state();
            let why = match state.herd.known {
                true => "no panes in this herd",
                false => "waiting for the herd",
            };
            Paragraph::new(why)
                .style(Style::default().fg(t.mute).bg(t.bg))
                .render(area, frame.buffer_mut());
            return;
        }
        if self.tiling.cramped(area, &shape, LEAST_BOX) {
            self.draw_flat(frame, area, &mosaic, layout);
            return;
        }
        let tiles = self.tiling.lay(area, &shape);
        // #375: herdr's box appears only once there are two panes to separate. A lone pane is
        // flush, and the 2 rows and 2 columns the border was costing go to the fit ladder.
        let bordered = mosaic.len() > 1;
        layout.dividers = tiles.dividers;
        let mut caret = None;
        for (pane, rect) in mosaic.iter().zip(tiles.boxes.iter()) {
            if let Some(at) = self.draw_pane(frame, *rect, pane, bordered, layout) {
                caret = Some(at);
            }
        }
        if let Some(at) = caret
            && !self.router.modal()
        {
            frame.set_cursor_position(at);
        }
    }

    fn draw_flat(&mut self, frame: &mut Frame, area: Rect, mosaic: &[String], layout: &mut Layout) {
        let t = self.options.theme;
        let shown = self
            .focus
            .clone()
            .filter(|f| mosaic.contains(f))
            .unwrap_or_else(|| mosaic[0].clone());
        let spans: Vec<Span> = {
            let state = self.client.state();
            mosaic
                .iter()
                .flat_map(|pane| {
                    let name = state.herd.pane(pane).map(label).unwrap_or_else(|| pane.clone());
                    let style = match *pane == shown {
                        true => Style::default()
                            .fg(t.on_accent)
                            .bg(t.accent)
                            .add_modifier(Modifier::BOLD),
                        false => Style::default().fg(t.dim).bg(t.bar),
                    };
                    [Span::styled(format!(" {name} "), style), Span::raw(" ")]
                })
                .collect()
        };
        let [strip, body] = Split::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        Paragraph::new(Line::from(spans))
            .style(Style::default().bg(t.bar))
            .render(strip, frame.buffer_mut());
        if let Some(at) = self.draw_pane(frame, body, &shown, false, layout)
            && !self.router.modal()
        {
            frame.set_cursor_position(at);
        }
    }

    fn draw_pane(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        pane: &str,
        bordered: bool,
        layout: &mut Layout,
    ) -> Option<ratatui::layout::Position> {
        let t = self.options.theme;
        let focused = self.focus.as_deref() == Some(pane);
        let mut placed = Placed {
            pane: pane.to_string(),
            rect: area,
            inner: area,
            ring: 0,
            placement: None,
        };
        let (title, detail, stale, painted) = {
            let state = self.client.state();
            let entry = state.herd.pane(pane).cloned();
            let held = state.pane(pane);
            (
                entry.as_ref().map(label).unwrap_or_else(|| pane.to_string()),
                entry.as_ref().and_then(|e| e.detail.clone()),
                held.is_some_and(|p| p.stale()),
                held.is_some_and(|p| p.painted()),
            )
        };
        let border = match focused {
            true => Style::default().fg(t.accent),
            false => Style::default().fg(t.line),
        };
        let head = match stale {
            true => format!(" {title} · stale "),
            false => format!(" {title} "),
        };
        let block = match bordered {
            true => Block::default()
                .borders(Borders::ALL)
                .border_style(border)
                .title(Span::styled(
                    head,
                    Style::default()
                        .fg(if focused { t.accent_hi } else { t.dim })
                        .add_modifier(Modifier::BOLD),
                ))
                .style(Style::default().bg(t.bg)),
            false => Block::default().style(Style::default().bg(t.bg)),
        };
        let inner = block.inner(area);
        placed.inner = inner;
        block.render(area, frame.buffer_mut());
        if inner.width == 0 || inner.height == 0 {
            layout.panes.push(placed);
            return None;
        }
        // #233: a pane whose stream is dead must say why. No `grid.reset` is sent for one, so a
        // blank grid with a flashing cursor is exactly the lie this field exists to prevent.
        if let Some(detail) = detail
            && !painted
        {
            Paragraph::new(vec![
                Line::from(Span::styled(
                    "no picture",
                    Style::default().fg(t.blocked).add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(detail, Style::default().fg(t.dim))),
            ])
            .render(inner, frame.buffer_mut());
            layout.panes.push(placed);
            return None;
        }
        // The **adapter** half, not the transcript half: a `claude` that opened a minute ago has
        // no file on disk yet and is exactly the session somebody is about to talk to. A pane with
        // no adapter at all has nothing to fall back to and keeps its terminal.
        let converses = self
            .client
            .state()
            .herd
            .pane(pane)
            .is_some_and(|entry| entry.converses);
        if self.view(pane) == View::Conversation && (converses || self.convo.has(pane)) {
            let role = self.client.state().role;
            // **The row the chrome borrows is not the box's to take.** A terminal can lose a line
            // of scrollback to a footer for a moment and nothing is hurt; an input affordance
            // cannot — painted over, it is simply not there, which is the complaint this view
            // started with. So a conversation whose box reaches the bottom of the screen gives that
            // row back and sits above it. The terminal view is untouched and still reaches the last
            // line, which is the whole point of having taken the rows back.
            let surface = match inner.bottom() == layout.status.bottom() && layout.status.height > 0 {
                true => Rect {
                    height: inner.height.saturating_sub(1),
                    ..inner
                },
                false => inner,
            };
            // The box is the bottom of the surface and the transcript gets what is left. It is
            // always drawn, empty or not: a conversation with no visible way to answer it is the
            // whole of what was wrong with this view.
            let worker = self.worker(pane);
            let typing = box_of(pane, worker.as_ref().map(|w| w.id.as_str()));
            let wanted = self
                .composer
                .height(&typing, surface.width, role.writes(), worker.as_ref());
            let rows = wanted.min(surface.height.saturating_sub(1));
            let draft = worker.is_none().then(|| self.composer.text(pane));
            let declared = self.declared.lines(pane, draft, surface.width, &t);
            let told = (declared.len() as u16).min(surface.height.saturating_sub(rows + 1));
            let above = Rect {
                height: surface.height - rows - told,
                ..surface
            };
            for (i, line) in declared.iter().take(told as usize).enumerate() {
                frame.buffer_mut().set_line(
                    surface.x,
                    above.y + above.height + i as u16,
                    line,
                    surface.width,
                );
            }
            let box_at = Rect {
                y: surface.y + above.height + told,
                height: rows,
                ..surface
            };
            let marks = self
                .convo
                .render(frame.buffer_mut(), above, pane, &t, &mut self.images, role);
            self.composer.render(
                frame.buffer_mut(),
                box_at,
                &typing,
                &t,
                role.writes(),
                worker.as_ref(),
            );
            if let Some(pending) = self.convo.pending(pane) {
                layout.chips.push(Chips {
                    pane: pane.to_string(),
                    options: pending.options.clone(),
                    rects: marks.options,
                    submit: marks.submit,
                    id: pending.id.clone(),
                });
            }
            for (choice, rect) in marks.hooks {
                layout.hooks.push((pane.to_string(), choice, rect));
            }
            for (id, rect) in marks.attachments {
                layout.attachments.push((pane.to_string(), id, rect));
            }
            layout.panes.push(placed);
            return None;
        }
        if !painted {
            Paragraph::new(Span::styled(
                "waiting for the first frame",
                Style::default().fg(t.mute),
            ))
            .render(inner, frame.buffer_mut());
            layout.panes.push(placed);
            return None;
        }
        let Some(need) = self.need(pane) else {
            layout.panes.push(placed);
            return None;
        };
        let ring = self.rings.get(pane).map(Vec::as_slice).unwrap_or_default();
        let history = ring.len().min(u16::MAX as usize) as u16;
        let total = history.saturating_add(need.rows);
        let mut scroll = self.scrolls.get(pane).copied().unwrap_or_default();
        if scroll > 0 {
            let prev = self.totals.get(pane).copied().unwrap_or(total);
            if total > prev {
                scroll = scroll.saturating_add(total - prev);
            }
        }
        self.totals.insert(pane.to_string(), total);
        let placement = fit::place(
            inner,
            need,
            history,
            scroll,
            self.pans.get(pane).copied().unwrap_or_default(),
        );
        self.pans.insert(pane.to_string(), placement.pan);
        self.scrolls.insert(pane.to_string(), placement.scroll);
        placed.ring = ring.len().min(u16::MAX as usize) as u16;
        placed.placement = Some(placement);
        let selected = self
            .mouse
            .selection()
            .filter(|s| s.pane == pane)
            .map(|s| Highlight {
                from: s.from,
                to: s.to,
                block: s.block,
            });
        let state = self.client.state();
        let held = state.pane(pane)?;
        if placement.history.height > 0 {
            Grid {
                rows: &ring[placement.skip_history as usize..],
                pan: Pan {
                    col: placement.pan.col,
                    row: 0,
                },
                theme: &t,
                base: placement.skip_history,
                selected,
            }
            .render(placement.history, frame.buffer_mut());
        }
        if placement.grid.height > 0 {
            Grid {
                rows: held.rows(),
                pan: Pan {
                    col: placement.pan.col,
                    row: placement.skip_grid,
                },
                theme: &t,
                base: placed.ring,
                selected,
            }
            .render(placement.grid, frame.buffer_mut());
        }
        // The caret belongs to the live viewport; scrolled into the ring there is nothing for it
        // to sit on, and a caret drawn over history is a lie about where typing lands.
        if let Some(cursor) = self.copying.as_mut() {
            cursor.paint(frame.buffer_mut(), pane, &placement, placed.ring);
        }
        let caret = (focused && placement.scroll == 0 && self.copying.is_none())
            .then(|| grid::caret(held.cursor(), placement.grid, placement.pan))
            .flatten();
        // Assembling the surface costs a fat pointer per line of scrollback, so it is built for
        // the one frame after a click or a drag rather than every frame.
        let pointed = match self.mouse.wants(pane) {
            true => {
                let surface: Vec<&[Cell]> = ring
                    .iter()
                    .map(Vec::as_slice)
                    .chain(held.rows().iter().map(Vec::as_slice))
                    .collect();
                (
                    self.mouse.copy(&surface, need.cols),
                    self.mouse.link(&surface, held.links(), need.cols),
                )
            }
            false => (None, None),
        };
        drop(state);
        self.pointed(pointed.0, pointed.1);
        layout.panes.push(placed);
        caret
    }

    /// The fleet board: one block per fan-out, its hosts under it, needs-you first.
    ///
    /// Rendered from the cohort model rather than from the pane list, so the ordering and the
    /// tallies are the client's one implementation of them and this is only their shape.
    fn draw_fleet(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let t = self.options.theme;
        let rows: Vec<(Option<String>, Line)> = {
            let state = self.client.state();
            let cohorts = state.herd.cohorts();
            if cohorts.is_empty() {
                vec![(
                    None,
                    Line::from(Span::styled(
                        "  no fleet runs — prefix then shift+e runs one command on every online node",
                        Style::default().fg(t.mute),
                    )),
                )]
            } else {
                let mut rows = Vec::new();
                for cohort in cohorts {
                    rows.push((None, cohort_header(&cohort, &t)));
                    for pane in &cohort.panes {
                        let node = state
                            .herd
                            .node(&pane.node_id)
                            .map(|n| n.name.clone())
                            .unwrap_or_default();
                        rows.push((Some(pane.id.clone()), fleet_line(pane, &node, &t)));
                        if let Some(question) = pane.fleet.as_ref().and_then(|f| f.question.as_ref()) {
                            let others = kampr_client::fleet::matching(&state.herd, &pane.id)
                                .map(|m| m.others.len())
                                .unwrap_or(0);
                            rows.push((Some(pane.id.clone()), question_line(question, others, &t)));
                        }
                    }
                    rows.push((None, Line::from("")));
                }
                rows
            }
        };
        layout.herd = rows
            .iter()
            .zip(rows_of(area, 0, rows.len()))
            .filter_map(|((pane, _), rect)| pane.clone().map(|id| (id, rect)))
            .collect();
        Paragraph::new(rows.into_iter().map(|(_, line)| line).collect::<Vec<_>>())
            .render(area, frame.buffer_mut());
    }

    fn draw_herd(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let t = self.options.theme;
        let rows: Vec<(Option<String>, Line)> = {
            let state = self.client.state();
            let mut rows = Vec::new();
            for pane in sidebar::triage(&state.herd) {
                if pane.agent_status != kampr_core::provider::AgentStatus::Blocked {
                    break;
                }
                rows.push((Some(pane.id.clone()), herd_line(pane, &state.herd, &t, true)));
            }
            for group in state.herd.groups() {
                rows.push((
                    None,
                    Line::from(Span::styled(
                        format!(" {} ", group.node.name),
                        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                    )),
                ));
                for line in self.resume_lines(&group.node.id) {
                    rows.push((
                        None,
                        Line::from(Span::styled(line, Style::default().fg(t.working))),
                    ));
                }
                for pane in group.panes {
                    rows.push((Some(pane.id.clone()), herd_line(pane, &state.herd, &t, false)));
                }
            }
            rows
        };
        layout.herd = rows
            .iter()
            .zip(rows_of(area, 0, rows.len()))
            .filter_map(|((pane, _), rect)| pane.clone().map(|id| (id, rect)))
            .collect();
        Paragraph::new(rows.into_iter().map(|(_, line)| line).collect::<Vec<_>>())
            .style(Style::default().bg(t.bg).fg(t.text))
            .render(area, frame.buffer_mut());
    }

    /// The row the pane lends back. **Silent unless there is something to say** — herdr's own
    /// habit (#374), and the reason the pane below it reaches the last line of the screen.
    ///
    /// A mode wins it outright, because a keymap that has taken the keyboard is the one thing the
    /// operator cannot discover by looking. Everything else here is a departure from steady state:
    /// a scroll off the live rows, a pan, company, a socket that is down, a device that cannot
    /// type. The facts that are *always* true of a pane — its name, its directory, its size — are
    /// on the border's title where there is a border, and nowhere when a lone pane is flush.
    fn draw_borrowed(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let t = self.options.theme;
        let fresh =
            (!self.note.is_empty() && self.noted.elapsed() < super::NOTE_LIFETIME).then(|| self.note.clone());
        // An open panel's own instructions take the row outright; so do a mode's binds, **unless a
        // note is fresh**. `prefix [ y` raises "copied 5 characters" *inside* copy mode, and a
        // footer that always won would swallow the answer to the key just pressed. Nothing else
        // takes it outright — a note is joined to whatever is standing rather than replacing it,
        // because "sent" arriving must not be the reason the operator stops seeing `disconnected`.
        if let Some(text) = self.manage.footer().or_else(|| match fresh.is_some() {
            true => None,
            false => self.router.footer().map(str::to_string),
        }) {
            Paragraph::new(Line::from(Span::styled(
                format!(" {text}"),
                Style::default()
                    .fg(t.on_accent)
                    .bg(t.accent)
                    .add_modifier(Modifier::BOLD),
            )))
            .style(Style::default().bg(t.accent))
            .render(area, frame.buffer_mut());
            return;
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(pane) = &self.focus {
            let state = self.client.state();
            if let Some(watchers) = state.herd.pane(pane).and_then(|e| e.watchers).filter(|w| *w > 1) {
                parts.push(format!("{watchers} watching"));
            }
            if let Some(held) = state.pane(pane) {
                let (cols, _) = held.geometry();
                let pan = self.pans.get(pane).copied().unwrap_or_default();
                // Never derive the window from the rect: the border it does or does not have is
                // the difference, and the placement is the only thing that knows (#68, #84, #230).
                let shown = self
                    .layout
                    .pane(pane)
                    .and_then(|placed| placed.placement)
                    .map(|placement| placement.grid.width)
                    .unwrap_or(cols);
                if shown < cols {
                    parts.push(format!(
                        "\u{21f1} {}\u{2013}{}/{cols}",
                        pan.col + 1,
                        (pan.col + shown).min(cols)
                    ));
                }
                match self.scrolls.get(pane).copied().unwrap_or_default() {
                    0 => {}
                    up => parts.push(format!("\u{2191} {up} back")),
                }
            }
            if let Some(footer) = self.mouse.footer(pane) {
                parts.push(footer);
            }
        }
        if let Some(url) = &self.offered {
            parts.push(format!("link {url} \u{b7} ^b o opens it"));
        }
        if !self.client.state().connected {
            parts.push("disconnected".into());
        }
        if !self.writes() {
            parts.push("readonly".into());
        }
        if let Some(note) = fresh {
            parts.push(note);
        }
        if parts.is_empty() {
            return;
        }
        Paragraph::new(Line::from(Span::styled(
            format!(" {}", parts.join(" \u{b7} ")),
            Style::default().fg(t.dim).bg(t.bar),
        )))
        .style(Style::default().bg(t.bar))
        .render(area, frame.buffer_mut());
    }

    /// **Sized to the terminal and scrollable.** It used to be `rows + 2` clamped to the screen
    /// with no way to move it, so on a short terminal the tail was cut and unreachable — which is
    /// the half a first-time reader most needs.
    fn draw_keybinds(&mut self, frame: &mut Frame, area: Rect) {
        let t = self.options.theme;
        let manage = self.writes() && self.client.state().caps().manage;
        let mut lines: Vec<Line> = Vec::new();
        for section in crate::help(manage) {
            if !lines.is_empty() {
                lines.push(Line::default());
            }
            lines.push(Line::from(Span::styled(
                format!(" {} ", section.title),
                Style::default()
                    .fg(t.on_accent)
                    .bg(t.accent)
                    .add_modifier(Modifier::BOLD),
            )));
            for (bind, what) in section.rows {
                lines.push(Line::from(vec![
                    Span::styled(format!(" {bind:<28}"), Style::default().fg(t.accent)),
                    Span::styled((*what).to_string(), Style::default().fg(t.text)),
                ]));
            }
        }
        // Wide enough for the longest row this table holds — a 28-column bind beside a
        // 57-column description — and capped at the terminal, which then clips rather than wraps.
        let width = 90.min(area.width);
        let height = area.height.min(lines.len() as u16 + 4);
        let body = height.saturating_sub(4) as usize;
        let top = self.help_top.min(lines.len().saturating_sub(body));
        self.help_top = top;
        let more = top + body < lines.len();
        let foot = match (top > 0, more) {
            (_, true) => " up/down · pgup/pgdn more · esc closes ",
            (true, false) => " up/down back · esc closes ",
            (false, false) => " esc closes ",
        };
        let shown: Vec<Line> = std::iter::once(Line::from(Span::styled(
            format!(" {}", crate::HELP_HEAD),
            Style::default().fg(t.mute),
        )))
        .chain(lines.into_iter().skip(top).take(body))
        .collect();
        let popup = Rect {
            x: area.x + (area.width - width) / 2,
            y: area.y + (area.height.saturating_sub(height)) / 2,
            width,
            height,
        };
        Clear.render(popup, frame.buffer_mut());
        Paragraph::new(shown)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(t.accent))
                    .title(Span::styled(
                        " kampr ",
                        Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                    ))
                    .title_bottom(Span::styled(foot, Style::default().fg(t.mute))),
            )
            .style(Style::default().bg(t.surface))
            .render(popup, frame.buffer_mut());
    }
}

fn label(entry: &PaneEntry) -> String {
    let name = sidebar::name(entry);
    match crate::program::note(entry) {
        Some(note) => format!("{name} · {note}"),
        None => name,
    }
}

/// `pacman -Syu · 2 need you · 1 running · 1 done · 1 failed`
fn cohort_header<'a>(cohort: &kampr_client::herd::Cohort<'_>, t: &Theme) -> Line<'a> {
    let mut spans = vec![Span::styled(
        format!(" {} ", cohort.command),
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    )];
    let mut tally = |n: usize, word: &str, colour| {
        if n > 0 {
            spans.push(Span::styled(format!(" {n} {word}"), Style::default().fg(colour)));
        }
    };
    tally(cohort.waiting(), "need you", t.blocked);
    tally(cohort.running(), "running", t.working);
    tally(cohort.quiet(), "quiet", t.idle);
    tally(cohort.failed(), "failed", t.blocked);
    tally(cohort.succeeded(), "done", t.done);
    Line::from(spans)
}

/// One host's row. The right-hand column is the **answer to "how did it go"**, and for a run that
/// died it says so rather than showing a plausible code (probe #337 gets the real one).
fn fleet_line<'a>(pane: &PaneEntry, node: &str, t: &Theme) -> Line<'a> {
    let Some(fleet) = &pane.fleet else {
        return Line::from("");
    };
    let (glyph, word, colour) = match fleet.state.as_str() {
        "waiting" => ("●", "needs you".to_string(), t.blocked),
        "running" => ("◐", "running".to_string(), t.working),
        "quiet" => (
            "◌",
            match fleet.quiet_seconds {
                Some(s) => format!("quiet {s}s"),
                None => "quiet".to_string(),
            },
            t.idle,
        ),
        "exited" => match (fleet.exit_code, fleet.signal) {
            (Some(0), None) => ("✓", "done".to_string(), t.done),
            (_, Some(sig)) => ("✗", format!("killed · signal {sig}"), t.blocked),
            (Some(code), None) => ("✗", format!("failed · exit {code}"), t.blocked),
            (None, None) => ("✗", "ended · no status".to_string(), t.blocked),
        },
        other => ("·", other.to_string(), t.mute),
    };
    let detail = match (fleet.blind, pane.detail.as_deref()) {
        (true, _) => "state unreadable — run it under sudo".to_string(),
        (false, Some(d)) => d.to_string(),
        (false, None) => String::new(),
    };
    Line::from(vec![
        Span::styled(format!("  {glyph} "), Style::default().fg(colour)),
        Span::styled(format!("{node:<14}"), Style::default().fg(t.text)),
        Span::styled(format!("{word:<22}"), Style::default().fg(colour)),
        Span::styled(detail, Style::default().fg(t.mute)),
    ])
}

/// The question itself, under the host that is asking, with the choices it declared.
///
/// A `Free` or `Secret` question has no choices and gets none drawn — the operator opens the pane
/// and types. That is the fallback rung and it is deliberately the plain one.
/// The question itself, under the host that is asking, with the choices it declared.
///
/// A `Free`, `Secret` or `Screen` question has no choices and gets none drawn — the operator opens
/// the pane and types. That is the fallback rung and it is deliberately the plain one.
fn question_line<'a>(question: &kampr_core::question::Question, others: usize, t: &Theme) -> Line<'a> {
    let said = if question.secret() {
        "(asking for a password)"
    } else if question.owns_the_screen() {
        "(this one has taken the whole screen)"
    } else {
        &question.prompt
    };
    let mut spans = vec![Span::styled(format!("      {said}"), Style::default().fg(t.text))];
    for option in question.options() {
        spans.push(Span::styled(
            format!("  [{}]", option.label),
            Style::default().fg(t.accent),
        ));
    }
    // Weaker evidence than the kernel's, and it says so rather than passing for a measurement
    // (probe #341).
    if question.inferred {
        spans.push(Span::styled(
            "  (looks like it is asking)",
            Style::default().fg(t.mute),
        ));
    }
    if others > 0 {
        spans.push(Span::styled(
            format!("  · {others} more asking the same"),
            Style::default().fg(t.mute),
        ));
    }
    Line::from(spans)
}

fn herd_line<'a>(pane: &PaneEntry, herd: &kampr_client::Herd, t: &Theme, flag: bool) -> Line<'a> {
    let node = herd
        .node(&pane.node_id)
        .map(|n| n.name.clone())
        .unwrap_or_default();
    let mark = if flag { "⚑ " } else { "  " };
    Line::from(vec![
        Span::styled(
            format!("{mark}{:<14}", node),
            Style::default().fg(t.status(pane.agent_status)),
        ),
        Span::styled(
            format!("{:<20}", pane.workspace.clone().unwrap_or_default()),
            Style::default().fg(t.text),
        ),
        Span::styled(
            format!("{:<10}", pane.agent.clone().unwrap_or_else(|| "shell".into())),
            Style::default().fg(t.dim),
        ),
        Span::styled(pane.id.clone(), Style::default().fg(t.mute)),
    ])
}
