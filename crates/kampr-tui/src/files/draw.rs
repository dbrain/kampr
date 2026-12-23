use super::wire::{base, short, size};
use super::{Ask, Files, Place, Seen, Spot, Typing};
use crate::image::Images;
use crate::theme::Theme;
use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

type Hint = (&'static str, &'static str, KeyCode);

const fn hint(key: &'static str, word: &'static str, c: char) -> Hint {
    (key, word, KeyCode::Char(c))
}

const OPEN: Hint = ("enter", "open", KeyCode::Enter);
const BACK: Hint = ("esc", "back", KeyCode::Esc);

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
        self.draw_said(row(area.y + 1), buf, t);
        self.body = Rect {
            y: area.y + 2,
            height: area.height - 3,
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
            Some(Seen::Patch(view)) if view.files().is_empty() => {
                said(body, buf, &["Nothing here has changed.".into()], t)
            }
            Some(Seen::Patch(view)) => view.render(body, buf, t),
            Some(Seen::Picture(_)) | None => {}
        }
        self.draw_hints(row(area.bottom() - 1), buf, t);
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
            Ask::Commit { sha, .. } => format!("commit {}", sha.chars().take(9).collect::<String>()),
            Ask::Changes { which, .. } => which.word().to_owned(),
            Ask::Repo(_) => "changes".into(),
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

    fn draw_said(&self, area: Rect, buf: &mut Buffer, t: &Theme) {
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
            Some((_, Seen::Repo(view))) => say(view.said()),
            Some((_, Seen::Patch(view))) => {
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
            }
            _ => {}
        }
        buf.set_line(area.x, area.y, &Line::from(spans), area.width);
        if let Some(transfer) = self.transfers.last() {
            let said = format!(" {} ", transfer.said());
            let width = (Span::raw(said.as_str()).width() as u16).min(area.width);
            let line = Line::styled(said, Style::default().bg(t.accent_soft).fg(t.accent));
            buf.set_line(area.right() - width, area.y, &line, width);
        }
    }

    fn draw_hints(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let ground = Style::default().bg(t.surface);
        buf.set_style(area, ground);
        let typed = match (&self.prompt, self.places.last().map(|place| &place.seen)) {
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
        };
        if let Some((what, field)) = typed {
            let line = Line::from(vec![
                Span::styled(format!(" {what} "), ground.fg(t.accent)),
                Span::styled(field.marked('▏'), ground.fg(t.text)),
            ]);
            buf.set_line(area.x, area.y, &line, area.width);
            return;
        }
        let hints: Vec<Hint> = match self.places.last().map(|place| &place.seen) {
            Some(Seen::Dir(_)) => vec![
                OPEN,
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
            Some(Seen::Text(view)) => {
                let mut hints = vec![
                    BACK,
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
            Some(Seen::Repo(_)) => vec![
                OPEN,
                hint("a", "all changes", 'a'),
                hint("f", "folder", 'f'),
                hint("r", "refresh", 'r'),
                BACK,
            ],
            Some(Seen::Patch(_)) => {
                let mut hints = vec![
                    BACK,
                    hint("s", "side by side", 's'),
                    hint("n/p", "hunk", 'n'),
                    hint("]/[", "file", ']'),
                    hint("z", "fold", 'z'),
                    hint("Z", "all", 'Z'),
                    hint("w", "wrap", 'w'),
                    OPEN,
                    hint("/", "find", '/'),
                ];
                if let Some(Ask::Changes { .. }) = self.places.last().map(|place| &place.ask) {
                    hints.insert(2, hint("a", "staged", 'a'));
                }
                hints
            }
            Some(Seen::Picture(_) | Seen::Binary(_)) => {
                vec![BACK, hint("d", "save", 'd'), hint("f", "folder", 'f')]
            }
            _ => vec![BACK, hint("r", "again", 'r')],
        };
        let mut x = area.x + 1;
        for (key, word, code) in hints {
            let width = (key.len() + word.len() + 1) as u16;
            if x + width > area.right() {
                break;
            }
            let line = Line::from(vec![
                Span::styled(key, ground.fg(t.accent)),
                Span::styled(format!(" {word}"), ground.fg(t.dim)),
            ]);
            buf.set_line(x, area.y, &line, width);
            let rect = Rect {
                x,
                width,
                y: area.y,
                height: 1,
            };
            self.spots.push((rect, Spot::Key(code)));
            x += width + 2;
        }
    }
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
