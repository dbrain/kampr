use super::{App, Layout, downloads, unix_now};
use crate::files::{Ask, Files, Say};
use ratatui::Frame;
use ratatui::layout::Rect;

impl App {
    /// The focused pane's folder, or what git says of it.
    pub(super) fn browse_here(&mut self, changes: bool) {
        let at = {
            let state = self.client.state();
            let pane = self.focus.as_deref().and_then(|pane| state.herd.pane(pane));
            pane.map(|p| (p.node_id.clone(), p.cwd.clone()))
        };
        let Some((node, cwd)) = at else {
            self.note("no pane here to take a folder from");
            return;
        };
        let dir = cwd.unwrap_or_else(|| "~".into());
        self.browse(&node, if changes { Ask::Repo(dir) } else { Ask::Dir(dir) });
    }

    /// Where files are saved, in place of this desk's own downloads.
    pub fn save_in(&mut self, dir: std::path::PathBuf) {
        self.saves = Some(dir);
    }

    pub(super) fn browse(&mut self, node: &str, ask: Ask) {
        if !self.writes() {
            self.note("this device is read-only, and files are for one that may type");
            return;
        }
        let machine = {
            let state = self.client.state();
            state
                .herd
                .node(node)
                .map_or_else(|| node.to_owned(), |n| n.name.clone())
        };
        let opened = Files::open(
            &self.client,
            node,
            &machine,
            ask,
            self.prefs.files,
            self.saves.clone().unwrap_or_else(downloads),
            self.remembered.clone(),
            self.options.theme,
        );
        self.shut_drawer();
        self.shut_files();
        self.teardown();
        self.files = opened;
        self.settle_files();
    }

    /// Whatever is still being saved or sent carries on, and says so when it is done.
    pub(super) fn shut_files(&mut self) {
        let Some(files) = self.files.take() else { return };
        if files.busy() {
            self.stowed_files.push(files);
        }
        self.teardown();
    }

    pub(super) fn with_files(&mut self, act: impl FnOnce(&mut Files)) {
        if let Some(files) = self.files.as_mut() {
            act(files);
            self.settle_files();
        }
    }

    pub(super) fn tick_files(&mut self) {
        let mut said = Vec::new();
        self.stowed_files.retain_mut(|files| {
            files.tick();
            said.extend(files.says());
            files.busy()
        });
        for say in said {
            if let Say::Note(note) = say {
                self.note(note);
            }
        }
        self.with_files(Files::tick);
    }

    fn settle_files(&mut self) {
        let Some(files) = self.files.as_mut() else { return };
        let (says, closed) = (files.says(), files.closed());
        for say in says {
            match say {
                Say::Note(said) => self.note(said),
                Say::Copy { text, what } => {
                    self.clip(&text);
                    self.note(format!("copied {what}"));
                }
                Say::Ways(ways) => {
                    self.prefs.files = ways;
                    self.keep_prefs();
                }
                Say::Open(url) => self.open_link(&url, None),
                Say::Offer(url) => self.offered = Some(super::Offered { url, node: None }),
                Say::Review { pane, text } => {
                    if self.reply(&pane, &text)
                        && let Some(files) = self.files.as_mut()
                    {
                        files.review_sent();
                    }
                }
                Say::Wipe => self.teardown(),
            }
        }
        if closed {
            self.shut_files();
        }
    }

    pub(super) fn draw_files(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let Some(files) = self.files.as_mut() else { return };
        layout.files = Some(area);
        files.render(
            area,
            frame.buffer_mut(),
            &mut self.images,
            unix_now(),
            &self.options.theme,
        );
    }
}
