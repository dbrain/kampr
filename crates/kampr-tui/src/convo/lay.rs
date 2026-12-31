//! The transcript as rows: who spoke, what they said, and what is folded away under it.

use super::blocks;
use super::ink::{Ink, Mark, Row, cols, wrap};
use super::markdown::markdown;
use super::paint::size;
use super::parts::{self, Call, Part, Said, Step, calls, exchange, has, many, part_key, parts, steps};
use super::stamps::{span, when};
use super::thoughts::Thoughts;
use super::whole::{Cut, Stands};
use super::{Block, LIVE, OUTPUT, Spot, Turn, clip, declared, headline};
use crate::files::place_in;
use crate::image::Attachment;
use crate::theme::Theme;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use std::collections::{HashMap, HashSet};

/// What an attachment is allowed to take of a pane once its bytes have actually landed. A header
/// that never resolves keeps the single row its marker text already needed.
pub(super) const IMAGE_ROWS: u16 = 12;

const FILES_LISTED: usize = 12;

pub(super) enum Piece {
    Line(Line<'static>),
    Marked {
        line: Line<'static>,
        marks: Vec<Mark>,
    },
    Image {
        att: Attachment,
        marker: Line<'static>,
        /// The second id form: a path a tool call named, asked for by path rather than by a
        /// record id. `None` is an ordinary `att` header off an `md` block.
        file: Option<String>,
        mark: [Mark; 1],
    },
    /// Told with a stopwatch, so its words are made when it is painted.
    Working {
        verb: String,
        since: Option<String>,
    },
}

impl Piece {
    pub fn blank() -> Self {
        Self::Line(Line::default())
    }

    pub fn row(row: Row) -> Self {
        match row.line() {
            (line, marks) if marks.is_empty() => Self::Line(line),
            (line, marks) => Self::Marked { line, marks },
        }
    }

    /// A row that is one thing from edge to edge.
    pub fn whole(row: Row, spot: Spot) -> Self {
        Self::Marked {
            line: row.line().0,
            marks: vec![Mark {
                from: 0,
                to: u16::MAX,
                spot,
            }],
        }
    }

    fn image(att: Attachment, marker: Row, file: Option<String>) -> Self {
        let spot = Spot::Attachment(att.id.clone());
        Self::Image {
            att,
            marker: marker.line().0,
            file,
            mark: [Mark {
                from: 0,
                to: u16::MAX,
                spot,
            }],
        }
    }

    pub fn marks(&self) -> &[Mark] {
        match self {
            Self::Marked { marks, .. } => marks,
            Self::Image { mark, .. } => mark,
            _ => &[],
        }
    }
}

/// Everything a block needs to be laid out that is not the block.
pub(super) struct Laying<'a> {
    pub width: u16,
    pub theme: &'a Theme,
    pub inline: &'a HashSet<String>,
    pub notes: &'a HashMap<String, String>,
    pub writes: bool,
    /// Code and patches one row a line, moved this far sideways, instead of wrapped.
    pub wide: Option<u16>,
    /// The newest launched conversation this transcript holds, which is the one the key opens and
    /// so the only card that may say so.
    pub newest_launch: Option<&'a str>,
    pub launch_keys: Option<&'a str>,
    /// What the reader folded or opened against its default.
    pub moved: &'a HashSet<String>,
    /// The words a search is standing on, in lower case: what holds them is never folded.
    pub seek: Option<&'a str>,
    pub thoughts: &'a Thoughts,
    pub working: bool,
}

impl Laying<'_> {
    /// A document on its own: nothing in it is folded, looked for or pressed.
    pub fn bare(width: u16, theme: &Theme, lay: impl FnOnce(&Laying<'_>)) {
        let none = HashSet::new();
        lay(&Laying {
            width,
            theme,
            inline: &none,
            notes: &HashMap::new(),
            writes: false,
            wide: None,
            newest_launch: None,
            launch_keys: None,
            moved: &none,
            seek: None,
            thoughts: &Thoughts::default(),
            working: false,
        });
    }

    fn open(&self, key: &str, by_default: bool, holds: impl Fn(&str) -> bool) -> bool {
        self.moved.contains(key) != by_default || self.seek.is_some_and(holds)
    }

    fn mute(&self) -> Style {
        Style::default().fg(self.theme.mute)
    }

    fn dim(&self) -> Style {
        Style::default().fg(self.theme.dim)
    }

    /// The two columns every row starts with, which hold what a fold is.
    fn lead(&self, open: Option<bool>) -> Row {
        let mark = match open {
            None => "  ",
            Some(true) => "▾ ",
            Some(false) => "▸ ",
        };
        Row::starting(mark, self.mute())
    }
}

/// What the pinned header names while the top of the view is inside it.
pub(super) struct Section {
    pub row: usize,
    pub spot: Spot,
    pub who: &'static str,
    pub ink: Color,
    pub gist: String,
}

#[derive(Default)]
pub(super) struct Page {
    pub pieces: Vec<Piece>,
    /// Where each turn starts, so a search hit can be aimed at by the id it names rather than by
    /// a row number that means nothing until the page holding it has landed.
    pub heads: Vec<(String, usize)>,
    pub sections: Vec<Section>,
}

pub(super) fn lay(turns: &[&Turn], queued: &[&Turn], at: &Laying<'_>, page: &mut Page) {
    let said = exchange(turns);
    for one in &said {
        match one {
            Said::Ask(turn) => lay_ask(turn, at, page),
            Said::Reply(reply) => lay_reply(reply, at, page),
        }
    }
    if at.working {
        working(&said, page);
    }
    // The queue stands at the foot, after everything recorded: it is what has not happened yet.
    for turn in queued {
        lay_ask(turn, at, page);
    }
}

fn working(said: &[Said<'_, '_>], page: &mut Page) {
    let (verb, since) = match said.last() {
        Some(Said::Reply(reply)) => {
            let newest = reply.iter().rev().find_map(|turn| {
                if turn.id == LIVE {
                    return match turn.blocks.last() {
                        Some(Block::Tool { name, .. }) => Some(name.clone()),
                        Some(Block::Think { running: true, .. }) => Some("Thinking".to_string()),
                        _ => Some("Writing".to_string()),
                    };
                }
                turn.blocks.iter().rev().find_map(|b| match b {
                    Block::Tool { name, state, .. } if state == "running" => Some(name.clone()),
                    _ => None,
                })
            });
            (newest, reply.iter().find_map(|t| t.at.clone()))
        }
        Some(Said::Ask(turn)) => (None, turn.at.clone()),
        None => (None, None),
    };
    page.pieces.push(Piece::blank());
    page.pieces.push(Piece::Working {
        verb: verb.unwrap_or_else(|| "Working".to_string()),
        since,
    });
}

fn lay_ask(turn: &Turn, at: &Laying<'_>, page: &mut Page) {
    let theme = at.theme;
    // **Not "you".** The queue belongs to the pane, so a prompt standing in it may have been
    // typed at the desk by somebody else entirely.
    let (who, ink) = match (turn.summary(), turn.queued()) {
        (true, _) => ("compacted", theme.dim),
        (_, true) => ("queued", theme.working),
        _ => ("you", theme.accent_hi),
    };
    let key = fold_key(turn);
    let folds = parts::foldable(turn);
    let open = !folds || at.open(&key, !turn.summary(), |q| has(&turn.text(), q));
    let gist = parts::gist(turn);
    page.pieces.push(Piece::blank());
    let head = page.pieces.len();
    page.heads.push((turn.id.clone(), head));
    let spot = Spot::Turn(turn.id.clone());
    page.sections.push(Section {
        row: head,
        spot: spot.clone(),
        who,
        ink,
        gist: gist.clone(),
    });
    let mut row = at.lead(folds.then_some(open));
    row.push(who, Style::default().fg(ink).add_modifier(Modifier::BOLD), None);
    if let Some(stamp) = turn.at.as_deref().and_then(when) {
        row.push(&format!("  {stamp}"), at.mute(), None);
    }
    if !open {
        let lines = match turn.summary() {
            true => format!(" · {}", many(turn.lines(), "line")),
            false => String::new(),
        };
        let room = (at.width as usize).saturating_sub(row.width + 2 + cols(&lines));
        row.push(&format!("  {}{lines}", clip(&gist, room)), at.dim(), None);
    }
    page.pieces.push(Piece::whole(row, spot));
    if open {
        lay_parts(turn, at, !turn.summary(), &mut page.pieces);
    }
}

pub(super) fn fold_key(turn: &Turn) -> String {
    format!("fold:{}", turn.id)
}

pub(super) fn reply_key(reply: &[&Turn]) -> String {
    format!("reply:{}", reply[0].id)
}

fn run_key(run: &[&Turn]) -> String {
    format!("run:{}", run[0].id)
}

fn tally(reply: &[&Turn]) -> String {
    let calls = calls(reply).len();
    let mut said = Vec::new();
    if reply.len() > 1 {
        said.push(many(reply.len(), "step"));
    }
    if calls > 0 {
        said.push(many(calls, "call"));
    }
    said.join(" · ")
}

pub(super) fn reply_folds(reply: &[&Turn]) -> bool {
    !reply.iter().any(|t| t.id == LIVE) && (reply.len() > 1 || parts::foldable(reply[0]))
}

fn lay_reply(reply: &[&Turn], at: &Laying<'_>, page: &mut Page) {
    let theme = at.theme;
    let key = reply_key(reply);
    let folds = reply_folds(reply);
    let open = !folds || at.open(&key, true, |q| reply.iter().any(|t| has(&t.text(), q)));
    page.pieces.push(Piece::blank());
    let head = page.pieces.len();
    let spot = Spot::Reply(key.clone());
    let gist = parts::reply_gist(reply);
    page.sections.push(Section {
        row: head,
        spot: spot.clone(),
        who: "agent",
        ink: theme.done,
        gist: gist.clone(),
    });
    let mut row = at.lead(folds.then_some(open));
    let name = Style::default().fg(theme.done).add_modifier(Modifier::BOLD);
    row.push("agent", name, None);
    let from = reply.iter().find_map(|t| t.at.as_deref());
    let until = reply.iter().rev().find_map(|t| t.at.as_deref());
    if let Some(span) = from.and_then(|from| span(from, until)) {
        row.push(&format!("  {span}"), at.mute(), None);
    }
    let tally = tally(reply);
    if reply.iter().any(|t| t.id == LIVE) {
        let ink = Style::default().fg(theme.working).add_modifier(Modifier::ITALIC);
        row.push(" still writing", ink, None);
    }
    if !open {
        let room = (at.width as usize).saturating_sub(row.width + 4 + cols(&tally));
        row.push(&format!("  {}", clip(&gist, room)), at.dim(), None);
    }
    if !tally.is_empty() {
        row.push(&format!("  {tally}"), at.mute(), None);
    }
    page.pieces.push(Piece::whole(row, spot));
    if !open {
        page.heads.extend(reply.iter().map(|t| (t.id.clone(), head)));
        return;
    }
    let mut shown = from.and_then(when);
    for (n, step) in steps(reply).into_iter().enumerate() {
        let first = match &step {
            Step::One(turn) => turn,
            Step::Run(run) => run[0],
        };
        let start = page.pieces.len();
        let stamp = first
            .at
            .as_deref()
            .and_then(when)
            .filter(|s| Some(s) != shown.as_ref());
        if let Some(stamp) = stamp {
            page.pieces.push(Piece::blank());
            page.pieces
                .push(Piece::Line(Line::styled(format!("  {stamp}"), at.mute())));
            shown = Some(stamp);
        } else if n > 0 && !(quiet(&page.pieces) && opens_quiet(&step)) {
            page.pieces.push(Piece::blank());
        }
        let start = if n == 0 { head } else { start };
        match step {
            Step::One(turn) => {
                page.heads.push((turn.id.clone(), start));
                lay_parts(turn, at, false, &mut page.pieces);
            }
            Step::Run(run) => lay_run(run, start, at, page),
        }
    }
    files(reply, &key, at, &mut page.pieces);
}

fn lay_run(run: &[&Turn], start: usize, at: &Laying<'_>, page: &mut Page) {
    let key = run_key(run);
    let made = calls(run);
    let open = at.open(&key, false, |q| made.iter().any(|c| c.holds(q)));
    let count = |state: &str| made.iter().filter(|c| c.state == state).count();
    let (failed, running) = (count("error"), count("running"));
    let mut names: Vec<&str> = Vec::new();
    for call in &made {
        if !names.contains(&call.name) {
            names.push(call.name);
        }
    }
    // A run that hid a failure or a call still going would be a broken thing with a healthy face.
    let mut outcome = Vec::new();
    if failed > 0 {
        outcome.push((format!("{failed} failed"), at.theme.blocked));
    }
    if running > 0 {
        outcome.push((format!("{running} running"), at.theme.working));
    }
    let mut row = at.lead(Some(open));
    row.push(&many(made.len(), "tool call"), at.dim(), None);
    let kept: usize = outcome.iter().map(|(s, _)| cols(s) + 2).sum();
    let room = (at.width as usize).saturating_sub(row.width + 2 + kept);
    row.push(&format!("  {}", clip(&names.join(" · "), room)), at.mute(), None);
    for (said, ink) in outcome {
        row.push(&format!("  {said}"), Style::default().fg(ink), None);
    }
    page.pieces.push(Piece::whole(row, Spot::Fold(key)));
    if !open {
        page.heads.extend(run.iter().map(|t| (t.id.clone(), start)));
        return;
    }
    for (n, turn) in run.iter().enumerate() {
        let here = if n == 0 { start } else { page.pieces.len() };
        page.heads.push((turn.id.clone(), here));
        lay_parts(turn, at, false, &mut page.pieces);
    }
}

/// Calls and thoughts stack as one list; anything else stands clear of what is above it.
fn quiet(pieces: &[Piece]) -> bool {
    matches!(
        pieces.last().map(Piece::marks),
        Some([Mark {
            spot: Spot::Fold(_) | Spot::Thought { .. },
            ..
        }])
    )
}

fn opens_quiet(step: &Step<'_, '_>) -> bool {
    match step {
        Step::Run(_) => true,
        Step::One(turn) => matches!(parts(turn).first(), Some(Part::Call(_) | Part::Thought { .. })),
    }
}

fn lay_parts(turn: &Turn, at: &Laying<'_>, typed: bool, out: &mut Vec<Piece>) {
    for (index, part) in parts(turn).into_iter().enumerate() {
        let calm = matches!(part, Part::Call(_) | Part::Thought { .. });
        if index > 0 && !(calm && quiet(out)) {
            out.push(Piece::blank());
        }
        match part {
            Part::Prose(text, cut) => {
                markdown(text, typed, at, out);
                more(turn, cut, at, out);
            }
            Part::Attach(text, att) => attachment(text, att.header(), at, out),
            Part::Code(lang, text, cut) => {
                lay_code(lang, text, at, out);
                more(turn, cut, at, out);
            }
            Part::Patch(path, text, cut) => {
                lay_patch(path, text, cut, at, out);
                more(turn, cut, at, out);
            }
            Part::Launch(block) => launch(block, at, out),
            Part::Thought { id, tokens, running } => thought(turn, id, tokens, running, at, out),
            Part::Plan { state, text, said } => plan(part_key(turn, index), state, text, said, at, out),
            Part::Call(call) => lay_call(turn, part_key(turn, index), &call, at, out),
        }
    }
}

fn lay_call(turn: &Turn, key: String, call: &Call<'_>, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let theme = at.theme;
    let (mark, ink) = match call.state {
        "running" => ("◐ ", theme.working),
        "error" => ("✗ ", theme.blocked),
        _ => ("✓ ", theme.done),
    };
    let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let mut tail = Row::default();
    if let Some(lines) = call.lines {
        tail.push(&format!(" · {}", many(lines as usize, "line")), at.mute(), None);
    }
    let (added, removed) = call.tally();
    if added > 0 {
        tail.push(&format!(" +{added}"), Style::default().fg(theme.done), None);
    }
    if removed > 0 {
        tail.push(&format!(" −{removed}"), Style::default().fg(theme.blocked), None);
    }
    let stands = match call.state {
        "error" => "failed",
        "done" => "",
        state => state,
    };
    if !stands.is_empty() {
        tail.push(&format!(" · {stands}"), Style::default().fg(ink), None);
    }
    let summary = call
        .summary
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "));
    let summary = summary.filter(|s| !s.is_empty());
    let wide = 4 + cols(call.verb()) + tail.width;
    let room = (at.width as usize).saturating_sub(wide + 1);
    let cut = summary.as_ref().is_some_and(|s| cols(s) > room);
    let folds = cut || call.output.is_some() || !call.detail.is_empty();
    let open = folds && at.open(&key, false, |q| call.hides(q));
    let mut row = at.lead(folds.then_some(open));
    row.push(mark, Style::default().fg(ink), None);
    row.push(call.verb(), bold, None);
    if let Some(summary) = summary.as_ref().filter(|_| !(open && cut)) {
        row.push(&format!(" {}", clip(summary, room)), at.dim(), None);
    }
    row.append(tail);
    out.push(Piece::whole(row, Spot::Fold(key)));
    if open {
        if let Some(summary) = summary.filter(|_| cut) {
            words(&summary, 4, at.dim(), at, out);
        }
        for block in &call.detail {
            match block {
                Block::Code { lang, text, .. } => lay_code(lang.as_deref(), text, at, out),
                Block::Diff { path, text, cut } => {
                    lay_patch(path.as_deref(), text, cut.as_ref(), at, out);
                }
                _ => {}
            }
            more(turn, block.cut(), at, out);
        }
        if let Some(output) = call.output {
            lay_code(Some(OUTPUT), output, at, out);
            // The node clips a result to the head of it and leaves the card counting all of it, so
            // a total above what arrived is the rest still sitting on the host.
            let shown = output.lines().count();
            if let Some(total) = call.lines.filter(|total| *total as usize > shown) {
                out.push(Piece::Line(Line::styled(
                    format!("  ⟨ showing the first {shown} of {total} lines ⟩"),
                    at.mute(),
                )));
            }
        }
    }
    if let Some(block) = call.launched {
        launch(block, at, out);
    }
    // A picture a tool call named by path, for one whose record has been rewritten out from under
    // its id. **Only a device that may send input may ask for one**, so the affordance is gated on
    // the live role rather than on the greeting's.
    if let Some(path) = at.writes.then(|| call.summary.and_then(picture)).flatten() {
        named_picture(path, at, out);
    }
}

fn named_picture(path: &str, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let id = crate::image::file_id(path);
    let mut marker = Row::starting(&format!("  [{path}]"), Style::default().fg(at.theme.accent));
    marker.push(
        at.notes.get(&id).map(String::as_str).unwrap_or_default(),
        at.mute(),
        None,
    );
    let inline = at.inline.contains(&id);
    let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str());
    let att = Attachment {
        id,
        kind: "image".into(),
        mime: None,
        bytes: None,
        name: name.map(str::to_string),
    };
    out.push(Piece::image(att, marker, Some(path.to_string())));
    if inline {
        out.extend((1..IMAGE_ROWS).map(|_| Piece::blank()));
    }
}

fn attachment(text: &str, header: Attachment, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let mut marker = Row::starting(
        &format!("  {}", marker(text, &header)),
        Style::default().fg(at.theme.accent),
    );
    let note = at.notes.get(&header.id).map(String::as_str);
    marker.push(note.unwrap_or_default(), at.mute(), None);
    let inline = at.inline.contains(&header.id);
    // `kind` is an open string and a client that does not recognise one treats it as a
    // file rather than dropping the block, so a later `video` needs no client release.
    out.push(Piece::image(header, marker, None));
    if inline {
        out.extend((1..IMAGE_ROWS).map(|_| Piece::blank()));
    }
}

fn head_rule(head: Row, at: &Laying<'_>, spot: Spot) -> Piece {
    let mut row = head;
    let rule = (at.width as usize).saturating_sub(row.width + 1);
    row.push(&format!(" {}", "─".repeat(rule)), at.mute(), None);
    Piece::whole(row, spot)
}

pub(super) fn lay_code(lang: Option<&str>, text: &str, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let head = Row::starting(&format!("  {}", lang.unwrap_or("code")), at.mute());
    out.push(head_rule(head, at, Spot::Code(text.to_string())));
    blocks::lay(blocks::code(lang, text, at.theme), at, out);
}

/// Under a block that is not all here: how much of it is, and the press that brings the rest.
fn more(turn: &Turn, cut: Option<&Cut>, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let Some(cut) = cut.filter(|cut| cut.stands != Stands::Whole) else {
        return;
    };
    let whole = size(cut.bytes);
    let mut row = Row::starting("  ", at.mute());
    match cut.stands {
        Stands::Gone => row.push("the rest of this is no longer held", at.mute(), None),
        Stands::Wanted | Stands::Asked => {
            row.push(&format!("loading {} of {whole}", size(cut.at())), at.mute(), None)
        }
        _ => {
            if let Some(shown) = cut.shown {
                row.push(&format!("{} of {whole} · ", size(shown)), at.mute(), None);
            }
            row.push("show more", Style::default().fg(at.theme.accent), None);
            let spot = Spot::More {
                turn: turn.id.clone(),
                block: cut.block,
            };
            out.push(Piece::whole(row, spot));
            return;
        }
    }
    out.push(Piece::row(row));
}

fn lay_patch(path: Option<&str>, text: &str, cut: Option<&Cut>, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let mut head = Row::starting("  diff", at.mute().add_modifier(Modifier::BOLD));
    if let Some(path) = path {
        head.push(&format!(" · {path}"), at.dim(), None);
    }
    let (added, removed) = blocks::tally(text, cut);
    head.push(&format!("  +{added}"), Style::default().fg(at.theme.done), None);
    head.push(
        &format!(" −{removed}"),
        Style::default().fg(at.theme.blocked),
        None,
    );
    out.push(head_rule(head, at, Spot::Code(text.to_string())));
    blocks::patch(path, text, at, out);
}

/// Offered, not inlined: drawing its turns here would be saying the pane's agent said them.
fn launch(block: &Block, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let Block::Sub { id, kind, title } = block else {
        return;
    };
    let head = headline(kind.as_deref(), title.as_deref());
    let mut row = Row::starting("  ⇲ ", Style::default().fg(at.theme.accent));
    row.push(&head, Style::default().fg(at.theme.text), None);
    if at.newest_launch == Some(id.as_str())
        && let Some(keys) = at.launch_keys
    {
        row.push(&format!("  ⟨ {keys} to open ⟩"), at.mute(), None);
    }
    out.push(Piece::whole(
        row,
        Spot::Launch(super::Launch { id: id.clone(), head }),
    ));
}

fn plan(key: String, state: &str, text: &str, said: Option<&str>, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let (mark, ink, stands) = match state {
        "done" => ("✓ ", at.theme.done, "approved"),
        "error" => ("✗ ", at.theme.blocked, "changes asked for"),
        state => ("◐ ", at.theme.working, state),
    };
    let open = at.open(&key, true, |q| has(text, q));
    let mut row = at.lead(Some(open));
    row.push(mark, Style::default().fg(ink), None);
    let bold = Style::default().fg(at.theme.text).add_modifier(Modifier::BOLD);
    row.push("Plan", bold, None);
    row.push(&format!(" · {stands}"), Style::default().fg(ink), None);
    out.push(Piece::whole(row, Spot::Fold(key)));
    if !open {
        return;
    }
    markdown(text, false, at, out);
    if let Some(said) = said.filter(|s| !s.trim().is_empty() && state == "error") {
        out.push(Piece::blank());
        words(said.trim(), 2, at.dim(), at, out);
    }
}

fn thought(turn: &Turn, id: Option<&str>, tokens: u64, running: bool, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let ink = match running {
        true => Style::default().fg(at.theme.working),
        false => at.mute(),
    };
    let said = match running {
        true => format!("thinking ~{}", declared::tokens(tokens)),
        false => format!("thought ~{}", declared::tokens(tokens)),
    };
    let key = id.map(|id| format!("think:{}#{id}", turn.id));
    let open = key.as_ref().is_some_and(|key| at.moved.contains(key));
    let mut row = at.lead(key.as_ref().map(|_| open));
    row.push(&said, ink.add_modifier(Modifier::ITALIC), None);
    let (Some(id), Some(key)) = (id, key) else {
        out.push(Piece::row(row));
        return;
    };
    let spot = Spot::Thought {
        key,
        id: id.to_string(),
    };
    out.push(Piece::whole(row, spot));
    if !open {
        return;
    }
    let italic = at.dim().add_modifier(Modifier::ITALIC);
    match at.thoughts.get(id) {
        None => words("…", 4, at.mute(), at, out),
        Some("") => words("its words are gone", 4, at.mute(), at, out),
        Some(text) => words(text.trim_end(), 4, italic, at, out),
    }
}

/// Text as it was written, wrapped under an indent.
fn words(text: &str, indent: usize, style: Style, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let room = (at.width as usize).saturating_sub(indent).max(8);
    for row in wrap(&[Ink::new(text, style)], room) {
        let mut line = Row::starting(&" ".repeat(indent), style);
        line.append(row);
        out.push(Piece::row(line));
    }
}

/// Every file a reply's own words name. One of them is a link where it stands and needs no list.
pub(super) fn named(reply: &[&Turn]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in reply.iter().flat_map(|t| parts::spoken(t)) {
        for (_, target) in super::links::found(&text.replace('`', " ")) {
            if let super::links::Target::Path(path) = target
                && !out.iter().any(|had| place_in(had).0 == place_in(&path).0)
            {
                out.push(path);
            }
        }
    }
    out.truncate(FILES_LISTED);
    out
}

fn files(reply: &[&Turn], key: &str, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let named = match at.writes {
        true => named(reply),
        false => Vec::new(),
    };
    if named.len() < 2 {
        return;
    }
    let key = format!("{key}#files");
    let open = at.moved.contains(&key);
    let mut row = at.lead(Some(open));
    row.push(&many(named.len(), "file"), at.mute(), None);
    out.push(Piece::blank());
    out.push(Piece::whole(row, Spot::Files(key)));
    if open {
        for path in named {
            let link = Style::default()
                .fg(at.theme.accent)
                .add_modifier(Modifier::UNDERLINED);
            let mut row = Row::starting("    ", at.mute());
            row.push(&path, link, Some(&Spot::Path(path.clone())));
            out.push(Piece::row(row));
        }
    }
}

/// An absolute path with an image extension, out of a tool call's own words. Anything looser
/// would ask the node for whatever a summary happened to contain.
fn picture(summary: &str) -> Option<&str> {
    summary
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | ','))
        .find(|word| word.starts_with('/') && crate::image::image_mime(word).is_some())
}

/// The `text` beside an `att` is the marker an installed client already renders — `[image · png]`
/// — so it is what goes on the screen when the bytes are not here.
fn marker(text: &str, att: &Attachment) -> String {
    if !text.trim().is_empty() {
        return text.trim().to_string();
    }
    let name = att.name.as_ref().unwrap_or(&att.kind);
    match att.mime.as_deref() {
        Some(mime) => format!("[{name} · {mime}]"),
        None => format!("[{name}]"),
    }
}
