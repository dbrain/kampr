//! docs/30 §2 at this desk: the filters standing on it, the focus that holds until cleared, and the
//! line above the sidebar that says both.

use super::App;
use crate::filter::{self, Clause, Term};
use crate::switcher::{Item, Mark, Pick};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};

impl App {
    pub(super) fn read_standing(&mut self) {
        self.standing.clear();
        for text in &self.prefs.filters {
            match Clause::parse(text) {
                Some(clause) => self.standing.push(clause),
                None => self
                    .prefs
                    .problems
                    .push(format!("filters: {text} is not a filter term")),
            }
        }
    }

    pub(super) fn read_focus(&mut self) {
        let kept = self.prefs.focus.get(&self.origin());
        self.held = kept
            .into_iter()
            .flatten()
            .filter_map(|text| Clause::parse(text))
            .collect();
    }

    fn keep_focus(&mut self) {
        let origin = self.origin();
        let held: Vec<String> = self.held.iter().map(Clause::to_string).collect();
        match held.is_empty() {
            true => self.prefs.focus.remove(&origin),
            false => self.prefs.focus.insert(origin, held),
        };
        self.keep_prefs();
    }

    pub(super) fn in_force(&self) -> Vec<Clause> {
        self.standing.iter().chain(&self.held).cloned().collect()
    }

    pub(super) fn hold(&mut self, clauses: Vec<Clause>) {
        self.held = clauses;
        self.pick = 1;
        self.keep_focus();
    }

    pub(super) fn clear_focus(&mut self) {
        self.held.clear();
        self.keep_focus();
    }

    pub(super) fn unfilter(&mut self, term: Option<String>) {
        let Some(clause) = term.as_deref().and_then(Clause::parse) else {
            self.clear_focus();
            return;
        };
        if self.held.contains(&clause) {
            self.held.retain(|c| *c != clause);
            self.keep_focus();
        } else {
            self.unstand(&[clause]);
        }
    }

    fn stand(&mut self, clauses: &[Clause]) {
        for clause in clauses {
            if !self.standing.contains(clause) {
                self.standing.push(clause.clone());
            }
        }
        self.keep_standing();
    }

    fn unstand(&mut self, clauses: &[Clause]) {
        self.standing.retain(|c| !clauses.contains(c));
        self.keep_standing();
    }

    fn keep_standing(&mut self) {
        self.prefs.filters = self.standing.iter().map(Clause::to_string).collect();
        self.keep_prefs();
    }

    pub(super) fn go_filter(&mut self, to: Pick) {
        let parsed = |text: &str| filter::parse(text).unwrap_or_default();
        match to {
            Pick::Focus(text) => self.hold(parsed(&text)),
            Pick::Stand(text) => self.stand(&parsed(&text)),
            Pick::Unstand(text) => self.unstand(&parsed(&text)),
            _ => {}
        }
    }

    pub(super) fn focus_machine(&mut self, node: &str) {
        let name = self.client.state().herd.node(node).map(|n| n.name.to_lowercase());
        let Some(name) = name else {
            self.note("that machine has gone");
            return;
        };
        self.hold(vec![Clause {
            exclude: false,
            term: Term::Machine(name),
        }]);
    }

    pub(super) fn focus_machine_on_pick(&mut self) {
        let rows = self.rows();
        match crate::sidebar::host_of(&rows, self.pick) {
            Some((node, ..)) => self.focus_machine(&node),
            None => self.note_keys("{focus-machine} shows only the machine the navigator is on"),
        }
    }

    /// What a query of filter terms offers before the panes it picks out: the focus, and for
    /// terms that only hide, keeping them hidden on this desk or no longer.
    pub(super) fn filter_offers(&self, clauses: &[Clause]) -> Vec<Item> {
        let terms = filter::format(clauses);
        let nouns = clauses.iter().map(Clause::noun).collect::<Vec<_>>().join(" + ");
        let hides = clauses.iter().all(|c| c.exclude);
        let offer = |to, name: String, place: &str| Item {
            to,
            name,
            place: place.into(),
            mark: Mark::Filter,
            hidden: false,
        };
        let focus = match (hides, clauses.iter().any(|c| c.exclude)) {
            (true, _) => format!("Hide {nouns} for now"),
            (false, false) => format!("Focus on {nouns}"),
            (false, true) => format!("Focus on {terms}"),
        };
        let mut offers = vec![offer(Pick::Focus(terms.clone()), focus, "until cleared")];
        if hides {
            offers.push(match clauses.iter().all(|c| self.standing.contains(c)) {
                true => offer(
                    Pick::Unstand(terms),
                    format!("Stop always hiding {nouns}"),
                    "on this desk",
                ),
                false => offer(Pick::Stand(terms), format!("Always hide {nouns}"), "on this desk"),
            });
        }
        offers
    }

    /// One line above the sidebar while anything is in force, and the area left below it.
    pub(super) fn draw_filters(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        chips: &mut Vec<(Option<String>, Rect)>,
    ) -> Rect {
        if (self.standing.is_empty() && self.held.is_empty()) || area.height < 2 {
            return area;
        }
        let t = self.options.theme;
        let base = Style::default().bg(t.bar);
        let mut spans = vec![Span::styled(" ", base)];
        let mut x = area.x + 1;
        let mut chip = |spans: &mut Vec<Span<'static>>, text: String, style: Style, term: Option<String>| {
            let width = text.chars().count() as u16;
            chips.push((
                term,
                Rect {
                    x,
                    y: area.y,
                    width,
                    height: 1,
                },
            ));
            x += width + 1;
            spans.push(Span::styled(text, style));
            spans.push(Span::styled(" ", base));
        };
        for clause in &self.standing {
            chip(
                &mut spans,
                format!("{clause} ×"),
                base.fg(t.mute),
                Some(clause.to_string()),
            );
        }
        for clause in &self.held {
            let style = base.fg(t.accent_hi).add_modifier(Modifier::BOLD);
            chip(&mut spans, format!("{clause} ×"), style, Some(clause.to_string()));
        }
        if !self.held.is_empty() {
            let keys = self.router.keys.hint("{clear-focus} ").unwrap_or_default();
            chip(&mut spans, format!("{keys}clear"), base.fg(t.accent), None);
        }
        let row = Rect { height: 1, ..area };
        Paragraph::new(Line::from(spans))
            .style(base)
            .render(row, frame.buffer_mut());
        Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        }
    }
}
