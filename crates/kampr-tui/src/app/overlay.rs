//! The boxes this client opens over the panes for its own settings, one at a time.

use super::App;
use crate::autos::Autos;
use crate::away::Away;
use crate::layouts::Sheet;
use crate::pulls::Pulls;
use crate::theme_picker::ThemePicker;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub(super) enum Overlay {
    Theme(ThemePicker),
    Layouts(Sheet),
    Away(Box<Away>),
    Pulls(Box<Pulls>),
    Autos(Box<Autos>),
}

impl App {
    pub(super) fn overlay_key(&mut self, key: KeyEvent) {
        match self.overlay.take() {
            Some(Overlay::Theme(mut picker)) => {
                let took = picker.key(key, self.options.theme);
                self.theme_took(picker, took);
            }
            Some(Overlay::Layouts(mut sheet)) => {
                let took = sheet.key(key, &self.layout_rows());
                self.layouts_took(sheet, took);
            }
            Some(Overlay::Away(mut away)) => {
                let took = away.key(key);
                self.away_took(away, took);
            }
            Some(Overlay::Pulls(mut pulls)) => {
                let took = pulls.key(key, &self.around_pulls());
                self.pulls_took(pulls, took);
            }
            Some(Overlay::Autos(mut page)) => {
                let took = page.key(key, &self.around_autos());
                self.autos_took(page, took);
            }
            None => {}
        }
    }

    pub(super) fn overlay_choose(&mut self, row: usize) {
        match self.overlay.take() {
            Some(Overlay::Theme(mut picker)) => {
                let took = picker.choose(row, self.options.theme);
                self.theme_took(picker, took);
            }
            Some(Overlay::Layouts(mut sheet)) => {
                let took = sheet.choose(row);
                self.layouts_took(sheet, took);
            }
            Some(Overlay::Away(mut away)) => {
                let took = away.choose(row);
                self.away_took(away, took);
            }
            Some(Overlay::Pulls(mut pulls)) => {
                let took = pulls.choose(row, self.writes());
                self.pulls_took(pulls, took);
            }
            Some(Overlay::Autos(mut page)) => {
                let took = page.choose(row, &self.around_autos());
                self.autos_took(page, took);
            }
            None => {}
        }
    }

    pub(super) fn overlay_dismiss(&mut self) {
        match self.overlay.take() {
            Some(Overlay::Theme(picker)) => self.options.theme = picker.was,
            // A click beside a half-written rule is one step back, not the loss of it.
            Some(page @ Overlay::Autos(_)) => {
                self.overlay = Some(page);
                self.overlay_key(KeyCode::Esc.into());
            }
            _ => {}
        }
    }

    pub(super) fn overlay_paste(&mut self, line: &str) -> bool {
        match self.overlay.as_mut() {
            Some(Overlay::Layouts(sheet)) => sheet.paste(line),
            Some(Overlay::Autos(page)) => page.paste(line),
            Some(Overlay::Pulls(pulls)) => pulls.paste(line),
            _ => {}
        }
        self.overlay.is_some()
    }

    /// A box over `area`, or a page that takes all of `page`.
    pub(super) fn draw_overlay(&self, area: Rect, page: Rect, buf: &mut Buffer) -> Option<(Rect, Vec<Rect>)> {
        let t = &self.options.theme;
        match self.overlay.as_ref()? {
            Overlay::Theme(picker) => Some(picker.render(area, buf, t)),
            Overlay::Layouts(sheet) => Some(sheet.render(&self.layout_rows(), area, buf, t)),
            Overlay::Away(away) => {
                let names = self.away_names();
                let decides = self.answers_approvals();
                Some(away.render(&names, decides, super::unix_now(), page, buf, t))
            }
            Overlay::Pulls(pulls) => Some(pulls.render(&self.around_pulls(), page, buf, t)),
            Overlay::Autos(autos) => Some(autos.render(&self.around_autos(), page, buf, t)),
        }
    }
}
