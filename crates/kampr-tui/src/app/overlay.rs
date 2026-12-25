//! The boxes this client opens over the panes for its own settings, one at a time.

use super::App;
use crate::away::Away;
use crate::layouts::Sheet;
use crate::theme_picker::ThemePicker;
use crossterm::event::KeyEvent;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub(super) enum Overlay {
    Theme(ThemePicker),
    Layouts(Sheet),
    Away(Box<Away>),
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
            None => {}
        }
    }

    pub(super) fn overlay_dismiss(&mut self) {
        if let Some(Overlay::Theme(picker)) = self.overlay.take() {
            self.options.theme = picker.was;
        }
    }

    pub(super) fn overlay_paste(&mut self, line: &str) -> bool {
        if let Some(Overlay::Layouts(sheet)) = self.overlay.as_mut() {
            sheet.paste(line);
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
        }
    }
}
