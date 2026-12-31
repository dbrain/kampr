//! The rest of a block the node sent cut, asked for a part at a time: a patch when the call it is under
//! is opened, anything else when its row is pressed.

use super::parts::{Part, part_key, parts};
use super::{Block, Convo, Transcript, Turn};
use kampr_client::convo::Piece;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Cut {
    pub block: usize,
    pub bytes: u64,
    /// How much of the beginning is here. Absent on a patch, which is cut inside its lines too.
    #[serde(default)]
    pub shown: Option<u64>,
    #[serde(default)]
    pub added: Option<usize>,
    #[serde(default)]
    pub removed: Option<usize>,
    /// The parts of a patch that have come, which replace it once they are all here.
    #[serde(skip)]
    held: String,
    #[serde(skip)]
    pub stands: Stands,
    #[serde(skip)]
    grown: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stands {
    #[default]
    Cut,
    Wanted,
    Asked,
    Gone,
    Whole,
}

/// A part of a block to ask the node for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rest {
    pub sub: Option<String>,
    pub turn: String,
    pub block: usize,
    pub at: u64,
}

impl Cut {
    pub fn at(&self) -> u64 {
        self.shown.unwrap_or(self.held.len() as u64)
    }

    /// The lines the whole of a patch changes, while what is here is too little to count.
    pub fn tally(&self) -> Option<(usize, usize)> {
        let short = self.stands != Stands::Whole;
        short.then_some((self.added?, self.removed?))
    }

    /// Takes a part, and says whether the block reads differently for it.
    fn take(&mut self, text: &mut String, piece: &Piece) -> bool {
        if matches!(self.stands, Stands::Whole | Stands::Gone) || (piece.at != self.at() && !piece.gone) {
            return false;
        }
        if piece.gone {
            self.stands = Stands::Gone;
            return true;
        }
        match self.shown.as_mut() {
            None => {
                self.held.push_str(&piece.text);
                if piece.next.is_none() {
                    *text = std::mem::take(&mut self.held);
                }
            }
            Some(shown) => {
                // The node ends what it cut with a word on how much is left.
                if !self.grown {
                    text.truncate(text.rfind('…').unwrap_or(text.len()));
                    self.grown = true;
                }
                text.push_str(&piece.text);
                *shown = piece.next.unwrap_or(self.bytes);
            }
        }
        self.stands = match (piece.next, self.shown) {
            (None, _) => Stands::Whole,
            (Some(_), None) => Stands::Wanted,
            (Some(_), Some(_)) => Stands::Cut,
        };
        true
    }
}

impl Block {
    pub(super) fn cut(&self) -> Option<&Cut> {
        match self {
            Self::Md { cut, .. } | Self::Code { cut, .. } | Self::Diff { cut, .. } => cut.as_ref(),
            _ => None,
        }
    }

    fn cut_mut(&mut self) -> Option<(&mut String, &mut Option<Cut>)> {
        match self {
            Self::Md { text, cut, .. } | Self::Code { text, cut, .. } | Self::Diff { text, cut, .. } => {
                Some((text, cut))
            }
            _ => None,
        }
    }
}

impl Turn {
    pub(super) fn marked(mut self) -> Self {
        for cut in std::mem::take(&mut self.cut) {
            if let Some((_, held)) = self.blocks.get_mut(cut.block).and_then(Block::cut_mut) {
                *held = Some(cut);
            }
        }
        self
    }

    /// A turn sent again is cut again, and what has come of its blocks since is still theirs.
    pub(super) fn keeping(mut self, held: &mut Self) -> Self {
        for (block, had) in self.blocks.iter_mut().zip(&mut held.blocks) {
            let same = match (block.cut(), had.cut()) {
                (Some(cut), Some(had)) => cut.bytes == had.bytes && (had.stands != Stands::Cut || had.grown),
                _ => false,
            };
            if same && std::mem::discriminant(block) == std::mem::discriminant(had) {
                std::mem::swap(block, had);
            }
        }
        self
    }
}

impl Transcript {
    fn cut_at(&mut self, turn: &str, block: usize) -> Option<(&mut String, &mut Cut)> {
        let at = self.at(turn)?;
        let (text, cut) = self.turns[at].blocks.get_mut(block)?.cut_mut()?;
        Some((text, cut.as_mut()?))
    }

    pub(super) fn want(&mut self, turn: &str, block: usize) {
        if let Some((_, cut)) = self.cut_at(turn, block)
            && cut.stands == Stands::Cut
        {
            cut.stands = Stands::Wanted;
            self.touch();
        }
    }

    /// An answer to what was asked before the conversation was opened again may never come.
    fn ask_again(&mut self) {
        let cuts = self.turns.iter_mut().flat_map(|t| &mut t.blocks);
        for (_, cut) in cuts.filter_map(Block::cut_mut) {
            if let Some(cut) = cut
                && matches!(cut.stands, Stands::Asked | Stands::Gone)
            {
                cut.stands = Stands::Wanted;
            }
        }
        self.touch();
    }

    fn rest(&mut self) -> Vec<(String, usize, u64)> {
        let mut out = Vec::new();
        for turn in self
            .turns
            .iter()
            .filter(|t| t.blocks.iter().any(|b| b.cut().is_some()))
        {
            let mut open: Vec<usize> = Vec::new();
            for (index, part) in parts(turn).iter().enumerate() {
                if let Part::Call(call) = part
                    && self.moved.contains(&part_key(turn, index))
                {
                    let patches = call.detail.iter().filter(|b| matches!(b, Block::Diff { .. }));
                    open.extend(patches.filter_map(|b| b.cut()).map(|cut| cut.block));
                }
            }
            let cuts = turn.blocks.iter().filter_map(Block::cut);
            let due = cuts.filter(|cut| match cut.stands {
                Stands::Wanted => open.contains(&cut.block) || !under_call(turn, cut.block),
                Stands::Cut => open.contains(&cut.block),
                _ => false,
            });
            out.extend(due.map(|cut| (turn.id.clone(), cut.block, cut.at())));
        }
        for (turn, block, _) in &out {
            if let Some((_, cut)) = self.cut_at(turn, *block) {
                cut.stands = Stands::Asked;
            }
        }
        if !out.is_empty() {
            self.touch();
        }
        out
    }
}

/// Whether this is a patch a call's fold puts away, which stops coming when it is shut.
fn under_call(turn: &Turn, block: usize) -> bool {
    matches!(turn.blocks[block], Block::Diff { .. })
        && turn.blocks[..block]
            .iter()
            .rev()
            .find(|b| !matches!(b, Block::Code { .. } | Block::Diff { .. } | Block::Sub { .. }))
            .is_some_and(|b| matches!(b, Block::Tool { .. }))
}

impl Convo {
    pub(super) fn piece(&mut self, pane: &str, piece: &Piece) {
        if let Some(held) = self.receiving(pane, piece.sub.as_deref())
            && held
                .cut_at(&piece.turn, piece.block)
                .is_some_and(|(text, cut)| cut.take(text, piece))
        {
            held.touch();
        }
    }

    /// The parts to ask for now, each once.
    pub fn rest(&mut self, pane: &str) -> Vec<Rest> {
        let sub = self.reading(pane).map(str::to_string);
        let due = self.showing_mut(pane).map(Transcript::rest).unwrap_or_default();
        due.into_iter()
            .map(|(turn, block, at)| Rest {
                sub: sub.clone(),
                turn,
                block,
                at,
            })
            .collect()
    }

    pub fn ask_again(&mut self, pane: &str) {
        if let Some(held) = self.panes.get_mut(pane) {
            held.ask_again();
        }
    }
}
