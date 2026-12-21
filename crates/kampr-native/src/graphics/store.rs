//! Each picture in its session's directory of pictures, where the attachment route reads it:
//! outside the log, so it outlives the log's trimming and a node restart that replays from a
//! checkpoint.

use super::Change;
use std::path::{Path, PathBuf};

pub(crate) const DIR: &str = "graphics";

/// The ids a picture shrunk to a view's width goes by: a range a program's own ids and the
/// node's counted-down ones do not reach.
const FITS: u32 = 0x4000_0000;

fn files(dir: &Path, image: u32) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("{image}.png")),
        dir.join(format!("{image}.cells")),
    )
}

pub(crate) fn apply(dir: &Path, changes: &[Change]) -> std::io::Result<()> {
    for change in changes {
        match change {
            Change::Stored { image, png, cells } => {
                let (picture, boxed) = files(dir, *image);
                std::fs::create_dir_all(dir)?;
                replace(&picture, png)?;
                replace(&boxed, format!("{}x{}", cells.0, cells.1).as_bytes())?;
            }
            Change::Boxed { image, cells } => {
                let (_, boxed) = files(dir, *image);
                replace(&boxed, format!("{}x{}", cells.0, cells.1).as_bytes())?;
            }
            Change::Derived {
                image,
                from,
                crop,
                cells,
            } => {
                let (picture, boxed) = files(dir, *image);
                let (source, _) = files(dir, *from);
                match crop {
                    None => {
                        let _ = std::fs::remove_file(&picture);
                        if std::fs::hard_link(&source, &picture).is_err() {
                            std::fs::copy(&source, &picture)?;
                        }
                    }
                    Some([x, y, w, h]) => {
                        replace(&picture, &cropped(&std::fs::read(source)?, *x, *y, *w, *h)?)?
                    }
                }
                replace(&boxed, format!("{}x{}", cells.0, cells.1).as_bytes())?;
            }
            Change::Freed(image) => {
                let (picture, boxed) = files(dir, *image);
                let _ = std::fs::remove_file(picture);
                let _ = std::fs::remove_file(boxed);
                let _ = std::fs::remove_file(source(dir, *image));
            }
        }
    }
    Ok(())
}

fn cropped(png: &[u8], x: u32, y: u32, w: u32, h: u32) -> std::io::Result<Vec<u8>> {
    let picture =
        image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(std::io::Error::other)?;
    let mut out = Vec::new();
    picture
        .crop_imm(x, y, w, h)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(std::io::Error::other)?;
    Ok(out)
}

fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

fn source(dir: &Path, image: u32) -> PathBuf {
    dir.join(format!("{image}.from"))
}

fn boxed(path: &Path) -> Option<(u16, u16)> {
    let cells = std::fs::read_to_string(path).ok()?;
    let (cols, rows) = cells.trim().split_once('x')?;
    Some((cols.parse().ok()?, rows.parse().ok()?))
}

/// The picture and its box, columns by rows. A fitted one names the picture it shows, so it goes
/// when that one is freed.
pub fn read(dir: &Path, image: u32) -> Option<(Vec<u8>, (u16, u16))> {
    let (picture, cells) = files(dir, image);
    let cells = boxed(&cells)?;
    let png = match std::fs::read(&picture) {
        Ok(png) => png,
        Err(_) => {
            let from: u32 = std::fs::read_to_string(source(dir, image))
                .ok()?
                .trim()
                .parse()
                .ok()?;
            std::fs::read(files(dir, from).0).ok()?
        }
    };
    Some((png, cells))
}

/// A picture wider than a view, as one the view's width across with its shape kept.
pub(crate) fn fit(dir: &Path, image: u32, cols: u16) -> Option<(u32, (u16, u16))> {
    let (w, h) = boxed(&files(dir, image).1)?;
    let cols = cols.max(1);
    let rows = ((u32::from(h) * u32::from(cols) + u32::from(w) / 2) / u32::from(w.max(1))).max(1) as u16;
    let id = FITS | (image.wrapping_mul(2_654_435_761) ^ u32::from(cols).wrapping_mul(40_503)) & (FITS - 1);
    let path = files(dir, id).1;
    if boxed(&path) != Some((cols, rows)) {
        replace(&source(dir, id), image.to_string().as_bytes()).ok()?;
        replace(&path, format!("{cols}x{rows}").as_bytes()).ok()?;
    }
    Some((id, (cols, rows)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_placement_is_kept_as_its_own_picture_whole_or_cropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        image::RgbImage::new(32, 16)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let derived = |image, crop| Change::Derived {
            image,
            from: 1,
            crop,
            cells: (2, 1),
        };
        apply(
            dir.path(),
            &[
                Change::Stored {
                    image: 1,
                    png: Arc::new(png.clone()),
                    cells: (4, 1),
                },
                derived(2, None),
                derived(3, Some([8, 4, 16, 8])),
            ],
        )
        .unwrap();
        assert_eq!(read(dir.path(), 2), Some((png, (2, 1))));
        let (crop, cells) = read(dir.path(), 3).unwrap();
        let shown = image::load_from_memory(&crop).unwrap();
        assert_eq!(((shown.width(), shown.height()), cells), ((16, 8), (2, 1)));
        apply(dir.path(), &[Change::Freed(1)]).unwrap();
        assert!(
            read(dir.path(), 2).is_some(),
            "a placement outlives the picture it came from"
        );
    }
}
