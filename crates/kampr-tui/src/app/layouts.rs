//! The mosaic kept between launches, and the ones kept by name. Both are this desk's: the web keeps
//! its own on its device and there is no op for either.

use super::overlay::Overlay;
use super::{App, Screen};
use crate::layouts::{Layout, Row, Sheet, Took};
use std::time::{Duration, Instant};

/// How long a mosaic holds still before it is written: a divider being dragged is a change a cell.
const SETTLED: Duration = Duration::from_millis(500);

#[derive(PartialEq)]
enum Standing {
    Here,
    /// Its machine is there without it.
    Closed,
    Away,
}

impl App {
    fn standing_of(&self, pane: &str) -> Standing {
        let state = self.client.state();
        if state.herd.pane(pane).is_some() {
            return Standing::Here;
        }
        let node = pane.split('/').next().unwrap_or_default();
        match state.herd.node(node).is_some_and(|n| n.is_serving()) {
            true => Standing::Closed,
            false => Standing::Away,
        }
    }

    /// What a pane of the mosaic that is not in the herd was called, and why there is no picture.
    pub(super) fn absence(&self, pane: &str) -> Option<(String, String)> {
        if !self.pinned.iter().any(|p| p == pane) || self.standing_of(pane) == Standing::Here {
            return None;
        }
        let node = pane.split('/').next().unwrap_or_default();
        let why = match self.client.state().herd.node(node) {
            Some(node) if node.is_serving() => "this pane has closed".to_string(),
            Some(node) => format!("{} is offline", node.name),
            None => "its machine is not in this herd".to_string(),
        };
        Some((self.called(pane), why))
    }

    fn called(&self, pane: &str) -> String {
        if let Some(entry) = self.client.state().herd.pane(pane) {
            return super::chrome::label(entry);
        }
        let origin = self.origin();
        let kept = self.prefs.layouts.get(&origin).into_iter().flatten();
        self.prefs
            .mosaic
            .get(&origin)
            .into_iter()
            .chain(kept)
            .find_map(|layout| layout.called(pane))
            .unwrap_or(pane)
            .to_string()
    }

    fn on_the_screen(&mut self) -> Option<Layout> {
        let zoomed = std::mem::take(&mut self.zoomed);
        let (panes, shape, tab) = (self.mosaic(), self.shape().1, !self.pinning());
        self.zoomed = zoomed;
        (!panes.is_empty()).then(|| Layout {
            name: String::new(),
            names: panes.iter().map(|p| self.called(p)).collect(),
            panes,
            tab,
            arrange: self.tiling.arrange,
            sizes: self.tiling.sizes(&shape),
            focus: self.focus.clone(),
        })
    }

    pub(super) fn mosaic_moved(&mut self) {
        self.moved = Some(Instant::now());
    }

    pub(super) fn settle_mosaic(&mut self) {
        if self.moved.is_some_and(|at| self.quit || at.elapsed() >= SETTLED) {
            self.moved = None;
            self.keep_mosaic();
        }
    }

    pub(super) fn keep_mosaic(&mut self) {
        let Some(now) = self.on_the_screen() else { return };
        if self.resuming.is_some() || (now.tab && !self.pinned.is_empty()) {
            return;
        }
        let origin = self.origin();
        let plain = now.tab && now.sizes.is_empty() && now.arrange == Default::default();
        match plain {
            true => self.prefs.mosaic.remove(&origin),
            false => self.prefs.mosaic.insert(origin, now),
        };
        self.keep_prefs();
    }

    /// Once the herd is known: before that every pane of it would read as closed.
    pub(super) fn resume_mosaic(&mut self) {
        if !self.client.state().herd.known {
            return;
        }
        let Some(kept) = self.resuming.take() else { return };
        let focus = self.focus.clone();
        self.lay_out(&kept);
        self.focus = focus;
    }

    /// Puts a layout's panes in place, focused on one of them, leaving out those that have closed.
    /// False when none of it is there to look at.
    fn lay_out(&mut self, layout: &Layout) -> bool {
        self.tiling.arrange = layout.arrange;
        let there: Vec<String> = layout
            .panes
            .iter()
            .filter(|p| self.standing_of(p) != Standing::Closed)
            .cloned()
            .collect();
        let whole = there.len() == layout.panes.len();
        let here = |p: &&String| self.standing_of(p) == Standing::Here;
        let focus = layout.focus.iter().chain(&there).find(here).cloned();
        self.pinned = match layout.tab || there.len() < 2 {
            true => Vec::new(),
            false => there,
        };
        let Some(focus) = focus else { return false };
        self.focus = Some(focus);
        self.zoomed = false;
        if whole {
            let shape = self.shape().1;
            self.tiling.resized(&shape, &layout.sizes);
        }
        true
    }

    /// A pane of the mosaic that closed leaves it; one whose machine went away keeps its place.
    pub(super) fn prune_mosaic(&mut self) {
        let closed: Vec<String> = self
            .pinned
            .iter()
            .filter(|p| self.standing_of(p) == Standing::Closed)
            .cloned()
            .collect();
        if closed.is_empty() {
            return;
        }
        self.pinned.retain(|p| !closed.contains(p));
        if self.pinned.len() < 2 {
            self.pinned.clear();
        }
        self.mosaic_moved();
    }

    fn kept_layouts(&self) -> &[Layout] {
        self.prefs
            .layouts
            .get(&self.origin())
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn open_layouts(&mut self) {
        if let Some(dir) = self.remembered.clone() {
            self.prefs.reread_layouts(&dir);
        }
        self.overlay = Some(Overlay::Layouts(Sheet::new(self.kept_layouts().len())));
    }

    pub(super) fn layout_rows(&self) -> Vec<Row> {
        self.kept_layouts()
            .iter()
            .map(|layout| {
                let count = |want: Standing| {
                    layout
                        .panes
                        .iter()
                        .filter(|p| self.standing_of(p) == want)
                        .count()
                };
                let (closed, away) = (count(Standing::Closed), count(Standing::Away));
                let how = match (layout.tab, layout.panes.len()) {
                    (true, _) => "one tab",
                    (_, 1) => "",
                    _ => layout.arrange.name(),
                };
                let mut about = vec![panes(layout.panes.len())];
                about.extend((!how.is_empty()).then(|| how.to_string()));
                about.extend((closed > 0).then(|| format!("{closed} closed")));
                about.extend((away > 0).then(|| format!("{away} away")));
                Row {
                    name: layout.name.clone(),
                    about: about.join(" · "),
                }
            })
            .collect()
    }

    pub(super) fn layouts_took(&mut self, sheet: Sheet, took: Took) {
        let origin = self.origin();
        match took {
            Took::Close => return,
            Took::Open(i) => {
                let layout = self.kept_layouts()[i].clone();
                self.open_layout(&layout);
                return;
            }
            Took::Stay => {}
            Took::Save(name) => {
                self.save_layout(name);
                return;
            }
            Took::Rename(i, name) => {
                let kept = self.prefs.layouts.entry(origin).or_default();
                match kept.iter().enumerate().any(|(at, l)| at != i && l.name == name) {
                    true => self.note(format!("there is already a layout called {name}")),
                    false => {
                        kept[i].name = name;
                        self.keep_prefs();
                    }
                }
            }
            Took::Delete(i) => {
                let kept = self.prefs.layouts.entry(origin.clone()).or_default();
                let gone = kept.remove(i);
                if kept.is_empty() {
                    self.prefs.layouts.remove(&origin);
                }
                self.keep_prefs();
                self.note(format!("deleted {} · its panes are untouched", gone.name));
            }
        }
        self.overlay = Some(Overlay::Layouts(sheet));
    }

    fn save_layout(&mut self, name: String) {
        let Some(mut now) = self.on_the_screen() else {
            self.note("there is nothing on screen to save");
            return;
        };
        now.name = name;
        self.note(format!("saved {} · {}", now.name, panes(now.panes.len())));
        let kept = self.prefs.layouts.entry(self.origin()).or_default();
        match kept.iter_mut().find(|layout| layout.name == now.name) {
            Some(layout) => *layout = now,
            None => kept.push(now),
        }
        self.keep_prefs();
    }

    fn open_layout(&mut self, layout: &Layout) {
        let missing = |want: Standing| -> Vec<String> {
            layout
                .panes
                .iter()
                .filter(|p| self.standing_of(p) == want)
                .map(|p| layout.called(p).unwrap_or(p).to_string())
                .collect()
        };
        let (closed, away) = (missing(Standing::Closed), missing(Standing::Away));
        if closed.len() + away.len() == layout.panes.len() {
            self.note(match away.is_empty() {
                true => format!("every pane of {} has closed", layout.name),
                false => format!("nothing of {} is there · its machine is offline", layout.name),
            });
            return;
        }
        let before = self.focus.take();
        self.lay_out(layout);
        if let Some(pane) = std::mem::replace(&mut self.focus, before) {
            self.focus(pane);
        }
        self.sync_watches();
        self.open(Screen::Panes);
        self.mosaic_moved();
        let mut said = vec![layout.name.clone()];
        said.extend((!closed.is_empty()).then(|| format!("closed since: {}", closed.join(", "))));
        said.extend((!away.is_empty()).then(|| format!("offline: {}", away.join(", "))));
        self.note(said.join(" · "));
    }
}

fn panes(count: usize) -> String {
    match count {
        1 => "1 pane".into(),
        n => format!("{n} panes"),
    }
}
