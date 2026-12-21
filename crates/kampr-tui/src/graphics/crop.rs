use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};
use ratatui::layout::Rect;

/// A picture scaled to fit its box keeping its aspect ratio, and where it sits once centred.
pub struct Fitted {
    image: RgbaImage,
    offset: (i64, i64),
    cell: (u32, u32),
}

pub fn fit(source: &DynamicImage, cells: (u16, u16), cell: (u16, u16)) -> Fitted {
    let cell = (u32::from(cell.0.max(1)), u32::from(cell.1.max(1)));
    let room = (u32::from(cells.0) * cell.0, u32::from(cells.1) * cell.1);
    let (w, h) = (source.width().max(1), source.height().max(1));
    let scale = (f64::from(room.0) / f64::from(w)).min(f64::from(room.1) / f64::from(h));
    let size = (
        ((f64::from(w) * scale).round() as u32).clamp(1, room.0.max(1)),
        ((f64::from(h) * scale).round() as u32).clamp(1, room.1.max(1)),
    );
    Fitted {
        image: source
            .resize_exact(size.0, size.1, FilterType::Triangle)
            .to_rgba8(),
        offset: (
            i64::from(room.0.saturating_sub(size.0) / 2),
            i64::from(room.1.saturating_sub(size.1) / 2),
        ),
        cell,
    }
}

impl Fitted {
    /// The part of the box under `region`, in the box's cells.
    pub fn cut(&self, region: Rect) -> DynamicImage {
        let (cw, ch) = self.cell;
        let mut canvas = RgbaImage::new(u32::from(region.width) * cw, u32::from(region.height) * ch);
        image::imageops::overlay(
            &mut canvas,
            &self.image,
            self.offset.0 - i64::from(u32::from(region.x) * cw),
            self.offset.1 - i64::from(u32::from(region.y) * ch),
        );
        DynamicImage::ImageRgba8(canvas)
    }
}

pub fn crop(source: &DynamicImage, cells: (u16, u16), cell: (u16, u16), region: Rect) -> DynamicImage {
    fit(source, cells, cell).cut(region)
}
