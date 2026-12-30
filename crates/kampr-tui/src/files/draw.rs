use super::wire::{base, short, size};
use super::{Ask, Files, Place, Seen, Spot, Typing, Which};
use crate::image::Images;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::borrow::Cow;

type Hint = (&'static str, Cow<'static, str>, KeyEvent);

fn hint(key: &'static str, word: impl Into<Cow<'static, str>>, c: char) -> Hint {
    (key, word.into(), KeyCode::Char(c).into())
}

fn open() -> Hint {
    ("enter", "open".into(), KeyCode::Enter.into())
}

fn back() -> Hint {
    ("esc", "back".into(), KeyCode::Esc.into())
}

/// Shorter than this, the page needs the row a second line of keys would take.
const TALL: u16 = 18;

impl Files {
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, images: &mut Images, now: i64, theme: &Theme) {
        self.theme = *theme;
        let t = theme;
        buf.set_style(area, Style::default().bg(t.bg).fg(t.text));
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                buf[(x, y)].reset();
                buf[(x, y)].set_bg(t.bg);
            }
        }
        self.spots.clear();
        if area.height < 4 || area.width < 20 {
            return;
        }
        let row = |y: u16| Rect { y, height: 1, ..area };
        self.draw_crumbs(row(area.y), buf, t);
        self.draw_said(row(area.y + 1), buf, now, t);
        let footer = self.footer(area);
        self.body = Rect {
            y: area.y + 2,
            height: footer.y - area.y - 2,
            ..area
        };
        let body = self.body;
        let ways = self.ways;
        let picture = match self.places.last() {
            Some(Place {
                seen: Seen::Picture(path),
                ..
            }) => Some(path.clone()),
            _ => None,
        };
        if let Some(path) = picture {
            let id = self.picture(images, &path);
            self.draw_picture(body, buf, images, &id, t);
        }
        match self.places.last_mut().map(|place| &mut place.seen) {
            Some(Seen::Waiting) => said(body, buf, &["reading…".into()], t),
            Some(Seen::Failed(why)) => said(
                body,
                buf,
                &[why.clone(), String::new(), "r tries again".into()],
                t,
            ),
            Some(Seen::Binary(total)) => said(
                body,
                buf,
                &[
                    format!("{} of something that is not text.", size(*total)),
                    String::new(),
                    "d saves it on this machine".into(),
                ],
                t,
            ),
            Some(Seen::Dir(view)) => view.render(body, buf, &ways, now, t),
            Some(Seen::Text(view)) => view.render(body, buf, t),
            Some(Seen::Repo(view)) => view.render(body, buf, now, t),
            Some(Seen::Patch(view)) if view.files().is_empty() => said(
                body,
                buf,
                &["Nothing here has changed, or nothing but whitespace.".into()],
                t,
            ),
            Some(Seen::Patch(view)) => view.render(body, buf, t),
            Some(Seen::Picture(_) | Seen::Review(_) | Seen::Pull(_)) | None => {}
        }
        if matches!(self.places.last().map(|place| &place.seen), Some(Seen::Review(_))) {
            self.draw_review(body, buf, t);
        }
        if matches!(self.places.last().map(|place| &place.seen), Some(Seen::Pull(_))) {
            self.draw_pull(body, buf, t);
        }
        if let Some(form) = &self.git.form {
            form.render(body, buf, t);
        } else if let Some(picker) = self.git.picker.as_mut() {
            picker.render(body, buf, t);
        }
        if let Some(report) = self.git.report.as_mut() {
            let (width, room) = crate::popup::inside(body);
            let run = |line: &str| {
                let run = [Span::styled(format!(" {line}"), Style::default().fg(t.text))];
                crate::syntax::flow(&run, width, crate::syntax::Fold::Words)
            };
            let mut lines: Vec<Line> = report.text.lines().flat_map(run).map(Line::from).collect();
            report.top = report.top.min(lines.len().saturating_sub(room));
            let lines = lines.split_off(report.top);
            crate::popup::draw(&report.title, "", lines, 0, body, buf, t);
        }
        self.draw_hints(footer, buf, t);
    }

    fn draw_picture(&self, area: Rect, buf: &mut Buffer, images: &mut Images, id: &str, t: &Theme) {
        let anchor = self.anchor();
        images.collect();
        let inner = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(2),
            ..area
        };
        if images.draw(buf, inner, &anchor, id) {
            return;
        }
        let offer = images.offer(&anchor, id);
        let why = match offer {
            Some(offer) if offer.too_large => "This picture is too large to draw here.",
            _ if images.gone(&anchor, id) => "Not found, not readable, or this device may not browse files.",
            Some(offer) if offer.ready => "This terminal draws no picture of this kind.",
            _ => return said(area, buf, &["reading…".into()], t),
        };
        let lines = [why.into(), String::new(), "d saves it on this machine".into()];
        said(area, buf, &lines, t);
    }

    fn draw_crumbs(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let ground = Style::default().bg(t.bar);
        buf.set_style(area, ground);
        let machine = format!(" {} ", self.machine);
        let at = buf.set_span(
            area.x,
            area.y,
            &Span::styled(machine, ground.fg(t.accent).add_modifier(Modifier::BOLD)),
            area.width,
        );
        let Some(place) = self.places.last() else { return };
        let path = self.path().unwrap_or_default();
        let what = match &place.ask {
            Ask::Made { sha: Some(sha), .. } => format!("commit {}", sha.chars().take(9).collect::<String>()),
            Ask::Made { .. } => match self.known().and_then(|repo| repo.base.as_deref()) {
                Some(base) => format!("all since {base}"),
                None => "all commits".into(),
            },
            Ask::Changes { which, .. } => which.word().to_owned(),
            Ask::Repo(_) => "changes".into(),
            Ask::Review(_) => "review".into(),
            Ask::Pull(_) => "pull request".into(),
            _ => String::new(),
        };
        let shown = short(&path, self.home.as_deref());
        // Each part of the path with the folder a press on it opens.
        let full = path.trim_end_matches('/');
        let mut parts: Vec<(String, String)> = Vec::new();
        let mut names: Vec<&str> = shown.split('/').collect();
        if shown == "/" {
            names.truncate(1);
        }
        let mut end = full.len();
        for (i, name) in names.iter().enumerate().rev() {
            let to = if end == 0 { "/" } else { &full[..end] };
            let name = if i == 0 && name.is_empty() { "/" } else { name };
            parts.push((name.to_owned(), to.to_owned()));
            end = full[..end].rfind('/').unwrap_or(0);
        }
        parts.reverse();
        let tail = match what.is_empty() {
            true => String::new(),
            false => format!("  {what}"),
        };
        let room =
            usize::from(area.right().saturating_sub(at.0)).saturating_sub(Span::raw(&tail).width() + 1);
        let wide = |parts: &[(String, String)]| -> usize {
            parts
                .iter()
                .map(|(name, _)| Span::raw(name.as_str()).width() + 1)
                .sum()
        };
        let mut from = 0;
        while from + 1 < parts.len() && wide(&parts[from..]) + 2 > room {
            from += 1;
        }
        let mut x = at.0;
        let mut put = |text: &str, style: Style| {
            let from = x;
            x = buf
                .set_span(
                    x,
                    area.y,
                    &Span::styled(text.to_owned(), style),
                    area.right().saturating_sub(x),
                )
                .0;
            Rect {
                x: from,
                width: x - from,
                height: 1,
                y: area.y,
            }
        };
        if from > 0 {
            put("…/", ground.fg(t.mute));
        }
        let last = parts.len() - 1;
        let mut spots = Vec::new();
        for (i, (name, to)) in parts.into_iter().enumerate().skip(from) {
            let ink = if i == last { t.text } else { t.dim };
            let rect = put(&name, ground.fg(ink));
            if i < last {
                spots.push((rect, Spot::Dir(to)));
                if name != "/" {
                    put("/", ground.fg(t.mute));
                }
            }
        }
        put(&tail, ground.fg(t.accent_hi));
        self.spots.extend(spots);
    }

    fn draw_said(&self, area: Rect, buf: &mut Buffer, now: i64, t: &Theme) {
        let ground = Style::default().bg(t.bar);
        buf.set_style(area, ground);
        let ways = self.ways;
        let mut spans = vec![Span::raw(" ")];
        let mut say = |said: String| spans.push(Span::styled(said, ground.fg(t.dim)));
        match self.places.last().map(|place| (&place.ask, &place.seen)) {
            Some((_, Seen::Dir(view))) => {
                if let Some(head) = &view.listing.repo {
                    let changed = match head.changed {
                        0 => "clean".to_owned(),
                        n => format!("{n} changed"),
                    };
                    say(format!("{} · {changed} · ", head.said()));
                }
                say(view.said(&ways));
            }
            Some((_, Seen::Text(view))) => say(view.said()),
            Some((_, Seen::Repo(view))) => {
                say(view.said());
                if let n @ 1.. = self.draft().comments.len() {
                    say(format!(" · {n} to send"));
                }
            }
            Some((_, Seen::Pull(_))) => say(self.git.pulling.on.said(now)),
            Some((_, Seen::Review(_))) => {
                let on = self.of().map(|of| of.branch).unwrap_or_default();
                match self.draft().comments.len() {
                    1 => say(format!("1 comment on {on}")),
                    n => say(format!("{n} comments on {on}")),
                }
            }
            Some((ask, Seen::Patch(view))) => {
                let (added, removed) = view.counts();
                match view.files() {
                    [one] => say(base(&one.path).to_owned()),
                    many => say(format!("{} files", many.len())),
                }
                spans.push(Span::styled(format!(" +{added}"), ground.fg(t.done)));
                spans.push(Span::styled(format!(" -{removed}"), ground.fg(t.blocked)));
                let mode = match view.mode().at(self.body.width.into()) {
                    crate::diff::Mode::Unified => " · unified",
                    crate::diff::Mode::Split => " · side by side",
                };
                spans.push(Span::styled(mode, ground.fg(t.dim)));
                if let Ask::Changes { reading, .. } | Ask::Made { reading, .. } = ask {
                    if reading.ignore_whitespace {
                        spans.push(Span::styled(" · whitespace ignored", ground.fg(t.accent)));
                    }
                    let context = match reading.context {
                        None => "",
                        Some(n) if n < 1000 => " · wider",
                        Some(_) => " · whole",
                    };
                    spans.push(Span::styled(context, ground.fg(t.dim)));
                }
            }
            _ => {}
        }
        buf.set_line(area.x, area.y, &Line::from(spans), area.width);
        let writing = self.git.writing.map(|word| format!("{word}…"));
        let reading = self.places.last().is_some_and(|place| place.reading);
        let moving = writing.or_else(|| self.transfers.last().map(|t| t.said()));
        if let Some(said) = moving.or_else(|| reading.then(|| "reading…".to_owned())) {
            let said = format!(" {said} ");
            let width = (Span::raw(said.as_str()).width() as u16).min(area.width);
            let line = Line::styled(said, Style::default().bg(t.accent_soft).fg(t.accent));
            buf.set_line(area.right() - width, area.y, &line, width);
        }
    }

    /// What is being typed on the last row, where something is.
    fn typed_line(&self) -> Option<(&'static str, &crate::field::Field)> {
        match (&self.prompt, self.places.last().map(|place| &place.seen)) {
            (Some((typing, field)), _) => {
                let what = match typing {
                    Typing::Goto => "go to a path or a line",
                    Typing::Find => "find",
                    Typing::Upload => "send which file of this machine's",
                };
                Some((what, field))
            }
            (None, Some(Seen::Dir(view))) if view.typing || !view.filter.is_empty() => {
                Some(("filter", &view.filter))
            }
            _ => None,
        }
    }

    fn footer(&self, area: Rect) -> Rect {
        let wide: usize = self.hints().iter().map(|hint| wide(hint) + 2).sum();
        let two = area.height >= TALL && wide > usize::from(area.width) && self.typed_line().is_none();
        let height = 1 + u16::from(two);
        Rect {
            y: area.bottom() - height,
            height,
            ..area
        }
    }

    fn draw_hints(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let ground = Style::default().bg(t.surface);
        buf.set_style(area, ground);
        if let Some(sure) = &self.git.sure {
            let asks = Style::default().bg(t.blocked).fg(t.bg);
            buf.set_style(area, asks);
            buf.set_string(area.x + 1, area.y, &sure.question, asks);
            let keys = " y yes   esc no ";
            let at = area.right().saturating_sub(keys.len() as u16);
            buf.set_string(at, area.bottom() - 1, keys, asks.add_modifier(Modifier::BOLD));
            let half = |x: u16, width: u16| Rect {
                x,
                width,
                y: area.bottom() - 1,
                height: 1,
            };
            self.spots = vec![
                (half(at, 7), Spot::Key(KeyCode::Char('y').into())),
                (half(at + 7, 8), Spot::Key(KeyCode::Esc.into())),
            ];
            return;
        }
        if let Some((what, field)) = self.typed_line().filter(|_| !self.git.over()) {
            let line = Line::from(vec![
                Span::styled(format!(" {what} "), ground.fg(t.accent)),
                Span::styled(field.marked('▏'), ground.fg(t.text)),
            ]);
            buf.set_line(area.x, area.y, &line, area.width);
            return;
        }
        if self.git.over() {
            // What is under a box is not to be pressed through it.
            self.spots.clear();
        }
        let (mut x, mut y) = (area.x + 1, area.y);
        for hint in self.hints() {
            let width = wide(&hint) as u16;
            if x + width > area.right() {
                if y + 1 == area.bottom() {
                    break;
                }
                (x, y) = (area.x + 1, y + 1);
            }
            let (key, word, press) = hint;
            let line = Line::from(vec![
                Span::styled(key, ground.fg(t.accent)),
                Span::styled(format!(" {word}"), ground.fg(t.dim)),
            ]);
            buf.set_line(x, y, &line, width);
            let rect = Rect {
                x,
                width,
                y,
                height: 1,
            };
            self.spots.push((rect, Spot::Key(press)));
            x += width + 2;
        }
    }

    fn hints(&self) -> Vec<Hint> {
        let Some(place) = self.places.last() else {
            return Vec::new();
        };
        if self.git.report.is_some() {
            return vec![("esc", "close".into(), KeyCode::Esc.into())];
        }
        if let Some(form) = &self.git.form {
            let hints = form.hints().into_iter();
            return hints
                .map(|(key, word, press)| (key, word.into(), press))
                .collect();
        }
        if self.git.picker.is_some() {
            return vec![
                ("enter", "choose".into(), KeyCode::Enter.into()),
                ("↑/↓", "move".into(), KeyCode::Down.into()),
                ("esc", "close".into(), KeyCode::Esc.into()),
            ];
        }
        match &place.seen {
            Seen::Dir(_) => vec![
                open(),
                hint("/", "filter", '/'),
                hint("c", "changes", 'c'),
                hint(".", "hidden", '.'),
                hint("s", "sort", 's'),
                hint("d", "save", 'd'),
                hint("u", "send", 'u'),
                hint(":", "go to", ':'),
                hint("y", "copy path", 'y'),
                hint("q", "close", 'q'),
            ],
            Seen::Text(view) => {
                let mut hints = vec![
                    back(),
                    hint("/", "find", '/'),
                    hint(":", "line", ':'),
                    hint("w", "wrap", 'w'),
                    hint("c", "changes", 'c'),
                    hint("f", "folder", 'f'),
                    hint("d", "save", 'd'),
                    hint("Y", "copy", 'Y'),
                ];
                if view.has_reading() {
                    hints.insert(3, hint("t", "source", 't'));
                }
                hints
            }
            Seen::Repo(view) => {
                let mut hints = vec![open()];
                let told = self.pulls_here().then_some(&self.git.pulling.on);
                if told.is_some_and(|on| on.pull.is_some()) {
                    hints.push(hint("R", "pull request", 'R'));
                }
                let told = told.and_then(|on| on.open());
                if let Some(pull) = told {
                    hints.push(hint("O", format!("open #{}", pull.number), 'O'));
                }
                if self.takes("git.stage") {
                    hints.extend([
                        hint("s", "stage", 's'),
                        hint("u", "unstage", 'u'),
                        hint("x", "discard", 'x'),
                        hint("c", "commit", 'c'),
                        hint("b", "branches", 'b'),
                    ]);
                    if view.repo.remote {
                        hints.extend([
                            hint("P", "push", 'P'),
                            hint("p", "pull", 'p'),
                            hint("F", "fetch", 'F'),
                        ]);
                        let open = view.repo.pr.as_ref().filter(|pr| pr.state == "open");
                        match open {
                            _ if told.is_some() => {}
                            Some(pr) => hints.push(hint("O", format!("open #{}", pr.number), 'O')),
                            None if self.takes("git.pr") => hints.push(hint("O", "pull request", 'O')),
                            None => {}
                        }
                    }
                }
                if super::repo::since(&view.repo).is_some() {
                    hints.push(hint("B", "whole branch", 'B'));
                }
                hints.extend([
                    hint("a", "all changes", 'a'),
                    self.review_hint(),
                    hint("f", "folder", 'f'),
                    hint("r", "refresh", 'r'),
                    back(),
                ]);
                hints
            }
            Seen::Patch(view) => self.patch_hints(view, &place.ask),
            Seen::Pull(view) if view.reading.is_some() => vec![
                ("enter", "send it".into(), KeyCode::Enter.into()),
                ("↑/↓", "read".into(), KeyCode::Down.into()),
                back(),
            ],
            Seen::Pull(_) => vec![
                ("space", "pick".into(), KeyCode::Char(' ').into()),
                hint("s", "read and send", 's'),
                open(),
                hint("m", "add a word", 'm'),
                hint("a", "agent", 'a'),
                hint("O", "on GitHub", 'O'),
                hint("r", "ask again", 'r'),
                back(),
            ],
            Seen::Review(_) => vec![
                hint("s", "send it", 's'),
                open(),
                hint("e", "edit", 'e'),
                hint("x", "delete", 'x'),
                hint("m", "overall note", 'm'),
                hint("a", "agent", 'a'),
                back(),
            ],
            Seen::Picture(_) | Seen::Binary(_) => {
                vec![back(), hint("d", "save", 'd'), hint("f", "folder", 'f')]
            }
            Seen::Failed(_) if matches!(place.ask, Ask::Changes { .. }) => {
                vec![back(), hint("a", "staged or not", 'a'), hint("r", "again", 'r')]
            }
            _ => vec![back(), hint("r", "again", 'r')],
        }
    }

    fn review_hint(&self) -> Hint {
        match self.draft().comments.len() {
            0 => hint("M", "review", 'M'),
            n => hint("M", format!("review ({n})"), 'M'),
        }
    }

    fn patch_hints(&self, view: &crate::diff::DiffView, ask: &Ask) -> Vec<Hint> {
        let mut hints = Vec::new();
        let which = match ask {
            Ask::Changes { which, .. } if self.takes("git.stage") => Some(*which),
            _ => None,
        };
        let what = self.target_word();
        if let Some(which) = which {
            if which != Which::Staged {
                hints.push(hint("S", format!("stage {what}"), 'S'));
            }
            if which == Which::Staged || which == Which::All && what == "file" {
                hints.push(hint("U", format!("unstage {what}"), 'U'));
            }
            if which == Which::Unstaged {
                hints.push(hint("X", format!("discard {what}"), 'X'));
            }
        }
        if view.pointing() {
            hints.extend([hint("m", "comment", 'm'), hint("v", "from here", 'v')]);
            if view.mode().at(self.body.width.into()) == crate::diff::Mode::Split {
                hints.push(hint("h/l", "one side", 'h'));
            }
            hints.push(("esc", "let go".into(), KeyCode::Esc.into()));
        } else {
            hints.extend([hint("v", "pick lines", 'v'), hint("m", "comment", 'm'), back()]);
        }
        if which.is_some() {
            hints.push(hint("c", "commit", 'c'));
        }
        hints.push(self.review_hint());
        if matches!(ask, Ask::Changes { .. }) {
            hints.push(hint("a", "staged or not", 'a'));
        }
        hints.extend([
            hint("n/p", "hunk", 'n'),
            hint("]/[", "file", ']'),
            hint("t", "read", 't'),
            hint("s", "side by side", 's'),
        ]);
        if self.takes("git.stage") {
            hints.extend([hint("e", "more around", 'e'), hint("W", "whitespace", 'W')]);
        }
        hints.extend([
            hint("z/Z", "fold", 'z'),
            hint("w", "wrap", 'w'),
            open(),
            hint("/", "find", '/'),
        ]);
        hints
    }
}

fn wide((key, word, _): &Hint) -> usize {
    Span::raw(*key).width() + Span::raw(word.as_ref()).width() + 1
}

fn said(area: Rect, buf: &mut Buffer, lines: &[String], t: &Theme) {
    let style = Style::default().fg(t.dim);
    let width = usize::from(area.width).saturating_sub(4);
    let rows = lines.iter().flat_map(|line| {
        crate::syntax::flow(
            &[Span::styled(line.as_str(), style)],
            width,
            crate::syntax::Fold::Wrap,
        )
    });
    for (row, y) in rows.zip(area.y + 1..area.bottom()) {
        buf.set_line(area.x + 2, y, &Line::from(row), area.width.saturating_sub(4));
    }
}
