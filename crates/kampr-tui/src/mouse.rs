//! W5 — the client's own hit testing, a selection, and a per-pane passthrough toggle.
//!
//! Nothing here reaches the wire and nothing reaches `kampr-term`: herdr's observe frames carry
//! no mouse mode and no other surface on its socket does either (#292), so *asked* can only ever
//! mean the operator asked.

use crate::app::{Layout, Placed};
use crate::mosaic::{Axis, Divider};
use crate::render::grid;
use crate::token;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::Role;
use kampr_core::{MouseTracking, PaneModes};
use kampr_term::Cell;
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// The right half of a double-width glyph (#210). Hit testing and selection ends resolve to the
/// lead or they are a glyph out.
const TAIL: char = '\0';

/// SGR 1006 button numbers: 0 is the left button, 2 is the right one, and 32 is the bit that
/// makes a report a motion rather than a press.
const LEFT: u8 = 0;
const RIGHT: u8 = 2;
const MOTION: u8 = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    None,
    Focus(String),
    Tab(String),
    /// The sidebar header's sessions/machines switch.
    Order,
    /// The sidebar header's way into the go-to box.
    Goto,
    /// The line at the foot of the sidebar.
    News,
    Automations,
    /// The sidebar's offer to pair with this machine's hub.
    Pair,
    /// A row of the `prefix g` box.
    Go(crate::switcher::Pick),
    /// A press outside the `prefix g` box or a menu, which closes it and does nothing else.
    Dismiss,
    /// A row of the menu that is up.
    Choose(usize),
    OpenHerd,
    /// The strip's `+`.
    New,
    /// A command the fleet board remembers.
    Kept(String),
    /// The strip's button for a sidebar that is not beside the pane.
    Drawer,
    /// The strip's terminal/conversation switch.
    Swap,
    Answer {
        pane: String,
        key: String,
        id: Option<String>,
    },
    Submit {
        pane: String,
        id: Option<String>,
    },
    Hooks {
        pane: String,
        act: crate::convo::Hooking,
    },
    /// An attachment this terminal will not draw inline, asked for as a file.
    Save {
        pane: String,
        id: String,
    },
    /// Something in a transcript that opens, folds or copies.
    Touch {
        pane: String,
        spot: crate::convo::Spot,
    },
    /// The row of the recording being played.
    Sound(crate::sound::Knob),
    /// SGR 1006 with 1002 drag reporting, as `text`, and only for a pane the operator armed.
    Passthrough {
        pane: String,
        text: String,
    },
    /// The wheel over a pane the operator armed: `text` where its program hears reports, and what
    /// [`Click::Wheel`] does where it does not.
    ArmedWheel {
        pane: String,
        up: bool,
        cell: (u16, u16),
        text: String,
    },
    /// The right button over something kampr draws: the manage menu for whatever is under the
    /// pointer, which is not necessarily what has the focus.
    Menu(Menu),
    /// The wheel over something kampr draws rather than something a pane does. `None` is the
    /// sidebar; a pane is its own scrollback or its own transcript, whichever it is showing.
    ///
    /// **Not gated on passthrough.** The wheel used to resolve through `driving`, which is armed
    /// per pane and off by default (#292/#297), so on a client where nothing had been armed —
    /// which is every client, until the operator asks — scrolling the wheel did nothing at all.
    /// Arming a pane is about what the *pane's program* sees; kampr's own surfaces scroll either
    /// way.
    Wheel {
        pane: Option<String>,
        up: bool,
        /// The live cell under the pointer, which a program that takes the wheel is told.
        cell: Option<(u16, u16)>,
    },
    /// A divider between two mosaic boxes, dragged so its second half starts at `to`.
    Divide {
        divider: Divider,
        to: u16,
    },
    /// The sidebar's edge, dragged to `width`; `done` once the button is up.
    Edge {
        width: u16,
        done: bool,
    },
    Sidebar(crate::sidebar::Hit),
    /// A chip above the sidebar: the term it takes off, or the whole focus.
    Unfilter(Option<String>),
    /// A port on a machine, pressed on the top row.
    Port(String, u16),
    Files(u16, u16),
    /// The same press moved to another row, still down.
    FilesDrag(u16),
    FilesWheel(bool),
}

/// What a press on a boundary took hold of, and how far from the boundary itself it landed, so
/// the boundary moves with the pointer rather than jumping to it.
#[derive(Debug, Clone, Copy)]
enum Grip {
    Divider(Divider, i32),
    Edge(i32),
    /// The file browser, on this row.
    Files(u16),
}

/// What a right-click was over, named as the thing rather than as the place: a pane, the tab
/// whose strip was clicked, or a sidebar row — which is the "spaces" list, so its menu is the
/// workspace's, whether the row drawn there was a workspace or one of its panes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Menu {
    Pane(String),
    Tab(String),
    Space(String),
}

/// Surface coordinates, `(col, row)`, of the two ends the operator dragged between.
///
/// The **surface** is the pane's ring followed by its live grid — one continuous thing, the way
/// [`crate::render::fit::place`] lays it out — so a selection that starts in scrollback and ends
/// on the live viewport is one range rather than two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub pane: String,
    pub from: (u16, u16),
    pub to: (u16, u16),
    pub block: bool,
}

/// An OSC 8 URI is a harness-declared one; a bare URL found in cell text is not, and the two are
/// separate variants so a client can offer the second rather than follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Declared(String),
    Detected(String),
}

#[derive(Debug, Default)]
pub struct Mouse {
    armed: HashSet<String>,
    focus: Option<String>,
    drag: Option<Selection>,
    done: Option<Selection>,
    /// A finished drag stays here to be painted after its text has been taken, because the
    /// highlight is what says what was copied.
    copied: bool,
    at: Option<(String, u16, u16)>,
    reported: Option<(u16, u16)>,
    grip: Option<Grip>,
    /// The last press on a pane's surface, and how many have landed there in a row.
    clicks: Option<Clicks>,
    /// A double click waiting for the surface it was made on, to say what is under it.
    word: Option<Clicks>,
}

/// Presses closer together than this on one cell are one gesture.
const AGAIN: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
struct Clicks {
    pane: String,
    cell: (u16, u16),
    count: usize,
    last: Instant,
}

impl Mouse {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the terminal's own mouse reporting should be turned on at all. Kampr's chrome is
    /// clickable whatever any pane is doing, so this is unconditional.
    pub fn capture(&self) -> bool {
        true
    }

    pub fn hit(&mut self, event: MouseEvent, layout: &Layout, role: Role) -> Click {
        let at = (event.column, event.row);
        if layout.admin {
            return match event.kind {
                MouseEventKind::Down(MouseButton::Left) => self.press(at, false, layout, role),
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => Click::Wheel {
                    pane: None,
                    up: event.kind == MouseEventKind::ScrollUp,
                    cell: None,
                },
                _ => Click::None,
            };
        }
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.press(at, event.modifiers.contains(KeyModifiers::ALT), layout, role)
            }
            MouseEventKind::Drag(MouseButton::Left) => self.extend(at, layout, role),
            MouseEventKind::Up(MouseButton::Left) => self.release(at, layout, role),
            MouseEventKind::Down(MouseButton::Right) => self.menu(at, layout, role),
            MouseEventKind::Drag(MouseButton::Right) => self.dragging(at, MOTION + RIGHT, layout, role),
            MouseEventKind::Up(MouseButton::Right) => self.lifted(at, RIGHT, layout, role),
            MouseEventKind::ScrollUp => self.wheel(at, true, layout, role),
            MouseEventKind::ScrollDown => self.wheel(at, false, layout, role),
            _ => Click::None,
        }
    }

    fn press(&mut self, at: (u16, u16), block: bool, layout: &Layout, role: Role) -> Click {
        self.drag = None;
        self.done = None;
        self.reported = None;
        self.at = None;
        self.grip = None;
        if let Some((popup, rows)) = &layout.switcher {
            return match rows.iter().find(|(rect, _)| inside(*rect, at)) {
                Some((_, to)) => Click::Go(to.clone()),
                None if inside(*popup, at) => Click::None,
                None => Click::Dismiss,
            };
        }
        if let Some((popup, rows)) = &layout.menu {
            return match rows.iter().position(|rect| inside(*rect, at)) {
                Some(i) => Click::Choose(i),
                None if inside(*popup, at) => Click::None,
                None => Click::Dismiss,
            };
        }
        // Before the tabs: a strip too narrow for all of them is clipped under it.
        if layout.add.is_some_and(|rect| inside(rect, at)) {
            return Click::New;
        }
        if layout.drawer.is_some_and(|rect| inside(rect, at)) {
            return Click::Drawer;
        }
        if layout.swap.is_some_and(|rect| inside(rect, at)) {
            return Click::Swap;
        }
        if let Some((node, port, _)) = layout.ports.iter().find(|(.., rect)| inside(*rect, at)) {
            return Click::Port(node.clone(), *port);
        }
        if let Some(tab) = pick(&layout.tabs, at) {
            return Click::Tab(tab);
        }
        if let Some(pane) = pick(&layout.beside, at) {
            return Click::Focus(pane);
        }
        // A border is part of the pane's rect, so a boundary is asked before the pane is.
        if let Some(divider) = layout.dividers.iter().find(|d| inside(d.grip, at)) {
            self.grip = Some(Grip::Divider(
                *divider,
                along(divider.axis, at) as i32 - divider.at as i32,
            ));
            return Click::None;
        }
        if let Some(edge) = layout.edge.filter(|edge| inside(*edge, at)) {
            self.grip = Some(Grip::Edge(at.0 as i32 - edge.right() as i32));
            return Click::None;
        }
        // The chips sit inside a pane's own rectangle, so they are asked before it is.
        for chips in &layout.chips {
            match self.answer(chips, at, role) {
                Click::None => {}
                answered => return answered,
            }
        }
        if role.writes()
            && let Some((pane, choice, _)) = layout.hooks.iter().find(|(_, _, rect)| inside(*rect, at))
        {
            return Click::Hooks {
                pane: pane.clone(),
                act: choice.act,
            };
        }
        if let Some((pane, id)) = pick_attachment(&layout.attachments, at) {
            return Click::Save { pane, id };
        }
        if let Some((pane, spot, _)) = layout.spots.iter().find(|(_, _, rect)| inside(*rect, at)) {
            return Click::Touch {
                pane: pane.clone(),
                spot: spot.clone(),
            };
        }
        if let Some(knob) = layout.sound.and_then(|row| row.knob(at)) {
            return Click::Sound(knob);
        }
        if layout.files.is_some_and(|rect| inside(rect, at)) {
            self.grip = Some(Grip::Files(at.1));
            return Click::Files(at.0, at.1);
        }
        if let Some(placed) = layout.panes.iter().find(|p| inside(p.rect, at)) {
            let pane = placed.pane.clone();
            let arriving = self.focus.as_deref() != Some(pane.as_str());
            if arriving {
                self.focus = Some(pane.clone());
            }
            if self.sends(&pane, role) {
                let Some(cell) = live_cell(placed, at) else {
                    return focus(arriving, pane);
                };
                // The click that focuses a pane is not the click that drives it: a pane the
                // mouse was not already on gets the focus and nothing else, so arriving from
                // another pane can never put a byte into this one.
                if arriving {
                    return Click::Focus(pane);
                }
                self.reported = Some(cell);
                return Click::Passthrough {
                    pane,
                    text: sgr(LEFT, cell, true),
                };
            }
            let Some(cell) = surface_cell(placed, at) else {
                return focus(arriving, pane);
            };
            if self.again(&pane, cell) {
                return focus(arriving, pane);
            }
            self.at = Some((pane.clone(), cell.0, cell.1));
            self.drag = Some(Selection {
                pane: pane.clone(),
                from: cell,
                to: cell,
                block,
            });
            return focus(arriving, pane);
        }
        if let Some(pane) = pick(&layout.herd, at) {
            return Click::Focus(pane);
        }
        if let Some(id) = pick(&layout.kept, at) {
            return Click::Kept(id);
        }
        if let Some((term, _)) = layout.filters.iter().find(|(_, rect)| inside(*rect, at)) {
            return Click::Unfilter(term.clone());
        }
        if layout.order.is_some_and(|rect| inside(rect, at)) {
            return Click::Order;
        }
        if layout.goto.is_some_and(|rect| inside(rect, at)) {
            return Click::Goto;
        }
        if layout.autos.is_some_and(|rect| inside(rect, at)) {
            return Click::Automations;
        }
        if layout.news.is_some_and(|rect| inside(rect, at)) {
            return Click::News;
        }
        if layout.pair.is_some_and(|rect| inside(rect, at)) {
            return Click::Pair;
        }
        if let Some(pane) = pick_row(&layout.rows, at) {
            return Click::Focus(pane);
        }
        if let Some((hit, _)) = layout.hits.iter().find(|(_, rect)| inside(*rect, at)) {
            return Click::Sidebar(hit.clone());
        }
        match inside(layout.sidebar, at) && at.1 == layout.sidebar.y {
            true => Click::OpenHerd,
            false => Click::None,
        }
    }

    /// Counts a press, and holds a second or later one on the same cell for [`Self::take_word`].
    fn again(&mut self, pane: &str, cell: (u16, u16)) -> bool {
        let now = Instant::now();
        let before = self
            .clicks
            .take()
            .filter(|c| c.pane == pane && c.cell == cell && now - c.last < AGAIN);
        let clicks = Clicks {
            pane: pane.to_string(),
            cell,
            count: before.map_or(1, |c| c.count + 1),
            last: now,
        };
        self.word = (clicks.count > 1).then(|| clicks.clone());
        self.clicks = Some(clicks);
        self.word.is_some()
    }

    /// Selects what a double click landed on, and one step wider for each click after it. The
    /// selection is then a finished drag's: [`Self::copy`] takes its text.
    pub fn take_word<R: AsRef<[Cell]>>(&mut self, rows: &[R], cols: u16) {
        let Some(clicks) = self.word.take() else { return };
        let (col, row) = (lead(rows, clicks.cell.1, clicks.cell.0), clicks.cell.1);
        let (line, cells) = line_through(rows, cols, row);
        let Some(tokens) = cells
            .iter()
            .position(|cell| *cell == (col, row))
            .and_then(|offset| token::at(&line, offset))
        else {
            return;
        };
        let step = &tokens.steps[(tokens.best + clicks.count - 2).min(tokens.steps.len() - 1)];
        let (from, mut to) = (cells[step.start], cells[step.end - 1]);
        let row = rows.get(to.1 as usize).map(AsRef::as_ref);
        if row
            .and_then(|r| r.get(to.0 as usize + 1))
            .is_some_and(|c| c.ch == TAIL)
        {
            to.0 += 1;
        }
        self.copied = false;
        self.done = Some(Selection {
            pane: clicks.pane,
            from,
            to,
            block: false,
        });
    }

    fn extend(&mut self, at: (u16, u16), layout: &Layout, role: Role) -> Click {
        if let Some(Grip::Files(row)) = self.grip {
            if row == at.1 {
                return Click::None;
            }
            self.grip = Some(Grip::Files(at.1));
            return Click::FilesDrag(at.1);
        }
        if let Some(grip) = self.grip {
            return held(grip, at, layout, false);
        }
        if let Some(drag) = self.drag.as_mut() {
            if let Some(placed) = layout.panes.iter().find(|p| inside(p.rect, at))
                && placed.pane == drag.pane
                && let Some(cell) = surface_cell(placed, at)
            {
                drag.to = cell;
            }
            return Click::None;
        }
        // 1002, not 1003: motion is reported when it crosses into another cell and while a
        // button is down, which is what every mouse-aware program of the last decade asked for.
        self.dragging(at, MOTION + LEFT, layout, role)
    }

    fn release(&mut self, at: (u16, u16), layout: &Layout, role: Role) -> Click {
        if let Some(grip) = self.grip.take() {
            return held(grip, at, layout, true);
        }
        if let Some(mut drag) = self.drag.take() {
            if let Some(placed) = layout.panes.iter().find(|p| inside(p.rect, at))
                && placed.pane == drag.pane
                && let Some(cell) = surface_cell(placed, at)
            {
                drag.to = cell;
            }
            if drag.from != drag.to {
                // A drag is not a click: the cell it started on must not also resolve a link.
                self.at = None;
                self.copied = false;
                self.done = Some(drag);
            }
            return Click::None;
        }
        self.lifted(at, LEFT, layout, role)
    }

    fn wheel(&mut self, at: (u16, u16), up: bool, layout: &Layout, role: Role) -> Click {
        if layout.files.is_some_and(|rect| inside(rect, at)) {
            return Click::FilesWheel(up);
        }
        if let Some((pane, cell)) = self.driving(at, layout, role) {
            let button = if up { 64 } else { 65 };
            return Click::ArmedWheel {
                pane,
                up,
                cell,
                text: sgr(button, cell, true),
            };
        }
        // The pointer names the pane, not the focus: a mosaic has more than one on screen and the
        // wheel is the one gesture that says which without also claiming it.
        if let Some(placed) = layout.panes.iter().find(|p| inside(p.rect, at)) {
            return Click::Wheel {
                pane: Some(placed.pane.clone()),
                up,
                cell: live_cell(placed, at),
            };
        }
        match inside(layout.sidebar, at) {
            true => Click::Wheel {
                pane: None,
                up,
                cell: None,
            },
            false => Click::None,
        }
    }

    /// The right button, which is kampr's own — **except over a pane the operator armed**.
    ///
    /// Passthrough is off by default and armed per pane by hand (#292/#297), so arming one is the
    /// operator saying that pane's program drives the mouse. A program with a right-button menu
    /// of its own — an editor, a file manager — would be unreachable for as long as its pane was
    /// armed if this client took the button first, and there would be nothing to press to get it
    /// back. Disarming with `prefix m` is the way to this menu, and `prefix shift+n` reaches the
    /// same rows from the keyboard without disarming anything.
    fn menu(&mut self, at: (u16, u16), layout: &Layout, role: Role) -> Click {
        if let Some(tab) = pick(&layout.tabs, at) {
            return Click::Menu(Menu::Tab(tab));
        }
        if let Some(placed) = layout.panes.iter().find(|p| inside(p.rect, at)) {
            let pane = placed.pane.clone();
            if !self.sends(&pane, role) {
                return Click::Menu(Menu::Pane(pane));
            }
            // Arriving is spent focusing, the same rule the left button follows: a pane the mouse
            // was not already on can never be sent a report by the click that reaches it.
            if self.focus.as_deref() != Some(pane.as_str()) {
                self.focus = Some(pane.clone());
                return Click::Focus(pane);
            }
            let Some(cell) = live_cell(placed, at) else {
                return Click::None;
            };
            self.reported = Some(cell);
            return Click::Passthrough {
                pane,
                text: sgr(RIGHT, cell, true),
            };
        }
        if let Some(pane) = pick(&layout.herd, at) {
            return Click::Menu(Menu::Pane(pane));
        }
        match pick_row(&layout.rows, at) {
            Some(pane) => Click::Menu(Menu::Space(pane)),
            None => Click::None,
        }
    }

    fn dragging(&mut self, at: (u16, u16), button: u8, layout: &Layout, role: Role) -> Click {
        let Some((pane, cell)) = self.driving(at, layout, role) else {
            return Click::None;
        };
        if self.reported == Some(cell) {
            return Click::None;
        }
        self.reported = Some(cell);
        Click::Passthrough {
            pane,
            text: sgr(button, cell, true),
        }
    }

    fn lifted(&mut self, at: (u16, u16), button: u8, layout: &Layout, role: Role) -> Click {
        let Some((pane, cell)) = self.driving(at, layout, role) else {
            return Click::None;
        };
        self.reported = None;
        Click::Passthrough {
            pane,
            text: sgr(button, cell, false),
        }
    }

    fn driving(&self, at: (u16, u16), layout: &Layout, role: Role) -> Option<(String, (u16, u16))> {
        let placed = layout.panes.iter().find(|p| inside(p.rect, at))?;
        let pane = placed.pane.clone();
        let on = self.focus.as_deref() == Some(pane.as_str());
        (on && self.sends(&pane, role)).then(|| live_cell(placed, at).map(|cell| (pane, cell)))?
    }

    fn sends(&self, pane: &str, role: Role) -> bool {
        role.writes() && self.passes_through(pane)
    }

    /// Off by default, remembered per pane in `prefs`, and **offered, never flipped**: under
    /// ble.sh `pane.process_info` names only `bash` (#297), so a heuristic that failed open there
    /// would be typing into a shell.
    pub fn passes_through(&self, pane: &str) -> bool {
        self.armed.contains(pane)
    }

    pub fn set_passthrough(&mut self, pane: &str, on: bool) {
        match on {
            true => self.armed.insert(pane.to_string()),
            false => self.armed.remove(pane),
        };
    }

    pub fn footer(&self, pane: &str) -> Option<String> {
        self.passes_through(pane).then(|| "mouse → pane".to_string())
    }

    /// What is under the pointer right now, for a renderer to paint.
    pub fn selection(&self) -> Option<&Selection> {
        self.drag.as_ref().or(self.done.as_ref())
    }

    /// A selection copy mode's cursor made. It replaces a drag's the way a second drag would, and
    /// it is not copied by being finished: `y` is what copies it.
    pub fn select(&mut self, selection: Selection) {
        self.drag = None;
        self.done = Some(selection);
        self.copied = true;
    }

    pub fn deselect(&mut self) {
        self.drag = None;
        self.done = None;
    }

    /// Whether anything is waiting on this pane's surface. Assembling one costs a row of fat
    /// pointers per line of scrollback, so the draw path asks this before it builds one.
    pub fn wants(&self, pane: &str) -> bool {
        (!self.copied && self.done.as_ref().is_some_and(|s| s.pane == pane))
            || self.at.as_ref().is_some_and(|(held, _, _)| held == pane)
            || self.word.as_ref().is_some_and(|word| word.pane == pane)
    }

    /// The text of whatever is selected right now, without taking it — what `prefix [ y` copies.
    pub fn selected_text<R: AsRef<[Cell]>>(&self, rows: &[R], cols: u16) -> Option<String> {
        self.selection().map(|s| selected_text(s, rows, cols))
    }

    /// The **logical** text of a finished drag — trailing padding stripped, soft-wrapped rows
    /// joined — taken once. `rows` is the pane's surface: its ring, then its live grid.
    pub fn copy<R: AsRef<[Cell]>>(&mut self, rows: &[R], cols: u16) -> Option<String> {
        if self.copied {
            return None;
        }
        let selected = self.done.as_ref()?;
        let text = selected_text(selected, rows, cols);
        self.copied = true;
        Some(text)
    }

    /// The link under the last cell clicked, taken once. Detection runs over the *logical* line
    /// so a URL wrapped at the grid edge is not missed, and a [`Link::Detected`] is something to
    /// offer — pane output is attacker-influenceable and nothing here navigates.
    pub fn link<R: AsRef<[Cell]>>(&mut self, rows: &[R], links: &[String], cols: u16) -> Option<Link> {
        let (_, col, row) = self.at.take()?;
        let col = lead(rows, row, col);
        let cell = rows.get(row as usize)?.as_ref().get(col as usize)?;
        if let Some(id) = cell.link
            && let Some(url) = links.get(id as usize)
        {
            return Some(Link::Declared(url.clone()));
        }
        detected(rows, cols, col, row).map(Link::Detected)
    }

    /// A pending prompt's options, hit-tested against the rectangles they were drawn in. **Only
    /// a key that was offered** — the node decides whether a submit key follows, per harness, and
    /// an Enter is never synthesised (#43).
    pub fn answer(&self, chips: &crate::app::Chips, at: (u16, u16), role: Role) -> Click {
        if !role.writes() {
            return Click::None;
        }
        for (option, rect) in chips.options.iter().zip(&chips.rects) {
            if inside(*rect, at) {
                return Click::Answer {
                    pane: chips.pane.clone(),
                    key: option.key.clone(),
                    id: chips.id.clone(),
                };
            }
        }
        if chips.submit.is_some_and(|rect| inside(rect, at)) {
            return Click::Submit {
                pane: chips.pane.clone(),
                id: chips.id.clone(),
            };
        }
        Click::None
    }
}

fn focus(arriving: bool, pane: String) -> Click {
    match arriving {
        true => Click::Focus(pane),
        false => Click::None,
    }
}

/// Harnesses known to take a real wheel report, for a pane whose node cannot say what the program
/// asked for (a herdr pane, #292, #686, or an older node): Claude Code sets `?1000h` and `?1006h`
/// and scrolls its transcript on one (#388); muffit's TUI enables mouse capture and scrolls three
/// lines on one (`muffit-tui/src/keys.rs` `handle_mouse`), where an arrow recalls its composer's
/// history. Anything nobody has looked at gets alternate scroll.
const TAKES_THE_WHEEL: &[&str] = &["claude", "muffit"];

/// What a wheel notch over a pane with no ring is sent to the pane's program as, the rule the
/// phone's `PaneScroll.kt` writes down (docs/26).
///
/// **What the program asked for decides when the node said** (`modes`): a mouse mode is one SGR
/// report a notch, the alternate screen with alternate scroll on is `rows` cursor keys, and anything
/// else is nothing whatever the pane's `agent` says. A mouse mode without SGR encoding is sent
/// nothing, because its reports stop at column 223 and no program measured needs them.
///
/// **Without modes `cmd` is the gate and it fails closed**: it is null at a prompt and wherever the
/// node could not name the job, and a cursor key into a shell's line editor recalls its history
/// (#391). Otherwise alternate scroll in the *application* form, which is what moves `less`, `man`
/// and `vim` (#390), `rows` keys a notch.
pub fn handoff(
    agent: Option<&str>,
    cmd: Option<&str>,
    modes: Option<PaneModes>,
    up: bool,
    cell: (u16, u16),
    rows: u16,
) -> Option<String> {
    let report = || sgr(if up { 64 } else { 65 }, cell, true);
    let keys = || {
        match up {
            true => "\u{1b}OA",
            false => "\u{1b}OB",
        }
        .repeat(rows as usize)
    };
    match modes {
        Some(modes) if modes.mouse != MouseTracking::None => modes.mouse_sgr.then(report),
        Some(modes) => (modes.alt_screen && modes.alt_scroll).then(keys),
        None if cmd.is_none() => None,
        None if program(agent, cmd).is_some_and(|name| TAKES_THE_WHEEL.contains(&name)) => Some(report()),
        None => Some(keys()),
    }
}

/// Whether an armed pane's program is sent mouse reports: where the node reported modes, only under
/// an SGR mouse mode (docs/26); where it could not, arming is the operator's word.
pub fn hears_reports(modes: Option<PaneModes>) -> bool {
    modes.is_none_or(|modes| modes.mouse != MouseTracking::None && modes.mouse_sgr)
}

/// Programs measured to hold the alternate screen for their whole run: muffit-tui sets `?1049h`
/// before it draws anything. Claude is not one, because its classic renderer writes its turns into
/// a ring that is the conversation itself (#588).
const HOLDS_THE_SCREEN: &[&str] = &["muffit"];

/// Whether the wheel goes to the program while kampr holds a ring for the pane, the rule the web
/// client's `paneWheelBeatsTheRing` writes down: the node supersedes the ring only under a program
/// it can name, so modes it reported beat the ring, as in every terminal. With none, a program that
/// holds the screen does, and so does any job under which herdr has `hidden` the ring kampr still
/// holds: it answers no rows for as long as the alternate screen is up (#244, #293).
pub fn beats_the_ring(
    agent: Option<&str>,
    cmd: Option<&str>,
    modes: Option<PaneModes>,
    hidden: bool,
) -> bool {
    modes.is_some()
        || (hidden && cmd.is_some())
        || program(agent, cmd).is_some_and(|name| HOLDS_THE_SCREEN.contains(&name))
}

/// herdr labels no agent on a muffit TUI pane and names its job `muffit-tui` (probe #699), so the
/// command's stem stands in where the label is missing.
fn program<'a>(agent: Option<&'a str>, cmd: Option<&'a str>) -> Option<&'a str> {
    agent.or_else(|| {
        let stem = cmd?.rsplit('/').next()?;
        Some(stem.strip_suffix("-tui").unwrap_or(stem))
    })
}

fn along(axis: Axis, at: (u16, u16)) -> u16 {
    match axis {
        Axis::Across => at.0,
        Axis::Down => at.1,
    }
}

fn held(grip: Grip, at: (u16, u16), layout: &Layout, done: bool) -> Click {
    let moved = |from: u16, by: i32| (from as i32 - by).max(0) as u16;
    match grip {
        Grip::Divider(divider, by) => Click::Divide {
            divider,
            to: moved(along(divider.axis, at), by),
        },
        Grip::Edge(by) => Click::Edge {
            width: moved(at.0, by).saturating_sub(layout.sidebar.x),
            done,
        },
        Grip::Files(_) => Click::None,
    }
}

fn sgr(button: u8, cell: (u16, u16), press: bool) -> String {
    let end = match press {
        true => 'M',
        false => 'm',
    };
    format!("\u{1b}[<{button};{};{}{end}", cell.0 + 1, cell.1 + 1)
}

fn inside(rect: Rect, at: (u16, u16)) -> bool {
    rect.width > 0
        && rect.height > 0
        && at.0 >= rect.x
        && at.0 < rect.right()
        && at.1 >= rect.y
        && at.1 < rect.bottom()
}

fn pick(rects: &[(String, Rect)], at: (u16, u16)) -> Option<String> {
    rects
        .iter()
        .find(|(_, rect)| inside(*rect, at))
        .map(|(id, _)| id.clone())
}

fn pick_row(rows: &[(Option<String>, Rect)], at: (u16, u16)) -> Option<String> {
    rows.iter()
        .find(|(_, rect)| inside(*rect, at))
        .and_then(|(pane, _)| pane.clone())
}

fn pick_attachment(rects: &[(String, String, Rect)], at: (u16, u16)) -> Option<(String, String)> {
    rects
        .iter()
        .find(|(_, _, rect)| inside(*rect, at))
        .map(|(pane, id, _)| (pane.clone(), id.clone()))
}

/// The cell an SGR report names: the **live viewport's** own coordinates, which is the grid the
/// program in the pane is drawing on. A pan or a scroll moves where that grid is on screen and
/// which of its columns is at the left edge, so a report worked out of the rectangle alone names
/// the wrong cell. A click in the ring is not a cell of the viewport at all.
fn live_cell(placed: &Placed, at: (u16, u16)) -> Option<(u16, u16)> {
    let placement = placed.placement?;
    inside(placement.grid, at).then(|| {
        (
            placement.pan.col + (at.0 - placement.grid.x),
            placement.skip_grid + (at.1 - placement.grid.y),
        )
    })
}

/// The cell of the pane's whole **surface** — the ring, and then the live grid under it — which
/// is what a selection and a link resolve against.
fn surface_cell(placed: &Placed, at: (u16, u16)) -> Option<(u16, u16)> {
    let placement = placed.placement?;
    if inside(placement.grid, at) {
        return Some((
            placement.pan.col + (at.0 - placement.grid.x),
            placed.ring + placement.skip_grid + (at.1 - placement.grid.y),
        ));
    }
    inside(placement.history, at).then(|| {
        (
            placement.pan.col + (at.0 - placement.history.x),
            placement.skip_history + (at.1 - placement.history.y),
        )
    })
}

fn lead<R: AsRef<[Cell]>>(rows: &[R], row: u16, col: u16) -> u16 {
    match rows.get(row as usize).and_then(|r| r.as_ref().get(col as usize)) {
        Some(cell) if cell.ch == TAIL => col.saturating_sub(1),
        _ => col,
    }
}

fn selected_text<R: AsRef<[Cell]>>(selected: &Selection, rows: &[R], cols: u16) -> String {
    let (from, to) = (selected.from, selected.to);
    if !selected.block {
        let a = (lead(rows, from.1, from.0), from.1);
        let b = (lead(rows, to.1, to.0), to.1);
        return grid::logical(rows, a, b, cols);
    }
    let (top, bottom) = (from.1.min(to.1), from.1.max(to.1));
    let (left, right) = (from.0.min(to.0), from.0.max(to.0));
    (top..=bottom)
        .filter_map(|y| {
            let row = rows.get(y as usize)?.as_ref();
            let first = lead(rows, y, left) as usize;
            let last = lead(rows, y, right) as usize;
            let mut line = String::new();
            for cell in row.iter().take(last + 1).skip(first) {
                if cell.ch != TAIL {
                    line.push_str(&grid::text(cell, &mut [0u8; 4]));
                }
            }
            Some(line.trim_end().to_string())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rule [`grid::logical`] joins on: a row that filled its last column is the first half of
/// one logical line, not a line of its own.
fn wrapped<R: AsRef<[Cell]>>(rows: &[R], y: u16, cols: u16) -> bool {
    cols > 0
        && rows.get(y as usize).is_some_and(|row| {
            let row = row.as_ref();
            row.len() >= cols as usize && row.get(cols as usize - 1).is_some_and(|c| c.ch != ' ')
        })
}

/// The logical line through a row, a character at a time, and the cell each one is drawn in.
fn line_through<R: AsRef<[Cell]>>(rows: &[R], cols: u16, row: u16) -> (Vec<char>, Vec<(u16, u16)>) {
    let mut start = row;
    while start > 0 && wrapped(rows, start - 1, cols) {
        start -= 1;
    }
    let mut line = Vec::new();
    let mut cells = Vec::new();
    for y in start.. {
        let Some(row) = rows.get(y as usize) else { break };
        for (x, cell) in row.as_ref().iter().enumerate().filter(|(_, c)| c.ch != TAIL) {
            for c in grid::text(cell, &mut [0u8; 4]).chars() {
                line.push(c);
                cells.push((x as u16, y));
            }
        }
        if !wrapped(rows, y, cols) {
            break;
        }
    }
    (line, cells)
}

fn detected<R: AsRef<[Cell]>>(rows: &[R], cols: u16, col: u16, row: u16) -> Option<String> {
    let (line, cells) = line_through(rows, cols, row);
    let offset = cells.iter().position(|cell| *cell == (col, row))?;
    url_at(&line, offset)
}

/// A strict scheme, conservatively: a bare URL is *detected*, not declared, so anything looser
/// hands the operator a link a pane's output invented.
const SCHEMES: [&str; 2] = ["https://", "http://"];

fn url_at(line: &[char], offset: usize) -> Option<String> {
    for scheme in SCHEMES {
        let mark: Vec<char> = scheme.chars().collect();
        for start in 0..line.len() {
            if !line[start..].starts_with(&mark[..]) {
                continue;
            }
            let mut end = start + mark.len();
            while end < line.len() && !line[end].is_whitespace() && !line[end].is_control() {
                end += 1;
            }
            while end > start + mark.len()
                && matches!(
                    line[end - 1],
                    '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '\'' | '"'
                )
            {
                end -= 1;
            }
            if end == start + mark.len() || !line[start + mark.len()].is_alphanumeric() {
                continue;
            }
            if (start..end).contains(&offset) {
                return Some(line[start..end].iter().collect());
            }
        }
    }
    None
}
