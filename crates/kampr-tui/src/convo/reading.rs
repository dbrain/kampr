//! A reader's place in a transcript, the rows it can stand on, and what each of them does.

use super::lay::{fold_key, named, reply_folds, reply_key};
use super::parts::{Said, exchange, foldable, last_message, parts, spoken};
use super::{Block, Convo, Launch, Transcript, Turn};
use crate::image::Attachment;

/// Something on a row that a press or a click does something about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// What a person asked, by the turn it is in.
    Turn(String),
    /// Everything the agent did about it.
    Reply(String),
    /// A call, a run of them or a plan, by the key its fold is kept under.
    Fold(String),
    Files(String),
    Thought {
        key: String,
        id: String,
    },
    /// The block's **own** text. A copy takes this rather than the rows that were painted.
    Code(String),
    Url(String),
    Path(String),
    Launch(Launch),
    Attachment(String),
    /// The rest of a block that was sent cut.
    More {
        turn: String,
        block: usize,
    },
}

/// What is left for the app to do about a press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pressed {
    Nothing,
    Moved,
    /// Ask the node for a thought's words, or stop asking.
    Think {
        id: String,
        open: bool,
    },
    Copy(String),
    Url(String),
    Path(String),
    Launch(Launch),
    Attachment(String),
}

fn held((spot, row): &(&Spot, usize)) -> (Spot, usize) {
    ((*spot).clone(), *row)
}

impl Transcript {
    fn stops(&self) -> Vec<(&Spot, usize)> {
        let pieces = self.laid.iter().flat_map(|l| l.pieces.iter().enumerate());
        pieces
            .flat_map(|(row, piece)| piece.marks().iter().map(move |m| (&m.spot, row)))
            .collect()
    }

    fn top(&self) -> usize {
        self.laid
            .as_ref()
            .map_or(0, |l| l.ceiling(self.rows).saturating_sub(self.scroll))
    }

    fn show_from(&mut self, top: usize) {
        if let Some(laid) = self.laid.as_ref() {
            let ceiling = laid.ceiling(self.rows);
            self.scroll = ceiling - top.min(ceiling);
        }
    }

    /// The pointer's stop, found again after a layout: the same thing, nearest where it was.
    fn standing(&self, stops: &[(&Spot, usize)]) -> Option<usize> {
        let (spot, row) = self.pointer.as_ref()?;
        let near = |(_, (_, at)): &(usize, &(&Spot, usize))| at.abs_diff(*row);
        let same = stops.iter().enumerate().filter(|(_, (s, _))| *s == spot);
        same.min_by_key(near)
            .or_else(|| stops.iter().enumerate().min_by_key(near))
            .map(|(i, _)| i)
    }

    pub(super) fn follow_pointer(&mut self) {
        if self.pointer.is_some() {
            let stops = self.stops();
            self.pointer = self.standing(&stops).map(|at| held(&stops[at]));
        }
    }

    /// The pointer onto the last thing in view: a conversation is read from its end.
    fn start_reading(&mut self) {
        let end = self.top() + self.rows;
        let stops = self.stops();
        let last = stops.iter().rev().find(|(_, row)| *row < end);
        self.pointer = last.or(stops.last()).map(held);
    }

    /// The next stop either way, or the text between here and it a few rows at a time.
    fn step(&mut self, forward: bool) {
        const TEXT: usize = 3;
        let stops = self.stops();
        let Some(at) = self.standing(&stops) else {
            return self.start_reading();
        };
        let (top, rows) = (self.top(), self.rows.max(1));
        let seen = top..top + rows;
        let next = match forward {
            true => stops.get(at + 1),
            false => at.checked_sub(1).and_then(|at| stops.get(at)),
        };
        if !seen.contains(&stops[at].1) {
            // Text was read past the pointer: it comes back at whichever edge it left by.
            let mut inside = stops.iter().filter(|(_, row)| seen.contains(row));
            let back = if forward {
                inside.next()
            } else {
                inside.next_back()
            };
            if let Some(stop) = back {
                self.pointer = Some(held(stop));
                return;
            }
        }
        match (next.map(held), forward) {
            (Some(stop), true) if stop.1 < seen.end + TEXT => {
                let row = stop.1;
                self.pointer = Some(stop);
                self.show_from(top.max((row + 2).saturating_sub(rows)));
            }
            (Some(stop), false) if stop.1 + TEXT >= seen.start => {
                let row = stop.1;
                self.pointer = Some(stop);
                self.show_from(top.min(row.saturating_sub(1)));
            }
            (_, true) => self.show_from(top + TEXT),
            (_, false) => self.show_from(top.saturating_sub(TEXT)),
        }
    }

    fn page(&mut self, forward: bool, rows: usize) {
        let top = self.top();
        self.show_from(match forward {
            true => top + rows,
            false => top.saturating_sub(rows),
        });
        let (top, end) = (self.top(), self.top() + self.rows);
        let stops = self.stops();
        let mut inside = stops.iter().filter(|(_, row)| (top..end).contains(row));
        let edge = if forward {
            inside.next_back()
        } else {
            inside.next()
        };
        if let Some(edge) = edge.map(held) {
            self.pointer = Some(edge);
        }
    }

    fn jump(&mut self, bottom: bool) {
        self.scroll = if bottom { 0 } else { usize::MAX };
        let stops = self.stops();
        self.pointer = if bottom { stops.last() } else { stops.first() }.map(held);
    }

    fn press(&mut self, spot: &Spot) -> Pressed {
        let key = match spot {
            Spot::Turn(id) => {
                let turn = self.turns.iter().find(|t| t.id == *id).filter(|t| foldable(t));
                match turn {
                    Some(turn) => fold_key(turn),
                    None => return Pressed::Nothing,
                }
            }
            Spot::Reply(key) => match self.reply(key).is_some_and(|r| reply_folds(&r)) {
                true => key.clone(),
                false => return Pressed::Nothing,
            },
            Spot::Fold(key) | Spot::Files(key) | Spot::Thought { key, .. } => key.clone(),
            Spot::Code(text) => return Pressed::Copy(text.trim_end_matches('\n').to_string()),
            Spot::Url(url) => return Pressed::Url(url.clone()),
            Spot::Path(path) => return Pressed::Path(path.clone()),
            Spot::Launch(launch) => return Pressed::Launch(launch.clone()),
            Spot::Attachment(id) => return Pressed::Attachment(id.clone()),
            Spot::More { turn, block } => {
                self.want(turn, *block);
                return Pressed::Moved;
            }
        };
        let row = self.laid.as_ref().and_then(|laid| {
            laid.pieces
                .iter()
                .position(|p| p.marks().iter().any(|m| m.spot == *spot))
        });
        let screen = row.map_or(1, |row| row.saturating_sub(self.top()));
        // One pressed on the pinned header is above the view, and comes back to its top.
        self.anchor = Some((spot.clone(), screen.min(self.rows.saturating_sub(1))));
        let departs = !self.moved.remove(&key);
        if departs {
            self.moved.insert(key);
        }
        self.touch();
        match spot {
            Spot::Thought { id, .. } => {
                self.thoughts.open(id, departs);
                Pressed::Think {
                    id: id.clone(),
                    open: departs,
                }
            }
            _ => Pressed::Moved,
        }
    }

    fn reply(&self, key: &str) -> Option<Vec<&Turn>> {
        let turns = self.reading_order();
        let said = exchange(&turns);
        said.iter().find_map(|s| match s {
            Said::Reply(reply) if reply_key(reply) == key => Some(reply.to_vec()),
            _ => None,
        })
    }

    /// What a copy of a stop takes.
    fn source(&self, spot: &Spot) -> Option<String> {
        let text = match spot {
            Spot::Turn(id) => {
                let mut turns = self.turns.iter().chain(&self.queued);
                spoken(turns.find(|t| t.id == *id)?).join("\n\n")
            }
            Spot::Reply(key) => last_message(&self.reply(key)?),
            Spot::Files(key) => named(&self.reply(key.strip_suffix("#files")?)?).join("\n"),
            Spot::Thought { id, .. } => self.thoughts.get(id)?.to_string(),
            Spot::Code(text) => text.trim_end_matches('\n').to_string(),
            Spot::Url(text) | Spot::Path(text) => text.clone(),
            Spot::Launch(launch) => launch.head.clone(),
            Spot::Attachment(_) | Spot::More { .. } => return None,
            Spot::Fold(key) => match key.strip_prefix("run:") {
                Some(first) => {
                    let turns = self.reading_order();
                    let from = turns.iter().position(|t| t.id == first)?;
                    let run = super::parts::steps(&turns[from..]).into_iter().next()?;
                    match run {
                        super::parts::Step::Run(run) => super::parts::calls(run)
                            .iter()
                            .map(super::parts::Call::source)
                            .collect::<Vec<_>>()
                            .join("\n\n"),
                        super::parts::Step::One(_) => return None,
                    }
                }
                None => {
                    let (id, index) = key.rsplit_once('#')?;
                    let turns = self.reading_order();
                    let turn = turns.into_iter().find(|t| t.id == id)?;
                    match parts(turn).into_iter().nth(index.parse().ok()?)? {
                        super::parts::Part::Call(call) => call.source(),
                        super::parts::Part::Plan { text, .. } => text.to_string(),
                        _ => return None,
                    }
                }
            },
        };
        (!text.trim().is_empty()).then_some(text)
    }

    /// The question a row is part of answering, with all that was said to it.
    fn exchange_at(&self, row: usize) -> Option<String> {
        let laid = self.laid.as_ref()?;
        let at = laid.sections.iter().rev().find(|s| s.row <= row)?;
        let turns = self.reading_order();
        let said = exchange(&turns);
        let here = said.iter().position(|s| match (s, &at.spot) {
            (Said::Ask(turn), Spot::Turn(id)) => turn.id == *id,
            (Said::Reply(reply), Spot::Reply(key)) => reply_key(reply) == *key,
            _ => false,
        })?;
        let ask = match &said[here] {
            Said::Ask(_) => here,
            Said::Reply(_) => here.saturating_sub(1),
        };
        let mut out = Vec::new();
        for one in &said[ask..said.len().min(ask + 2)] {
            match one {
                Said::Ask(turn) if out.is_empty() => {
                    let quoted = spoken(turn).join("\n\n");
                    let quoted: Vec<String> = quoted.lines().map(|l| format!("> {l}")).collect();
                    out.push(quoted.join("\n"));
                }
                Said::Ask(_) => break,
                Said::Reply(reply) => out.extend(reply.iter().flat_map(|t| spoken(t)).map(str::to_string)),
            }
        }
        out.retain(|s| !s.trim().is_empty());
        (!out.is_empty()).then(|| out.join("\n\n"))
    }

    /// Every fold on the page one way: shut, then as they were.
    fn fold_all(&mut self) {
        let turns = self.reading_order();
        let mut keys = Vec::new();
        for said in exchange(&turns) {
            match said {
                Said::Ask(turn) if foldable(turn) && !turn.summary() => keys.push(fold_key(turn)),
                Said::Reply(reply) if reply_folds(reply) => keys.push(reply_key(reply)),
                _ => {}
            }
        }
        let shut = keys.iter().any(|key| !self.moved.contains(key));
        for key in keys {
            match shut {
                true => self.moved.insert(key),
                false => self.moved.remove(&key),
            };
        }
        self.touch();
    }
}

/// Where a reading key goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Next,
    Back,
    Rows(isize),
    Top,
    Bottom,
}

impl Convo {
    /// A reader's own place in the transcript, which takes the keyboard from the reply box.
    pub fn start_reading(&mut self, pane: &str) {
        if let Some(held) = self.showing_mut(pane)
            && held.pointer.is_none()
        {
            held.start_reading();
        }
    }

    pub fn stop_reading(&mut self, pane: &str) {
        for held in self
            .panes
            .get_mut(pane)
            .into_iter()
            .chain(self.launched.get_mut(pane).map(|r| &mut r.held))
        {
            held.pointer = None;
        }
    }

    pub fn go(&mut self, pane: &str, go: Go) {
        let Some(held) = self.showing_mut(pane) else {
            return;
        };
        match go {
            Go::Next => held.step(true),
            Go::Back => held.step(false),
            Go::Rows(n) => held.page(n > 0, n.unsigned_abs()),
            Go::Top => held.jump(false),
            Go::Bottom => held.jump(true),
        }
    }

    /// Whether the view is at the top of what is held, where the page before it is asked for.
    pub fn at_top(&self, pane: &str) -> bool {
        self.showing(pane).is_some_and(|held| held.top() == 0)
    }

    pub fn pointed(&self, pane: &str) -> Option<Spot> {
        let held = self.showing(pane)?;
        let stops = held.stops();
        held.standing(&stops).map(|at| stops[at].0.clone())
    }

    pub fn press(&mut self, pane: &str, spot: &Spot) -> Pressed {
        match self.showing_mut(pane) {
            Some(held) => {
                if held.pointer.is_some() {
                    let at = held.stops().iter().find(|(s, _)| *s == spot).map(|(_, row)| *row);
                    held.pointer = at.map(|row| (spot.clone(), row));
                }
                held.press(spot)
            }
            None => Pressed::Nothing,
        }
    }

    pub fn source(&self, pane: &str, spot: &Spot) -> Option<String> {
        self.showing(pane)?.source(spot)
    }

    /// The exchange the pointer is in, or the one at the foot of the view.
    pub fn exchange(&self, pane: &str) -> Option<String> {
        let held = self.showing(pane)?;
        let row = held.pointer.as_ref().map(|(_, row)| *row);
        held.exchange_at(row.unwrap_or(held.top() + held.rows.saturating_sub(1)))
    }

    /// The last message of the reply the view ends in.
    pub fn last_message(&self, pane: &str) -> Option<String> {
        let held = self.showing(pane)?;
        let end = held.top() + held.rows;
        let sections = &held.laid.as_ref()?.sections;
        let reply = sections
            .iter()
            .rev()
            .filter(|s| s.row < end)
            .find(|s| matches!(s.spot, Spot::Reply(_)))?;
        held.source(&reply.spot)
    }

    /// Every picture the transcript holds, oldest first, folded away or not.
    pub fn pictures(&self, pane: &str) -> Vec<Attachment> {
        let turns = self.showing(pane).map(Transcript::reading_order);
        let blocks = turns.iter().flatten().flat_map(|t| &t.blocks);
        let mut out: Vec<Attachment> = Vec::new();
        for block in blocks {
            if let Block::Md { att: Some(att), .. } = block
                && (att.kind == "image" || att.mime.as_deref().is_some_and(|m| m.starts_with("image/")))
                && !out.iter().any(|held| held.id == att.id)
            {
                out.push(att.header());
            }
        }
        out
    }

    pub fn fold_all(&mut self, pane: &str) {
        if let Some(held) = self.showing_mut(pane) {
            held.fold_all();
        }
    }
}
