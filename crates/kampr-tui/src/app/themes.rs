use super::App;
use super::overlay::Overlay;
use crate::theme_picker::{ThemePicker, Took};

impl App {
    pub(super) fn read_theme(&mut self) {
        let env = self.options.theme.skinned;
        if let Some(key) = &self.prefs.theme {
            match crate::theme::theme(key) {
                Some(theme) => self.options.theme = theme,
                None => self.prefs.problems.push(format!("theme: {key} is not a theme")),
            }
        }
        self.options.theme.skinned = env || self.prefs.skin;
    }

    pub(super) fn open_themes(&mut self) {
        self.overlay = Some(Overlay::Theme(ThemePicker::new(self.options.theme)));
    }

    pub(super) fn theme_took(&mut self, picker: ThemePicker, took: Took) {
        match took {
            Took::Stay => self.overlay = Some(Overlay::Theme(picker)),
            Took::Show(theme) => {
                self.options.theme = theme;
                self.overlay = Some(Overlay::Theme(picker));
            }
            Took::Keep(key) => {
                self.prefs.theme = Some(key.into());
                self.prefs.skin = self.options.theme.skinned;
                self.keep_prefs();
            }
            Took::Back => self.options.theme = picker.was,
        }
    }
}
