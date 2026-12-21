//! kitty's graphics protocol in a Kampr session (docs/32): the node is the terminal, so it keeps
//! the pictures and answers for them, and the cells carry where each one is.

mod apc;
mod control;
mod media;
mod place;
pub(crate) mod store;

use apc::Apc;
use control::Control;
pub(crate) use place::{erase, place};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The cell every client is told it has; each draws a picture into its own cells, so this sets
/// only the shape a program gives it.
pub(crate) const CELL: (u32, u32) = (16, 32);
/// What one session's pictures may take, oldest out first.
const QUOTA: usize = 64 << 20;
/// The ids a picture sent with none is given, counted down from the top where a program's own
/// rarely reach.
const AUTO: u32 = u32::MAX;
/// The placeholder table's length bounds a box.
const MOST_CELLS: u16 = kampr_core::placeholder::DIACRITICS.len() as u16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Stored {
        image: u32,
        png: Arc<Vec<u8>>,
        cells: (u16, u16),
    },
    Boxed {
        image: u32,
        cells: (u16, u16),
    },
    /// A direct placement's own picture: `from`'s, cropped to x, y, width, height when given.
    Derived {
        image: u32,
        from: u32,
        crop: Option<[u32; 4]>,
        cells: (u16, u16),
    },
    Freed(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    image: u32,
    bytes: usize,
    width: u32,
    height: u32,
    cells: (u16, u16),
    order: u64,
    /// The pictures its direct placements were drawn as.
    placed: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placement {
    pub image: u32,
    pub cells: (u16, u16),
    pub stay: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub reply: Option<String>,
    pub changes: Vec<Change>,
    pub place: Option<Placement>,
    pub spent: Option<std::path::PathBuf>,
    /// Direct placements whose cells are to be cleared from the screen.
    pub erase: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct Graphics {
    apc: Apc,
    loading: Option<(Control, Vec<u8>)>,
    kept: BTreeMap<u32, Kept>,
    order: u64,
    auto: u32,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            apc: Apc::default(),
            loading: None,
            kept: BTreeMap::new(),
            order: 0,
            auto: AUTO,
        }
    }
}

impl Graphics {
    pub fn peek(&self, bytes: &[u8]) -> Option<usize> {
        self.apc.peek(bytes)
    }

    pub fn advance(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        self.apc.advance(bytes)
    }

    /// Nothing half-sent: a checkpoint could not carry it.
    pub fn idle(&self) -> bool {
        self.apc.idle() && self.loading.is_none()
    }

    pub fn saved(&self) -> Vec<Kept> {
        self.kept.values().cloned().collect()
    }

    pub fn restore(&mut self, kept: Vec<Kept>) {
        self.order = kept.iter().map(|k| k.order).max().unwrap_or(0);
        self.auto = kept
            .iter()
            .flat_map(|k| std::iter::once(k.image).chain(k.placed.iter().copied()))
            .filter(|i| *i > AUTO / 2)
            .min()
            .map_or(AUTO, |i| i - 1);
        self.kept = kept.into_iter().map(|k| (k.image, k)).collect();
    }

    pub fn command(&mut self, body: &[u8]) -> Outcome {
        let Some((c, payload)) = control::parse(body) else {
            return Outcome::default();
        };
        if let Some((mut first, mut data)) = self.loading.take() {
            data.extend_from_slice(payload);
            if c.more {
                self.loading = Some((first, data));
                return Outcome::default();
            }
            first.quiet = first.quiet.max(c.quiet);
            return self.transmitted(&first, &data);
        }
        match c.action {
            b't' | b'T' | b'q' if c.more => {
                self.loading = Some((c, payload.to_vec()));
                Outcome::default()
            }
            b't' | b'T' | b'q' => self.transmitted(&c, payload),
            b'p' => self.put(&c),
            b'd' => self.delete(&c),
            _ => Outcome::default(),
        }
    }

    fn transmitted(&mut self, c: &Control, payload: &[u8]) -> Outcome {
        let picture = match media::load(c, payload) {
            Ok(picture) => picture,
            Err(refusal) => {
                return Outcome {
                    reply: c.reply(None, Err(&refusal)),
                    ..Outcome::default()
                };
            }
        };
        if c.action == b'q' {
            return Outcome {
                reply: c.reply(None, Ok(())),
                spent: picture.spent,
                ..Outcome::default()
            };
        }
        let image = c.image.unwrap_or_else(|| self.next_auto());
        let cells = cells(c, picture.width, picture.height);
        self.order += 1;
        let (mut changes, mut erase) = self.forget(image, false);
        self.kept.insert(
            image,
            Kept {
                image,
                bytes: picture.png.len(),
                width: picture.width,
                height: picture.height,
                cells,
                order: self.order,
                placed: Vec::new(),
            },
        );
        changes.push(Change::Stored {
            image,
            png: Arc::new(picture.png),
            cells,
        });
        let (evicted, gone) = self.evict(image);
        changes.extend(evicted);
        erase.extend(gone);
        let place = (c.action == b'T' && !c.virtual_).then(|| {
            let (derived, placement) = self.show(image, c);
            changes.push(derived);
            placement
        });
        Outcome {
            reply: c.reply(Some(image), Ok(())),
            changes,
            place,
            spent: picture.spent,
            erase,
        }
    }

    fn next_auto(&mut self) -> u32 {
        self.auto -= 1;
        self.auto + 1
    }

    /// A cell names one picture in one box, so each direct placement is drawn as a picture of
    /// its own: the same one at another size or cropped stays as it was put.
    fn show(&mut self, image: u32, c: &Control) -> (Change, Placement) {
        let id = self.next_auto();
        let kept = self.kept.get_mut(&image).expect("shown only once kept");
        let [x, y, w, h] = c.crop;
        let crop = (c.crop != [0; 4]).then(|| {
            let w = if w == 0 { kept.width.saturating_sub(x) } else { w };
            let h = if h == 0 { kept.height.saturating_sub(y) } else { h };
            [x, y, w, h]
        });
        let (width, height) = crop.map_or((kept.width, kept.height), |[_, _, w, h]| (w, h));
        let cells = cells(c, width, height);
        kept.placed.push(id);
        (
            Change::Derived {
                image: id,
                from: image,
                crop,
                cells,
            },
            Placement {
                image: id,
                cells,
                stay: c.stay,
            },
        )
    }

    /// A picture's direct placements, and with `data` the picture as well.
    fn forget(&mut self, image: u32, data: bool) -> (Vec<Change>, Vec<u32>) {
        let Some(kept) = self.kept.get_mut(&image) else {
            return (Vec::new(), Vec::new());
        };
        let placed = std::mem::take(&mut kept.placed);
        let mut changes: Vec<Change> = placed.iter().copied().map(Change::Freed).collect();
        if data {
            self.kept.remove(&image);
            changes.push(Change::Freed(image));
        }
        (changes, placed)
    }

    fn put(&mut self, c: &Control) -> Outcome {
        let Some(kept) = c.image.and_then(|image| self.kept.get_mut(&image)) else {
            return Outcome {
                reply: c.reply(None, Err("ENOENT:no such image")),
                ..Outcome::default()
            };
        };
        if !c.virtual_ {
            let image = kept.image;
            let (derived, placement) = self.show(image, c);
            return Outcome {
                reply: c.reply(Some(image), Ok(())),
                changes: vec![derived],
                place: Some(placement),
                ..Outcome::default()
            };
        }
        let cells = cells(c, kept.width, kept.height);
        let image = kept.image;
        let mut changes = Vec::new();
        if cells != kept.cells {
            kept.cells = cells;
            changes.push(Change::Boxed { image, cells });
        }
        Outcome {
            reply: c.reply(Some(image), Ok(())),
            changes,
            ..Outcome::default()
        }
    }

    /// Only by id and all at once; the rest of kitty's targets name placements by where they are,
    /// which a placeholder cell has no record of. Lowercase takes the placements away and keeps
    /// the picture to be put again; uppercase frees it too.
    fn delete(&mut self, c: &Control) -> Outcome {
        let targets: Vec<u32> = match c.delete.to_ascii_lowercase() {
            b'a' => self.kept.keys().copied().collect(),
            b'i' => c.image.into_iter().collect(),
            _ => Vec::new(),
        };
        let data = c.delete.is_ascii_uppercase();
        let mut out = Outcome::default();
        for image in targets {
            let (changes, erase) = self.forget(image, data);
            out.changes.extend(changes);
            out.erase.extend(erase);
        }
        out
    }

    fn evict(&mut self, keep: u32) -> (Vec<Change>, Vec<u32>) {
        let mut changes = Vec::new();
        let mut erase = Vec::new();
        while self.kept.values().map(|k| k.bytes).sum::<usize>() > QUOTA {
            let Some(oldest) = self
                .kept
                .values()
                .filter(|k| k.image != keep)
                .min_by_key(|k| k.order)
                .map(|k| k.image)
            else {
                break;
            };
            let (freed, gone) = self.forget(oldest, true);
            changes.extend(freed);
            erase.extend(gone);
        }
        (changes, erase)
    }
}

/// The box a picture fills: as given, the missing side from its shape, or its size in the
/// nominal cell.
fn cells(c: &Control, width: u32, height: u32) -> (u16, u16) {
    let (cw, ch) = (f64::from(CELL.0), f64::from(CELL.1));
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let (cols, rows) = match (c.cols, c.rows) {
        (Some(cols), Some(rows)) => (f64::from(cols), f64::from(rows)),
        (Some(cols), None) => (f64::from(cols), (f64::from(cols) * cw * h / w / ch).round()),
        (None, Some(rows)) => ((f64::from(rows) * ch * w / h / cw).round(), f64::from(rows)),
        (None, None) => ((w / cw).ceil(), (h / ch).ceil()),
    };
    let fit = |n: f64| (n as u16).clamp(1, MOST_CELLS);
    (fit(cols), fit(rows))
}

#[cfg(test)]
mod tests;
