//! A key as the terminal's own loop gives it: to a screen drawn since whatever came before it.

use crossterm::event::KeyEvent;
use kampr_tui::app::App;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

pub trait Press {
    fn press(&mut self, key: KeyEvent);
}

impl Press for App {
    fn press(&mut self, key: KeyEvent) {
        let last = self.layout.footer;
        let (width, height) = match last.is_empty() {
            true => (120, 40),
            false => (last.right(), last.bottom()),
        };
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
        terminal.draw(|frame| self.draw(frame)).expect("a frame");
        self.key(key);
    }
}
