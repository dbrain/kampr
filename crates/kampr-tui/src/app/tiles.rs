//! The operator's hands on the mosaic: resize mode, spatial focus, and the drags that move a
//! divider or the sidebar's edge. **Kampr's own boxes, never the pane** (ADR 0002, ADR 0015):
//! nothing here sends an op.

use super::App;
use crate::keymap::{Dir, Mode};
use crate::mosaic::{Axis, Divider, Shape};
use crate::sidebar;

const STEP: i32 = 50;
const SIDEBAR_LEAST: u16 = 16;
const SIDEBAR_MOST: u16 = 80;

impl App {
    /// A width the operator dragged to may take half the screen, and the default a third.
    pub(super) fn sidebar_width(&self, screen: u16) -> u16 {
        match self.prefs.sidebar {
            Some(width) => width.clamp(SIDEBAR_LEAST, SIDEBAR_MOST).min(screen / 2),
            None => sidebar::WIDTH.min(screen / 3),
        }
    }

    pub(super) fn toggle_sidebar(&mut self) {
        match (self.layout.narrow, self.drawer()) {
            (true, true) => self.shut_drawer(),
            (true, false) => self.router.enter(Mode::Navigate),
            (false, _) => self.sidebar_open = !self.sidebar_open,
        }
    }

    /// The sidebar over the pane, on a screen too narrow for both. **Read off the mode and never
    /// kept beside it**: a way out of the navigator that forgot to shut one left the keys going to
    /// a pane the sidebar was covering.
    pub(super) fn drawer(&self) -> bool {
        self.layout.narrow && self.router.mode() == Mode::Navigate
    }

    pub(super) fn shut_drawer(&mut self) {
        if self.drawer() {
            self.router.leave();
        }
    }

    fn shown(&self) -> (Vec<String>, Shape, Option<usize>) {
        let (mosaic, shape) = self.shape();
        let at = mosaic
            .iter()
            .position(|p| Some(p.as_str()) == self.focus.as_deref());
        (mosaic, shape, at)
    }

    pub(super) fn resize(&mut self, axis: Axis, grow: bool) {
        let (shown, shape, at) = self.shown();
        let Some(at) = at.filter(|_| shown.len() > 1) else {
            self.note("there is one pane on screen — nothing to resize");
            return;
        };
        let by = if grow { STEP } else { -STEP };
        self.mosaic_moved();
        if !self.tiling.grow(&shape, at, axis, by) {
            self.note(match axis {
                Axis::Across => "nothing beside this pane to give it width",
                Axis::Down => "nothing above or below this pane to give it height",
            });
        }
    }

    pub(super) fn arrange(&mut self) {
        if self.shape().1.is_tree() {
            self.note("this tab is laid out the way its own layout has it");
            return;
        }
        self.tiling.arrange = self.tiling.arrange.next();
        self.mosaic_moved();
        self.note(format!("the mosaic is {}", self.tiling.arrange.name()));
    }

    pub(super) fn focus_toward(&mut self, dir: Dir) {
        let (shown, shape, Some(at)) = self.shown() else {
            return;
        };
        if let Some(next) = self.tiling.neighbour(&shape, at, dir) {
            self.focus(shown[next].clone());
        }
    }

    pub(super) fn divide(&mut self, divider: Divider, to: u16) {
        self.tiling.drag(&divider, to);
        self.mosaic_moved();
    }

    pub(super) fn edge(&mut self, width: u16, done: bool) {
        self.prefs.sidebar = Some(width.clamp(SIDEBAR_LEAST, SIDEBAR_MOST));
        if done {
            self.keep_prefs();
        }
    }
}
