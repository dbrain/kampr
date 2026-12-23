use super::rows::{self, Row};
use super::{Admin, Section, Seen, Spot, pair};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};

const WIDTH: u16 = 100;
const HEIGHT: u16 = 40;
/// The tabs, the rule under them, the rule over the keys and the line of keys.
const CHROME: u16 = 4;
const GUTTER: usize = 2;

/// Where the panel is, and each place in it a click lands on, in the order [`Admin::clicked`] reads.
pub type Drawn = (Rect, Vec<Rect>);

/// One size whatever it holds, so an answer arriving never moves it.
fn placed(area: Rect) -> Rect {
    let width = area.width.saturating_sub(4).min(WIDTH);
    let height = area.height.saturating_sub(2).min(HEIGHT);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// How many cells wide the rows are, which is what they wrap to.
pub(crate) fn width(area: Rect) -> usize {
    (placed(area).width as usize).saturating_sub(2 + GUTTER + 1)
}

fn cell(x: u16, y: u16, width: usize, within: Rect) -> Rect {
    Rect {
        x,
        y,
        width: width as u16,
        height: 1,
    }
    .intersection(within)
}

impl Admin {
    pub fn render(&mut self, seen: &Seen<'_>, area: Rect, buf: &mut Buffer) -> Drawn {
        self.spots.clear();
        let t = &seen.theme;
        if self.qr {
            let drawn = pair::drawn(self, seen);
            if let Some(first) = drawn.first() {
                return whole(drawn.clone(), first.width() as u16, area, buf, t);
            }
            self.qr = false;
        }
        let rect = placed(area);
        let inner = Block::default().borders(Borders::ALL).inner(rect);
        if inner.height <= CHROME || inner.width < 20 {
            return (rect, Vec::new());
        }
        Clear.render(rect, buf);
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(t.accent))
            .style(Style::default().fg(t.text).bg(t.surface))
            .title(Span::styled(
                " settings ",
                Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
            ))
            .title_bottom(Span::styled(
                " 1-6 section · j/k pick · r refresh · esc close ",
                Style::default().fg(t.mute),
            ))
            .render(rect, buf);

        let mut hits = Vec::new();
        self.tabs(inner, buf, t, &mut hits);
        let body = Rect {
            y: inner.y + 2,
            height: inner.height - CHROME,
            ..inner
        };
        for y in [inner.y + 1, body.bottom()] {
            let rule = "─".repeat(inner.width.into());
            buf.set_string(inner.x, y, rule, Style::default().fg(t.line));
        }
        let rows = self.rows(seen);
        self.at = self.at.min(rows::picked(&rows).count().saturating_sub(1));
        self.drawn = rows::picked(&rows)
            .nth(self.at)
            .map(|row| row.picks[0].act.clone());
        self.body(&rows, body, buf, t, &mut hits);
        let foot = Rect {
            y: body.bottom() + 1,
            height: 1,
            ..inner
        };
        self.foot(&rows, foot, seen, buf, &mut hits);
        (rect, hits)
    }

    fn tabs(&mut self, inner: Rect, buf: &mut Buffer, t: &Theme, hits: &mut Vec<Rect>) {
        let on = self.section;
        let named = |short: bool| {
            Section::ALL
                .iter()
                .zip(1..)
                .map(move |(section, n)| match short && *section != on {
                    true => format!(" {n} "),
                    false => format!(" {n} {} ", section.word()),
                })
        };
        let whole: usize = named(false).map(|word| word.chars().count() + 1).sum();
        let words: Vec<String> = named(whole > inner.width as usize + 1).collect();
        let mut x = inner.x;
        for (section, word) in Section::ALL.into_iter().zip(words) {
            let style = match section == self.section {
                true => Style::default()
                    .fg(t.on_accent)
                    .bg(t.accent)
                    .add_modifier(Modifier::BOLD),
                false => Style::default().fg(t.dim),
            };
            let at = cell(x, inner.y, word.chars().count(), inner);
            buf.set_stringn(at.x, at.y, &word, at.width.into(), style);
            self.spots.push(Spot::Tab(section));
            hits.push(at);
            x += word.chars().count() as u16 + 1;
        }
    }

    fn body(&mut self, rows: &[Row], body: Rect, buf: &mut Buffer, t: &Theme, hits: &mut Vec<Rect>) {
        let mut lines: Vec<(Option<usize>, bool, &Line<'static>)> = Vec::new();
        let mut nth = 0;
        for row in rows {
            let pick = (!row.picks.is_empty()).then_some(nth);
            nth += usize::from(pick.is_some());
            lines.extend(row.lines.iter().enumerate().map(|(i, line)| (pick, i == 0, line)));
        }
        let room = body.height as usize;
        self.bottom = lines.len().saturating_sub(room);
        if self.follow {
            let mine = |(pick, ..): &(Option<usize>, bool, &Line<'static>)| *pick == Some(self.at);
            let first = lines.iter().position(mine).unwrap_or_default();
            let last = lines.iter().rposition(mine).unwrap_or_default();
            // The first row is shown with what stands over it, which no key could otherwise reach.
            let first = if self.at == 0 { 0 } else { first };
            self.top = self.top.max((last + 1).saturating_sub(room)).min(first);
        }
        self.top = self.top.min(self.bottom);
        self.in_sight = lines
            .iter()
            .skip(self.top)
            .take(room)
            .any(|(pick, ..)| *pick == Some(self.at));
        for (y, (pick, head, line)) in (body.y..).zip(lines.into_iter().skip(self.top).take(room)) {
            let at = cell(body.x, y, body.width.into(), body);
            if pick == Some(self.at) {
                buf.set_style(at, Style::default().bg(t.accent_soft));
                if head {
                    buf.set_string(at.x, y, "▸", Style::default().fg(t.accent_hi));
                }
            }
            buf.set_line(
                at.x + GUTTER as u16,
                y,
                line,
                at.width.saturating_sub(GUTTER as u16),
            );
            if let Some(pick) = pick {
                self.spots.push(Spot::Row(pick));
                hits.push(at);
            }
        }
        for (y, mark, on) in [
            (body.y, "▲", self.top > 0),
            (body.bottom() - 1, "▼", self.top < self.bottom),
        ] {
            if on {
                buf.set_string(body.right() - 1, y, mark, Style::default().fg(t.mute));
            }
        }
    }

    /// What the picked row offers, or the question or the answer that stands in its place.
    fn foot(&mut self, rows: &[Row], foot: Rect, seen: &Seen<'_>, buf: &mut Buffer, hits: &mut Vec<Rect>) {
        let t = &seen.theme;
        if let Some((node, field)) = &self.tagging {
            let name = seen.machine(node);
            let line = Line::from(vec![
                Span::styled(format!(" tags for {name}: "), Style::default().fg(t.accent)),
                Span::styled(field.marked('▏'), Style::default().fg(t.text)),
                Span::styled("  enter keeps · empty clears · esc", Style::default().fg(t.mute)),
            ]);
            buf.set_line(foot.x, foot.y, &line, foot.width);
            return;
        }
        if let Some((question, _)) = &self.sure {
            // Over the last lines of the list, because a question cut short is not one to say yes to.
            let lines = crate::manage::wrap(question, foot.width.saturating_sub(2).into());
            let from = foot.y - lines.len() as u16;
            for (y, line) in (from..).zip(&lines) {
                let blank = " ".repeat(foot.width.into());
                buf.set_string(foot.x, y, blank, Style::default().bg(t.blocked_bg));
                let style = Style::default().fg(t.blocked).bg(t.blocked_bg);
                buf.set_string(foot.x + 1, y, line, style);
            }
            self.keys(&[('y', "yes"), ('n', "no")], foot, buf, t, hits);
            return;
        }
        if let Some(said) = &self.said {
            let (text, tone) = match said {
                Ok(text) => (text, t.done),
                Err(why) => (why, t.blocked),
            };
            let text = crate::sidebar::elide(text, foot.width.saturating_sub(2).into());
            buf.set_string(foot.x + 1, foot.y, text, Style::default().fg(tone));
            return;
        }
        let keys: Vec<(char, &str)> = rows::picked(rows)
            .nth(self.at)
            .into_iter()
            .flat_map(|row| row.picks.iter().map(|pick| (pick.key, pick.word)))
            .collect();
        self.keys(&keys, foot, buf, t, hits);
    }

    fn keys(&mut self, keys: &[(char, &str)], foot: Rect, buf: &mut Buffer, t: &Theme, hits: &mut Vec<Rect>) {
        let mut x = foot.x + 1;
        for (key, word) in keys {
            let line = Line::from(vec![
                Span::styled(
                    key.to_string(),
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" {word}"), Style::default().fg(t.text)),
            ]);
            let at = cell(x, foot.y, line.width(), foot);
            buf.set_line(at.x, at.y, &line, at.width);
            self.spots.push(Spot::Key(*key));
            hits.push(at);
            x += line.width() as u16 + 3;
        }
    }
}

/// The code alone, over everything, for a window the panel is too short for.
fn whole(lines: Vec<Line<'static>>, width: u16, area: Rect, buf: &mut Buffer, t: &Theme) -> Drawn {
    Clear.render(area, buf);
    buf.set_style(area, Style::default().bg(t.surface));
    let height = lines.len() as u16;
    if width > area.width || height > area.height {
        let small = format!("the QR needs {width}×{height} cells · any key");
        buf.set_string(area.x, area.y, small, Style::default().fg(t.blocked));
        return (area, vec![area]);
    }
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    Paragraph::new(lines).render(rect, buf);
    (area, vec![area])
}
