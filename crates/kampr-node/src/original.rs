//! A program shown a picture draws a thumbnail of it, sized to its box (Claude Code 2.1.353 draws
//! a 4000x3000 paste as 171x128 at an 8x16 cell): the picture a person opens is the one they
//! pasted, when this node still keeps it (docs/32).

use image::imageops::FilterType;
use image::{ImageReader, RgbImage};
use std::path::{Path, PathBuf};

/// The newest pastes looked at; a thumbnail is drawn moments after its picture is pasted.
const MOST_LOOKED_AT: usize = 64;
/// How far the paste's shape may be from the thumbnail's, which is rounded to whole pixels.
const SHAPE: f64 = 0.03;
/// The mean difference per channel, out of 255, a paste shrunk to the thumbnail's size may have:
/// two filters shrinking one picture differ by a few, two pictures by far more.
const ALIKE: f64 = 12.0;

pub(crate) fn find(pastes: &Path, thumbnail: &[u8]) -> Option<PathBuf> {
    let thumbnail = image::load_from_memory(thumbnail).ok()?.to_rgb8();
    let (width, height) = thumbnail.dimensions();
    let shape = f64::from(width) / f64::from(height.max(1));
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(pastes)
        .ok()?
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    candidates
        .into_iter()
        .take(MOST_LOOKED_AT)
        .map(|(_, path)| path)
        .find(|path| {
            let Some((w, h)) = ImageReader::open(path)
                .ok()
                .and_then(|r| r.with_guessed_format().ok())
                .and_then(|r| r.into_dimensions().ok())
            else {
                return false;
            };
            let theirs = f64::from(w) / f64::from(h.max(1));
            if (theirs - shape).abs() / shape > SHAPE || w < width || h < height {
                return false;
            }
            let Ok(picture) = image::open(path) else {
                return false;
            };
            alike(
                &image::imageops::resize(&picture.to_rgb8(), width, height, FilterType::Triangle),
                &thumbnail,
            )
        })
}

fn alike(a: &RgbImage, b: &RgbImage) -> bool {
    let total: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    (total as f64) / (a.as_raw().len().max(1) as f64) <= ALIKE
}
