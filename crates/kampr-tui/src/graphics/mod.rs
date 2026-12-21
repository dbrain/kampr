//! docs/32: a program's kitty placeholder cells, drawn only as this client's own terminal can.
//! A kitty terminal is handed the picture and the cells; sixel and iTerm2 get the visible part of
//! each box drawn over cells marked `Skip`; anything else keeps the blank cells the grid drew.

mod crop;
mod scan;

pub use crop::{Fitted, crop, fit};
pub use scan::{Seen, scan};

use crate::image::{Attachment, Images, Protocol, kitty, placed_at, render};
use crate::render::fit::Pan;
use kampr_core::placeholder::{BASE, attachment_id, ink, marks};
use kampr_term::Cell;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;
use std::collections::{HashMap, HashSet};
use std::io::Write;

type Key = (String, u32);

/// Where an inline picture's pixels stand: the pane and image, the screen cells, and the part of
/// the box they show.
type Placement = (String, u32, Rect, Rect);

#[derive(Default)]
pub struct Graphics {
    asked: HashSet<Key>,
    /// This terminal's id for each pane's picture, so two panes' ids never meet in it.
    locals: HashMap<Key, u32>,
    last: u32,
    sent: HashSet<u32>,
    fitted: HashMap<Key, Fitted>,
    encoded: HashMap<Key, (Rect, Vec<u8>)>,
    placed: HashSet<Placement>,
    before: HashSet<Placement>,
    out: Vec<u8>,
}

impl Graphics {
    pub fn begin(&mut self) {
        self.before = std::mem::take(&mut self.placed);
    }

    /// Whether pixels drawn last frame were not drawn again. Their cells were `Skip`, so nothing
    /// paints over them but a wipe.
    pub fn end(&mut self) -> bool {
        self.before.iter().any(|p| !self.placed.contains(p))
    }

    pub fn drawn(&self) -> usize {
        self.placed.len()
    }

    /// The terminal was wiped, or told to drop its pictures: everything is drawn or sent again.
    pub fn clear(&mut self) {
        self.placed.clear();
        self.before.clear();
        self.sent.clear();
    }

    /// A `404` may be worth asking again. A picture already in this terminal stays there: a
    /// reset repaints the cells, and sending it again would cost the whole PNG each time.
    pub fn reset(&mut self, pane: &str, images: &mut Images) {
        self.asked.retain(|(p, image)| {
            let gone = p == pane && images.gone(pane, &attachment_id(*image));
            if gone {
                images.forget(pane, &attachment_id(*image));
            }
            !gone
        });
    }

    pub fn release(&mut self) {
        for local in self.sent.drain() {
            free(&mut self.out, local);
        }
    }

    pub fn flush(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        if self.out.is_empty() {
            return Ok(());
        }
        out.write_all(&self.out)?;
        self.out.clear();
        out.flush()
    }

    pub fn draw(
        &mut self,
        buf: &mut Buffer,
        images: &mut Images,
        pane: &str,
        rows: &[Vec<Cell>],
        pan: Pan,
        area: Rect,
    ) {
        let protocol = images.protocol();
        if protocol == Protocol::None {
            return;
        }
        let found = scan(rows, pan, area);
        if found.is_empty() {
            return;
        }
        images.collect();
        match protocol {
            Protocol::Kitty => self.kitty(buf, images, pane, &found),
            _ => self.inline(buf, images, pane, &found),
        }
    }

    fn ask(&mut self, images: &mut Images, pane: &str, image: u32) -> String {
        let id = attachment_id(image);
        if self.asked.insert((pane.to_string(), image)) {
            images.request(
                pane,
                &Attachment {
                    id: id.clone(),
                    kind: "image".into(),
                    mime: Some("image/png".into()),
                    bytes: None,
                    name: None,
                },
            );
        }
        id
    }

    fn kitty(&mut self, buf: &mut Buffer, images: &mut Images, pane: &str, found: &[Seen]) {
        let mut ready: HashMap<u32, u32> = HashMap::new();
        for seen in found {
            let image = seen.slot.image;
            if ready.contains_key(&image) {
                continue;
            }
            let id = self.ask(images, pane, image);
            let (Some(cells), Some(data)) = (images.cells(pane, &id), images.png(pane, &id)) else {
                continue;
            };
            let local = *self.locals.entry((pane.to_string(), image)).or_insert_with(|| {
                self.last += 1;
                self.last
            });
            if self.sent.insert(local) {
                let control = format!("a=T,U=1,f=100,q=2,i={local},c={},r={}", cells.0, cells.1);
                self.out.extend_from_slice(&kitty(&control, data));
            }
            ready.insert(image, local);
        }
        for seen in found {
            let Some(&local) = ready.get(&seen.slot.image) else {
                continue;
            };
            let (Some(text), Some(cell)) =
                (marks(local, seen.slot.row, seen.slot.col), buf.cell_mut(seen.at))
            else {
                continue;
            };
            let ((r, g, b), _) = ink(local);
            cell.set_symbol(&format!("{BASE}{text}"))
                .set_fg(Color::Rgb(r, g, b));
        }
    }

    fn inline(&mut self, buf: &mut Buffer, images: &mut Images, pane: &str, found: &[Seen]) {
        let mut boxes: HashMap<(u32, i32, i32), (Position, Position)> = HashMap::new();
        for seen in found {
            let origin = (
                seen.slot.image,
                i32::from(seen.at.x) - i32::from(seen.slot.col),
                i32::from(seen.at.y) - i32::from(seen.slot.row),
            );
            let corners = boxes.entry(origin).or_insert((seen.at, seen.at));
            corners.0 = Position::new(corners.0.x.min(seen.at.x), corners.0.y.min(seen.at.y));
            corners.1 = Position::new(corners.1.x.max(seen.at.x), corners.1.y.max(seen.at.y));
        }
        for ((image, ox, oy), (from, to)) in boxes {
            let id = self.ask(images, pane, image);
            let Some(cells) = images.cells(pane, &id) else {
                continue;
            };
            let Some((screen, region)) = visible(buf.area, cells, (ox, oy), from, to) else {
                continue;
            };
            if !self.encode(images, pane, &id, image, cells, region) {
                continue;
            }
            let placement = (pane.to_string(), image, screen, region);
            if !self.before.contains(&placement)
                && let Some((_, payload)) = self.encoded.get(&(pane.to_string(), image))
            {
                placed_at(screen.x, screen.y, payload, &mut self.out);
            }
            self.placed.insert(placement);
            for position in screen.positions() {
                if let Some(cell) = buf.cell_mut(position) {
                    cell.set_symbol(" ").set_diff_option(CellDiffOption::Skip);
                }
            }
        }
    }

    fn encode(
        &mut self,
        images: &mut Images,
        pane: &str,
        id: &str,
        image: u32,
        cells: (u16, u16),
        region: Rect,
    ) -> bool {
        let key = (pane.to_string(), image);
        if self.encoded.get(&key).is_some_and(|(at, _)| *at == region) {
            return true;
        }
        let (protocol, cell) = (images.protocol(), images.cell());
        let Some(source) = images.picture(pane, id) else {
            return false;
        };
        let fitted = self
            .fitted
            .entry(key.clone())
            .or_insert_with(|| fit(source, cells, cell));
        let Some(payload) = render(protocol, &fitted.cut(region), (region.width, region.height), cell) else {
            return false;
        };
        self.encoded.insert(key, (region, payload));
        true
    }
}

/// The screen cells a box's seen corners cover, cut to the box, and the part of the box they
/// show. A sixel or iTerm2 picture moves the cursor, so it never takes the screen's last row.
fn visible(
    screen: Rect,
    cells: (u16, u16),
    origin: (i32, i32),
    from: Position,
    to: Position,
) -> Option<(Rect, Rect)> {
    let x = i32::from(from.x) - origin.0;
    let y = i32::from(from.y) - origin.1;
    let width = (i32::from(to.x) - i32::from(from.x) + 1).min(i32::from(cells.0) - x);
    let bottom = i32::from(screen.bottom()) - 1;
    let height = (i32::from(to.y) - i32::from(from.y) + 1)
        .min(i32::from(cells.1) - y)
        .min(bottom - i32::from(from.y));
    if x < 0 || y < 0 || width <= 0 || height <= 0 {
        return None;
    }
    let (x, y, width, height) = (x as u16, y as u16, width as u16, height as u16);
    Some((
        Rect::new(from.x, from.y, width, height),
        Rect::new(x, y, width, height),
    ))
}

fn free(out: &mut Vec<u8>, local: u32) {
    let _ = write!(out, "\x1b_Ga=d,d=I,i={local},q=2\x1b\\");
}
