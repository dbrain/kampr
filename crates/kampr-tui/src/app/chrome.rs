//! What the last frame actually drew, and the rectangles a click resolves against.
//!
//! Splitting the draw path out of [`super::App`] is only a file boundary: these are inherent
//! methods on the same type, and a child module can still see its parent's fields. The seam is
//! state and input on one side, paint on the other.

use super::strip::Title;
use super::{App, Screen, View};
use crate::convo::box_of;
use crate::keymap::Mode;
use crate::render::fit::{self, Pan, Placement};
use crate::render::grid::{self, Grid, Highlight};
use crate::sidebar::{self, Sidebar};
use kampr_client::PendingOption;
use kampr_core::wire::PaneEntry;
use kampr_term::Cell;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout as Split, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};

/// Below this a box's grid is a column or two of every line, which reads as nothing; the tab is
/// one session at a time instead, with the others named on its title.
const LEAST_BOX: (u16, u16) = (24, 6);

/// One pane as the last frame drew it: the box it was given, and where its live grid landed
/// inside it. **The rect is not the grid** — a pan and a scroll move the columns and rows under
/// it, so a click worked out of the rect alone names the wrong cell (#68, #84, #205).
#[derive(Debug, Clone)]
pub struct Placed {
    pub pane: String,
    pub rect: Rect,
    /// Under the title and beside the line that parts it from the next box: the cells the pane's own
    /// grid has to fit.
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
    /// No room for the sidebar beside a pane, so it opens over one.
    pub narrow: bool,
    /// The strip's button for a sidebar that is not beside the pane.
    pub drawer: Option<Rect>,
    /// The strip's terminal/conversation switch.
    pub swap: Option<Rect>,
    /// Every sidebar line in the order it was drawn, and the pane it opens when it opens one.
    pub rows: Vec<(Option<String>, Rect)>,
    pub order: Option<Rect>,
    pub goto: Option<Rect>,
    /// The line at the foot of the sidebar that says what has changed.
    pub news: Option<Rect>,
    /// How many automations wait on whoever is here, at the end of the news.
    pub autos: Option<Rect>,
    pub pair: Option<Rect>,
    /// The `prefix g` box while it is up, and the row each of its panes is on.
    pub switcher: Option<(Rect, Vec<(Rect, crate::switcher::Pick)>)>,
    /// The manage menu while it is up, and the row each of its choices is on.
    pub menu: Option<(Rect, Vec<Rect>)>,
    /// The settings panel is up, and no pane under it hears the mouse.
    pub admin: bool,
    pub tabs: Vec<(String, Rect)>,
    /// The rest of a tab too big to tile, on the title of the pane that is shown.
    pub beside: Vec<(String, Rect)>,
    /// The strip's `+`, which opens the New menu.
    pub add: Option<Rect>,
    pub panes: Vec<Placed>,
    /// The herd view's pane rows — the triage screen a desk cannot draw.
    pub herd: Vec<(String, Rect)>,
    /// The fleet board's remembered commands.
    pub kept: Vec<(String, Rect)>,
    pub chips: Vec<Chips>,
    pub hooks: Vec<(String, crate::convo::HookChoice, Rect)>,
    /// An attachment's marker: pane, id, and the row it was drawn on.
    pub attachments: Vec<(String, String, Rect)>,
    /// What else a transcript opens, folds or copies where it is clicked.
    pub spots: Vec<(String, crate::convo::Spot, Rect)>,
    pub sound: Option<super::media::SoundRow>,
    pub status: Rect,
    pub footer: Rect,
    /// The boundaries between mosaic boxes a press may take hold of, before the pane under it.
    pub dividers: Vec<crate::mosaic::Divider>,
    /// The sidebar's last column, which a drag resizes it by.
    pub edge: Option<Rect>,
    pub hits: Vec<(sidebar::Hit, Rect)>,
    /// The chips above the sidebar, by the term each takes off; `None` is the whole focus.
    pub filters: Vec<(Option<String>, Rect)>,
    /// What the focused pane is serving, on the top row: machine, port and cells.
    pub ports: Vec<(String, u16, Rect)>,
    /// The file browser, while it stands where the panes would.
    pub files: Option<Rect>,
}

impl Layout {
    pub fn pane(&self, id: &str) -> Option<&Placed> {
        self.panes.iter().find(|placed| placed.pane == id)
    }
}

pub(super) fn rows_of(area: Rect, from: usize, count: usize) -> Vec<Rect> {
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
        self.settle_mosaic();
        self.ask_searches();
        self.list_ended();
        self.settle_pairing();
        self.settle_port();
        self.settle_admin();
        self.follow_route();
        self.tick_docker();
        self.settle_media();
        self.settle_away();
        self.settle_pulls();
        self.settle_autos();
        self.tick_files();
        self.graphics.begin();
        let area = frame.area();
        let t = self.options.theme;
        self.layout.narrow = area.width < sidebar::BESIDE;
        let mut layout = Layout {
            narrow: self.layout.narrow,
            ..Layout::default()
        };
        let body = if self.sidebar_open && !layout.narrow {
            let width = self.sidebar_width(area.width);
            let [left, right] =
                Split::horizontal([Constraint::Length(width), Constraint::Min(10)]).areas(area);
            layout.edge = Some(Rect {
                x: left.right().saturating_sub(1),
                width: left.width.min(1),
                ..left
            });
            self.draw_sidebar(frame, left, &mut layout);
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
        let mut titles = Vec::new();
        match self.screen {
            _ if self.viewer.is_some() => self.draw_viewer(frame, panes),
            _ if self.drawer() => self.draw_sidebar(frame, panes, &mut layout),
            _ if self.files.is_some() => self.draw_files(frame, panes, &mut layout),
            Screen::Panes => titles = self.draw_panes(frame, body, &mut layout),
            Screen::Herd => self.draw_herd(frame, panes, &mut layout),
            Screen::Fleet => self.draw_fleet(frame, panes, &mut layout),
        }
        // After the panes: drawing one is what finishes a drag or finds a link, and says so.
        let passing = match titles.is_empty() {
            true => self.draw_title(frame, strip, None, &mut layout),
            false => self.draw_titles(frame, body, &titles, &mut layout),
        };
        self.draw_rules(frame.buffer_mut(), body, &titles, &layout);
        self.draw_borrowed(frame, self.copy_dodge(borrowed, panes), passing);
        let modal = Rect {
            height: panes.height.saturating_sub(1),
            ..panes
        };
        self.draw_docker(modal, frame.buffer_mut());
        self.draw_host(modal, frame.buffer_mut());
        self.draw_sheet(modal, frame.buffer_mut());
        self.draw_new(modal, frame.buffer_mut());
        if self.keybinds {
            self.draw_keybinds(frame, area);
        }
        let overlay = self.draw_overlay(modal, body, frame.buffer_mut());
        let admin = self.draw_admin(area, frame.buffer_mut());
        layout.admin = admin.is_some();
        layout.menu = self
            .manage
            .render(frame.buffer_mut(), panes, &t)
            .or(admin)
            .or(overlay);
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
            let note = self.searches.note();
            let everywhere = self.searches.everywhere();
            layout.switcher =
                self.switcher
                    .render(frame.buffer_mut(), area, &items, note.as_deref(), everywhere, &t);
        }
        t.settle(frame.buffer_mut());
        if self.graphics.end() {
            self.images.clear();
            self.graphics.clear();
            self.wipe = true;
        }
        let _ = self.graphics.flush(&mut std::io::stdout().lock());
        self.layout = layout;
    }

    fn draw_sidebar(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        // The line down the edge of a sidebar beside the panes is theirs too.
        layout.sidebar = area;
        let area = match layout.edge {
            Some(edge) => Rect {
                width: area.width - edge.width,
                ..area
            },
            None => area,
        };
        let area = self.draw_filters(frame, area, &mut layout.filters);
        let area = self.draw_news(frame, area, layout);
        let rows = self.rows();
        let height = area.height as usize;
        let selected = matches!(self.router.mode(), Mode::Navigate).then_some(self.pick);
        let top = self.sidebar_view(rows.len(), height, selected);
        Sidebar {
            rows: &rows,
            theme: &self.options.theme,
            selected,
            focused: self.focused(),
            top,
        }
        .render(area, frame.buffer_mut());
        for (row, rect) in rows.iter().skip(top).take(height).zip(rows_of(area, 0, height)) {
            match row {
                sidebar::Row::Header(_) => {
                    let at = sidebar::switch(rect.width);
                    layout.order = Some(Rect {
                        x: rect.x + at.start,
                        width: at.end - at.start,
                        ..rect
                    });
                    let find = sidebar::FIND.len() as u16;
                    layout.goto = Some(Rect {
                        x: rect.right().saturating_sub(find),
                        width: find.min(rect.width),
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
    }

    /// Answers each box's title: whose it is, and the row it is on.
    fn draw_panes(&mut self, frame: &mut Frame, body: Rect, layout: &mut Layout) -> Vec<Title> {
        let under = |rect: Rect| Rect {
            y: rect.y + rect.height.min(1),
            height: rect.height.saturating_sub(1),
            ..rect
        };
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
                .render(under(body), frame.buffer_mut());
            return Vec::new();
        }
        let boxes = match self.tiling.cramped(body, &shape, LEAST_BOX) {
            true => {
                let shown = self
                    .focus
                    .clone()
                    .filter(|f| mosaic.contains(f))
                    .unwrap_or_else(|| mosaic[0].clone());
                vec![(shown, body)]
            }
            false => {
                let tiles = self.tiling.lay(body, &shape);
                layout.dividers = tiles.dividers;
                mosaic.iter().cloned().zip(tiles.boxes).collect()
            }
        };
        let flat = boxes.len() < mosaic.len();
        let mut caret = None;
        let mut titles = Vec::new();
        for (pane, rect) in boxes {
            // #375: herdr's box appears only once there are two panes to separate, and here it is a
            // title and one line between neighbours, so no cell is spent twice.
            let inner = under(Rect {
                width: match rect.right() < body.right() {
                    true => rect.width.saturating_sub(1),
                    false => rect.width,
                },
                ..rect
            });
            let whole = if mosaic.len() == 1 || flat { inner } else { rect };
            if let Some(at) = self.draw_pane(frame, whole, inner, &pane, layout) {
                caret = Some(at);
            }
            titles.push(Title {
                beside: match flat {
                    true => mosaic.iter().filter(|p| **p != pane).cloned().collect(),
                    false => Vec::new(),
                },
                pane,
                row: Rect {
                    y: rect.y,
                    height: 1,
                    ..inner
                },
                rect,
            });
        }
        if let Some(at) = caret
            && !self.router.modal()
        {
            frame.set_cursor_position(at);
        }
        titles
    }

    fn draw_pane(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        inner: Rect,
        pane: &str,
        layout: &mut Layout,
    ) -> Option<ratatui::layout::Position> {
        let t = self.options.theme;
        let focused = self.focus.as_deref() == Some(pane);
        let mut placed = Placed {
            pane: pane.to_string(),
            rect: area,
            inner,
            ring: 0,
            placement: None,
        };
        let absent = self.absence(pane);
        let (detail, painted) = {
            let state = self.client.state();
            let entry = state.herd.pane(pane);
            (
                entry
                    .and_then(|e| e.detail.clone())
                    .or(absent.map(|(_, why)| why)),
                state.pane(pane).is_some_and(|p| p.painted()),
            )
        };
        Block::default()
            .style(Style::default().bg(t.bg))
            .render(inner, frame.buffer_mut());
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
        if self.view(pane) == View::Conversation && self.converses(pane) {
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
            let mut declared = {
                let swap = self.router.keys.swapping();
                self.declared
                    .lines(pane, draft, surface.width, swap.as_deref(), &t)
            };
            let sound = (Some(pane) == self.focus.as_deref())
                .then(|| self.sound_line(Rect { height: 1, ..surface }))
                .flatten()
                .map(|(line, spots)| {
                    declared.insert(0, line);
                    spots
                });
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
            layout.sound = sound.filter(|_| told > 0).map(|spots| spots.on(above.bottom()));
            let seek = self.search.words(pane).map(str::to_string);
            self.convo.seek(pane, seek.as_deref());
            let working = {
                let state = self.client.state();
                state
                    .herd
                    .pane(pane)
                    .is_some_and(|e| e.agent_status == kampr_core::provider::AgentStatus::Working)
            };
            self.convo
                .working(pane, working && self.convo.pending(pane).is_none());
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
                Some(pane) == self.focus.as_deref(),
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
            for (spot, rect) in marks.spots {
                layout.spots.push((pane.to_string(), spot, rect));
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
        frame
            .buffer_mut()
            .set_style(inner, Style::default().bg(t.ground()));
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
            self.graphics.draw(
                frame.buffer_mut(),
                &mut self.images,
                pane,
                &ring[placement.skip_history as usize..],
                Pan {
                    col: placement.pan.col,
                    row: 0,
                },
                placement.history,
            );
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
            self.graphics.draw(
                frame.buffer_mut(),
                &mut self.images,
                pane,
                held.rows(),
                Pan {
                    col: placement.pan.col,
                    row: placement.skip_grid,
                },
                placement.grid,
            );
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
                self.mouse.take_word(&surface, need.cols);
                (
                    self.mouse.copy(&surface, need.cols),
                    self.mouse.link(&surface, held.links(), need.cols),
                )
            }
            false => (None, None),
        };
        drop(state);
        self.pointed(pane, pointed.0, pointed.1);
        layout.panes.push(placed);
        caret
    }

    /// The row the pane lends back, and only to a keymap that has taken the keyboard: herdr's own
    /// habit (#374), and the one thing the operator cannot discover by looking. Everything else
    /// this client has to say is on the pane's title, where it covers nothing, unless `passing` had
    /// no room there.
    fn draw_borrowed(&self, frame: &mut Frame, area: Rect, passing: Option<Line<'static>>) {
        if area.height == 0 {
            return;
        }
        let modal = self.manage.footer().or_else(|| self.reading_footer());
        let Some(text) = modal.or_else(|| self.router.footer()) else {
            if let Some(passing) = passing {
                Paragraph::new(passing)
                    .style(Style::default().bg(self.options.theme.bar))
                    .render(area, frame.buffer_mut());
            }
            return;
        };
        let t = self.options.theme;
        Paragraph::new(Line::from(Span::styled(
            format!(" {text}"),
            Style::default()
                .fg(t.on_accent)
                .bg(t.accent)
                .add_modifier(Modifier::BOLD),
        )))
        .style(Style::default().bg(t.accent))
        .render(area, frame.buffer_mut());
    }

    /// **Sized to the terminal and scrollable.** It used to be `rows + 2` clamped to the screen
    /// with no way to move it, so on a short terminal the tail was cut and unreachable — which is
    /// the half a first-time reader most needs.
    fn draw_keybinds(&mut self, frame: &mut Frame, area: Rect) {
        let t = self.options.theme;
        let manage = self.writes() && self.client.state().caps().manage;
        let keys = &self.router.keys;
        let mut lines: Vec<Line> = Vec::new();
        for section in crate::help(manage) {
            if !lines.is_empty() {
                lines.push(Line::default());
            }
            lines.push(Line::from(Span::styled(
                format!(" {} ", keys.fill(section.title)),
                Style::default()
                    .fg(t.on_accent)
                    .bg(t.accent)
                    .add_modifier(Modifier::BOLD),
            )));
            for (bind, what) in section.rows {
                lines.push(Line::from(vec![
                    Span::styled(format!(" {:<28}", keys.fill(bind)), Style::default().fg(t.accent)),
                    Span::styled(keys.fill(what), Style::default().fg(t.text)),
                ]));
            }
        }
        for (title, problems) in [
            (
                " tui.toml holds what could not be read, and it is left as it is ",
                &self.prefs.problems,
            ),
            (
                " [keys] in tui.toml asked for what could not be done ",
                &keys.problems,
            ),
        ] {
            if problems.is_empty() {
                continue;
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                title,
                Style::default().fg(t.on_accent).bg(t.blocked),
            )));
            lines.extend(
                problems.iter().map(|problem| {
                    Line::from(Span::styled(format!(" {problem}"), Style::default().fg(t.text)))
                }),
            );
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
            format!(" {}", keys.fill(crate::HELP_HEAD)),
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

pub(super) fn label(entry: &PaneEntry) -> String {
    let name = sidebar::name(entry);
    match crate::program::note(entry) {
        Some(note) => format!("{name} · {note}"),
        None => name,
    }
}
