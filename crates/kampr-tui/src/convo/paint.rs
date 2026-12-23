//! The window a transcript is seen through: laid out when something moved, scrolled, and drawn with
//! its pinned header, the words a search is standing on and the reader's own place in it.

use super::lay::{IMAGE_ROWS, Laying, Page, Piece, Section, lay};
use super::parts::has;
use super::stamps::running_for;
use super::{LIVE, Marks, Transcript, Turn, clip};
use crate::image::{Attachment, Images};
use crate::theme::Theme;
use kampr_client::Role;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Under this a pinned header takes more of the view than it tells.
const PINNED_FROM: u16 = 6;

/// What a layout was made for. One that differs in any of it is another layout.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Made {
    pub width: u16,
    pub theme: Theme,
    pub revision: u64,
    /// A read-only device is never offered a path out of a tool call — the node answers one
    /// `403` — so the affordance is laid against the **live** role and re-laid when it moves.
    pub writes: bool,
    pub wide: Option<u16>,
    pub launch_keys: Option<String>,
}

pub(super) struct Laid {
    made: Made,
    pub heads: Vec<(String, usize)>,
    pub sections: Vec<Section>,
    pub pieces: Vec<Piece>,
}

impl Laid {
    /// The furthest a view `rows` tall can be scrolled back.
    pub fn ceiling(&self, rows: usize) -> usize {
        self.pieces.len().saturating_sub(rows)
    }
}

impl Transcript {
    pub(super) fn lay(&mut self, made: Made, theme: &Theme, rows: usize) {
        if self.laid.as_ref().is_some_and(|l| l.made == made) {
            self.rows = rows;
            return;
        }
        let mut page = Page::default();
        page.pieces.push(Piece::Line(match self.showing() {
            true => edge(self.cursor.as_deref(), self.more, theme),
            false => Line::styled(
                "  nothing in this transcript yet",
                Style::default().fg(theme.mute),
            ),
        }));
        let newest = self.launches().pop().map(|launch| launch.id);
        let at = Laying {
            width: made.width,
            theme,
            inline: &self.inline,
            notes: &self.notes,
            writes: made.writes,
            wide: made.wide,
            newest_launch: newest.as_deref(),
            launch_keys: made.launch_keys.as_deref(),
            moved: &self.moved,
            seek: self.seek.as_deref(),
            thoughts: &self.thoughts,
            working: self.working,
        };
        let turns = self.reading_order();
        let queued: Vec<&Turn> = self.queued.iter().filter(|t| t.visible()).collect();
        lay(&turns, &queued, &at, &mut page);
        let held = self.top_line();
        self.rows = rows;
        self.laid = Some(Laid {
            made,
            heads: page.heads,
            sections: page.sections,
            pieces: page.pieces,
        });
        // A reader who has scrolled back keeps the line they are on, whatever landed either side.
        if let Some((turn, offset)) = held
            && let Some(laid) = self.laid.as_ref()
            && let Some((_, head)) = laid.heads.iter().find(|(id, _)| *id == turn)
        {
            self.scroll = laid
                .ceiling(self.rows)
                .saturating_sub(head.saturating_add_signed(offset))
                .max(1);
        }
    }

    /// The recorded turns, then the one being written. A source that declares it says it better
    /// than the one scraped off the screen.
    pub(super) fn reading_order(&self) -> Vec<&Turn> {
        self.turns
            .iter()
            .filter(|t| t.visible() && !(t.id == LIVE && self.live.is_some()))
            .chain(self.live.as_ref())
            .collect()
    }

    /// The turn the top of a scrolled-back view is in, and how far into it.
    fn top_line(&self) -> Option<(String, isize)> {
        let laid = self.laid.as_ref().filter(|_| self.scroll > 0)?;
        let top = laid.ceiling(self.rows).saturating_sub(self.scroll);
        laid.heads
            .iter()
            .rev()
            .find(|(_, at)| *at <= top)
            .or_else(|| laid.heads.first())
            .map(|(id, at)| (id.clone(), top as isize - *at as isize))
    }

    pub(super) fn paint(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        pane: &str,
        theme: &Theme,
        images: &mut Images,
        role: Role,
    ) -> Marks {
        let rows = area.height as usize;
        self.settle_view(rows);
        let Some(laid) = self.laid.as_ref() else {
            return Marks::default();
        };
        let top = laid.ceiling(rows) - self.scroll;
        let mut marks = Marks::default();
        let mut seen: Vec<(Attachment, Option<String>)> = Vec::new();
        for (row, piece) in laid.pieces.iter().skip(top).take(rows).enumerate() {
            let y = area.y + row as u16;
            let whole = Rect { y, height: 1, ..area };
            match piece {
                Piece::Line(line) => {
                    buf.set_line(area.x, y, line, area.width);
                }
                Piece::Marked { line, marks: here } => {
                    buf.set_line(area.x, y, line, area.width);
                    for mark in here {
                        let rect = Rect {
                            x: area.x.saturating_add(mark.from),
                            width: mark.to - mark.from,
                            ..whole
                        };
                        marks.spots.push((mark.spot.clone(), rect.intersection(whole)));
                    }
                }
                Piece::Working { verb, since } => {
                    let age = since.as_deref().and_then(running_for);
                    let age = age.map(|a| format!("… {a}")).unwrap_or_else(|| "…".into());
                    let ink = Style::default().fg(theme.working);
                    buf.set_line(
                        area.x,
                        y,
                        &Line::styled(format!("  ◐ {verb}{age}"), ink),
                        area.width,
                    );
                }
                Piece::Image {
                    att, marker, file, ..
                } => {
                    let room = Rect {
                        height: IMAGE_ROWS.min(area.height - row as u16),
                        ..whole
                    };
                    let drawn = self.inline.contains(&att.id) && images.draw(buf, room, pane, &att.id);
                    if !drawn {
                        buf.set_line(area.x, y, marker, area.width);
                    }
                    marks
                        .attachments
                        .push((att.id.clone(), if drawn { room } else { whole }));
                    seen.push((att.clone(), file.clone()));
                }
            }
        }
        self.pin(buf, area, top, theme, &mut marks);
        self.light(buf, area, theme);
        self.point(buf, area, top, theme);
        for (att, file) in &seen {
            // The turn is on screen, so the bytes are worth the round trip they cost — and only
            // now, because a header is cheap and an 8 MiB body is not.
            if !self.requested.insert(att.id.clone()) {
                continue;
            }
            match file {
                // A path form is refused for a read-only device by the node, so it is refused
                // here first rather than spending the round trip to be told.
                Some(path) => {
                    images.request_file(pane, path, role);
                }
                None => images.request(pane, att),
            }
        }
        self.harvest(&seen, pane, images);
        marks
    }

    /// Where the view stands. A turn a search is aimed at, or a fold the reader just moved, is
    /// placed here because this is the first place that knows both the row it was laid at and how
    /// much of it a screen this tall holds.
    fn settle_view(&mut self, rows: usize) {
        let Some(laid) = self.laid.as_ref() else { return };
        let ceiling = laid.ceiling(rows);
        if let Some(at) = self
            .aiming
            .as_deref()
            .and_then(|want| laid.heads.iter().find(|(id, _)| id == want))
            .map(|(_, at)| *at)
        {
            let at = self.sought(at).unwrap_or(at);
            self.scroll = ceiling.saturating_sub(at.saturating_sub(1));
            self.aiming = None;
        }
        if let Some((spot, row)) = self.anchor.take()
            && let Some(at) = laid
                .pieces
                .iter()
                .position(|p| p.marks().iter().any(|m| m.spot == spot))
        {
            self.scroll = ceiling.saturating_sub(at.saturating_sub(row));
        }
        self.scroll = self.scroll.min(ceiling);
        self.follow_pointer();
    }

    /// The first row at or under a turn's head that has the sought words on it.
    fn sought(&self, head: usize) -> Option<usize> {
        let (seek, laid) = (self.seek.as_deref()?, self.laid.as_ref()?);
        let end = laid.heads.iter().map(|(_, at)| *at).find(|at| *at > head);
        laid.pieces[head..end.unwrap_or(laid.pieces.len())]
            .iter()
            .position(|piece| match piece {
                Piece::Line(line) | Piece::Marked { line, .. } => has(&line.to_string(), seek),
                _ => false,
            })
            .map(|at| head + at)
    }

    /// Whose words fill the view, once their own header is above it.
    fn pin(&self, buf: &mut Buffer, area: Rect, top: usize, theme: &Theme, marks: &mut Marks) {
        let Some(laid) = self.laid.as_ref().filter(|_| area.height >= PINNED_FROM) else {
            return;
        };
        let inside = laid.sections.iter().rev().find(|s| s.row <= top);
        let Some(section) = inside.filter(|s| s.row < top) else {
            return;
        };
        let row = Rect { height: 1, ..area };
        let bar = Style::default().bg(theme.bar);
        let room = (area.width as usize).saturating_sub(section.who.len() + 6);
        let line = Line::from(vec![
            Span::styled("▴ ", bar.fg(theme.mute)),
            Span::styled(section.who, bar.fg(section.ink).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", clip(&section.gist, room)), bar.fg(theme.dim)),
        ]);
        for x in row.left()..row.right() {
            buf[(x, row.y)].reset();
        }
        buf.set_style(row, bar);
        buf.set_line(row.x, row.y, &line, row.width);
        marks.spots.retain(|(_, rect)| rect.y != row.y);
        marks.attachments.retain(|(_, rect)| rect.y != row.y);
        marks.spots.push((section.spot.clone(), row));
    }

    fn light(&self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        let Some(seek) = self.seek.as_deref() else { return };
        for y in area.top()..area.bottom() {
            // Each cell's own text and column, so a wide glyph or one that lowers to two
            // characters still names the cell it is in.
            let mut row = String::new();
            let mut at = Vec::new();
            for x in area.left()..area.right() {
                let symbol = buf[(x, y)].symbol().to_lowercase();
                at.extend(std::iter::repeat_n(x, symbol.len()));
                row.push_str(&symbol);
            }
            for (from, hit) in row.match_indices(seek) {
                for x in at[from]..=at[from + hit.len() - 1] {
                    buf[(x, y)].set_bg(theme.accent).set_fg(theme.on_accent);
                }
            }
        }
    }

    fn point(&self, buf: &mut Buffer, area: Rect, top: usize, theme: &Theme) {
        let Some((spot, at)) = self.pointer.as_ref() else {
            return;
        };
        let Some(laid) = self.laid.as_ref() else { return };
        let Some(row) = at.checked_sub(top).filter(|row| *row < area.height as usize) else {
            return;
        };
        let y = area.y + row as u16;
        let mark = laid.pieces[*at].marks().iter().find(|m| m.spot == *spot);
        let Some((from, to)) = mark.map(|mark| (mark.from, mark.to.min(area.width))) else {
            return;
        };
        let rect = Rect {
            x: area.x + from,
            y,
            width: to.saturating_sub(from),
            height: 1,
        };
        buf.set_style(
            rect,
            Style::default()
                .bg(theme.accent_soft)
                .add_modifier(Modifier::REVERSED),
        );
    }

    fn harvest(&mut self, seen: &[(Attachment, Option<String>)], pane: &str, images: &Images) {
        for (att, _) in seen {
            let Some(offer) = images.offer(pane, &att.id) else {
                continue;
            };
            let ready = offer.ready && offer.inline;
            let note = aside(&offer);
            let changed = match ready {
                true => self.inline.insert(att.id.clone()),
                false => self.inline.remove(&att.id),
            };
            let renoted = match note {
                Some(note) => self.notes.insert(att.id.clone(), note.clone()) != Some(note),
                None => self.notes.remove(&att.id).is_some(),
            };
            if changed || renoted {
                self.touch();
            }
        }
    }
}

/// What sits above the oldest turn held. The three states are distinct on the wire, and a client
/// that folds them together offers a `convo.load` it can never send.
fn edge(cursor: Option<&str>, more: bool, theme: &Theme) -> Line<'static> {
    let dim = Style::default().fg(theme.mute);
    match (cursor, more) {
        (Some(_), true) => Line::styled("  ⟨ pgup for earlier turns ⟩", dim),
        (None, true) => Line::styled("  ⟨ earlier turns are not pageable ⟩", dim),
        _ => Line::styled("  ⟨ the start of this transcript ⟩", dim),
    }
}

/// What the offer says beside the marker. The `413` is worth saying out loud because the picture
/// is there and is simply bigger than the ceiling; the single `404` is not, because an id names a
/// record in a transcript and stops resolving when the transcript is rewritten.
fn aside(offer: &crate::image::Offer<'_>) -> Option<String> {
    if offer.too_large {
        return Some(" · too large to fetch".to_string());
    }
    if offer.inline {
        return None;
    }
    let does = match crate::sound::named(offer.mime, offer.name) {
        true => "click to play",
        false => "click to save",
    };
    match (offer.ready, offer.bytes) {
        (true, Some(bytes)) => Some(format!(" · {} · {does}", size(bytes))),
        (true, None) => Some(format!(" · {does}")),
        (false, _) => None,
    }
}

pub(super) fn size(bytes: u64) -> String {
    match bytes {
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.0} kB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / (1024.0 * 1024.0)),
    }
}
