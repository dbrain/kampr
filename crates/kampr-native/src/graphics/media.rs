//! A transmission's bytes, from wherever kitty lets a program put them, as one PNG.

use super::control::Control;
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use image::{ImageFormat, ImageReader};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

/// kitty cuts its base64 into chunks with no regard for quads, so padding may land mid-stream.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);
/// Raw pixels and compressed streams are bounded before they are believed.
const MOST_RAW: u64 = 64 << 20;
/// What the attachment route serves (`kampr_journal`'s `MAX_BYTES`).
const MOST_PNG: usize = 8 << 20;

#[derive(Debug)]
pub(crate) struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// A temporary file or shared memory that was read, for the terminal to delete.
    pub spent: Option<PathBuf>,
}

/// A kitty error reply's text: the code, a colon, the reason.
pub(crate) type Refusal = String;

pub(crate) fn load(c: &Control, payload: &[u8]) -> Result<Picture, Refusal> {
    let clean: Vec<u8> = payload
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let data = LENIENT
        .decode(&clean)
        .map_err(|_| "EINVAL:the payload is not base64".to_string())?;
    let (bytes, spent) = match c.medium {
        b'd' => (data, None),
        b'f' => (read_file(c, Path::new(utf8(&data)?))?, None),
        b't' => {
            let path = Path::new(utf8(&data)?);
            (read_file(c, path)?, temporary(path).then(|| path.to_path_buf()))
        }
        b's' => {
            let path = shared(utf8(&data)?)?;
            (read_file(c, &path)?, Some(path))
        }
        _ => return Err("EINVAL:unknown transmission medium".into()),
    };
    let bytes = if c.compressed { inflate(&bytes)? } else { bytes };
    let picture = match c.format {
        100 => png(bytes),
        24 | 32 => raw(c, bytes),
        _ => Err("EINVAL:unknown format".into()),
    }?;
    Ok(Picture { spent, ..picture })
}

fn utf8(bytes: &[u8]) -> Result<&str, Refusal> {
    std::str::from_utf8(bytes).map_err(|_| "EINVAL:the path is not UTF-8".to_string())
}

/// kitty's rule for a file it may delete: in a temporary directory and named for the protocol, so
/// a program cannot have the terminal delete any file it names.
fn temporary(path: &Path) -> bool {
    let dirs = [std::env::temp_dir(), "/tmp".into(), "/dev/shm".into()];
    path.to_str().is_some_and(|p| p.contains("tty-graphics-protocol"))
        && !path.components().any(|c| c == std::path::Component::ParentDir)
        && dirs.iter().any(|dir| path.starts_with(dir))
}

#[cfg(target_os = "linux")]
fn shared(name: &str) -> Result<PathBuf, Refusal> {
    let name = name.strip_prefix('/').unwrap_or(name);
    if name.is_empty() || name.contains('/') {
        return Err("EINVAL:not a shared memory name".into());
    }
    Ok(Path::new("/dev/shm").join(name))
}

/// macOS keeps POSIX shared memory out of the filesystem, where a path cannot reach it.
#[cfg(not(target_os = "linux"))]
fn shared(_: &str) -> Result<PathBuf, Refusal> {
    Err("EINVAL:shared memory transmission is not supported on this machine".into())
}

fn read_file(c: &Control, path: &Path) -> Result<Vec<u8>, Refusal> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("ENOENT:{e}"))?;
    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(c.offset)).map_err(|e| format!("EINVAL:{e}"))?;
    let mut bytes = Vec::new();
    file.take(c.size.unwrap_or(MOST_RAW).min(MOST_RAW) + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("EINVAL:{e}"))?;
    if bytes.len() as u64 > MOST_RAW {
        return Err("EFBIG:the file is larger than Kampr keeps".into());
    }
    Ok(bytes)
}

fn inflate(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(bytes)
        .take(MOST_RAW + 1)
        .read_to_end(&mut out)
        .map_err(|_| "EINVAL:the payload does not inflate".to_string())?;
    if out.len() as u64 > MOST_RAW {
        return Err("EFBIG:the picture is larger than Kampr keeps".into());
    }
    Ok(out)
}

fn png(bytes: Vec<u8>) -> Result<Picture, Refusal> {
    if bytes.len() > MOST_PNG {
        return Err("EFBIG:the picture is larger than Kampr keeps".into());
    }
    let (width, height) = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png)
        .into_dimensions()
        .map_err(|_| "EBADPNG:not a PNG".to_string())?;
    Ok(Picture {
        png: bytes,
        width,
        height,
        spent: None,
    })
}

fn raw(c: &Control, bytes: Vec<u8>) -> Result<Picture, Refusal> {
    let (width, height) = (c.width, c.height);
    let depth = if c.format == 24 { 3 } else { 4 };
    if width == 0 || height == 0 || bytes.len() as u64 != u64::from(width) * u64::from(height) * depth {
        return Err("EINVAL:the pixels do not fill the size given".into());
    }
    let picture = match depth {
        3 => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(width, height, bytes).ok_or_else(odd)?),
        _ => {
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, bytes).ok_or_else(odd)?)
        }
    };
    let mut png = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|_| "EINVAL:the pixels could not be encoded".to_string())?;
    if png.len() > MOST_PNG {
        return Err("EFBIG:the picture is larger than Kampr keeps".into());
    }
    Ok(Picture {
        png,
        width,
        height,
        spent: None,
    })
}

fn odd() -> Refusal {
    "EINVAL:the pixels do not fill the size given".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::control::parse;

    fn loads(keys: &str, payload: &[u8]) -> Result<(u32, u32), String> {
        let c = parse(keys.as_bytes()).unwrap().0;
        load(&c, payload).map(|p| {
            assert!(p.png.starts_with(b"\x89PNG"));
            (p.width, p.height)
        })
    }

    type Case = (&'static str, String, Result<(u32, u32), &'static str>);

    #[test]
    fn takes_every_shape_a_program_may_send() {
        let png = {
            let mut out = Vec::new();
            image::RgbImage::new(3, 2)
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .unwrap();
            out
        };
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), &png).unwrap();
        let zipped = {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            std::io::Write::write_all(&mut z, &[9; 12]).unwrap();
            z.finish().unwrap()
        };
        let cases: [Case; 7] = [
            ("i=31,s=1,v=1,a=q,t=d,f=24", "AAAA".into(), Ok((1, 1))),
            ("a=T,f=100", b64(&png), Ok((3, 2))),
            ("a=T,f=100", b64(&png).trim_end_matches('=').into(), Ok((3, 2))),
            (
                "a=T,f=100,t=f",
                b64(file.path().to_str().unwrap().as_bytes()),
                Ok((3, 2)),
            ),
            ("a=T,f=24,s=2,v=2,o=z", b64(&zipped), Ok((2, 2))),
            ("a=T,f=32,s=2,v=2", b64(&[0; 12]), Err("EINVAL")),
            (
                "a=q,f=24,s=1,v=1,t=s",
                b64(b"/kampr-no-such-shm"),
                Err(if cfg!(target_os = "linux") {
                    "ENOENT"
                } else {
                    "EINVAL"
                }),
            ),
        ];
        for (keys, payload, want) in cases {
            let got = loads(keys, payload.as_bytes());
            match want {
                Ok(size) => assert_eq!(got, Ok(size), "{keys}"),
                Err(code) => assert!(
                    got.as_ref().is_err_and(|e| e.starts_with(code)),
                    "{keys}: {got:?}"
                ),
            }
        }
        assert!(loads("a=T,f=100", b"bm9wZQ==").is_err_and(|e| e.starts_with("EBADPNG")));
        assert!(
            loads("a=T,f=100,t=f", b64(b"/nowhere/at/all").as_bytes())
                .is_err_and(|e| e.starts_with("ENOENT"))
        );
    }
}
