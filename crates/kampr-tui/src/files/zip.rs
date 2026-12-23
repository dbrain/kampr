//! What an archive holds, read from the directory at its end.

const END: &[u8] = b"PK\x05\x06";
const END64: &[u8] = b"PK\x06\x06";
const ENTRY: &[u8] = b"PK\x01\x02";
/// The end record and the longest comment that may follow it, with the zip64 records before it.
pub const TAIL: u64 = 65_557 + 76;
const ENTRY_LEN: usize = 46;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub name: String,
    pub bytes: u64,
}

pub fn is_archive(path: &str) -> bool {
    let known = [
        "zip", "jar", "war", "aar", "apk", "aab", "whl", "xpi", "epub", "docx", "xlsx", "pptx", "odt", "ods",
    ];
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| known.contains(&ext.to_lowercase().as_str()))
}

/// Where in the file its directory is, from the file's last bytes.
pub fn directory(tail: &[u8]) -> Option<(u64, u64)> {
    let at = tail.windows(4).rposition(|w| w == END)?;
    let end = &tail[at..];
    let (size, start) = (number(end, 12, 4)?, number(end, 16, 4)?);
    if size != u64::from(u32::MAX) && start != u64::from(u32::MAX) {
        return Some((start, size));
    }
    let at = tail[..at].windows(4).rposition(|w| w == END64)?;
    let end = &tail[at..];
    Some((number(end, 48, 8)?, number(end, 40, 8)?))
}

pub fn entries(directory: &[u8]) -> Vec<Held> {
    let mut out = Vec::new();
    let mut rest = directory;
    while rest.starts_with(ENTRY) && rest.len() >= ENTRY_LEN {
        let part = |at| number(rest, at, 2).unwrap_or(0) as usize;
        let (name, extra, comment) = (part(28), part(30), part(32));
        let Some(name) = rest.get(ENTRY_LEN..ENTRY_LEN + name) else {
            break;
        };
        let mut bytes = number(rest, 24, 4).unwrap_or(0);
        if bytes == u64::from(u32::MAX) {
            let from = ENTRY_LEN + name.len();
            let extras = rest.get(from..from + extra).unwrap_or_default();
            bytes = wide_size(extras).unwrap_or(bytes);
        }
        out.push(Held {
            name: String::from_utf8_lossy(name).into_owned(),
            bytes,
        });
        rest = rest
            .get(ENTRY_LEN + name.len() + extra + comment..)
            .unwrap_or_default();
    }
    out
}

fn wide_size(mut extras: &[u8]) -> Option<u64> {
    loop {
        let (id, len) = (number(extras, 0, 2)?, number(extras, 2, 2)? as usize);
        if id == 1 {
            return number(extras, 4, 8);
        }
        extras = extras.get(4 + len..)?;
    }
}

fn number(bytes: &[u8], at: usize, len: usize) -> Option<u64> {
    let bytes = bytes.get(at..at + len)?;
    Some(bytes.iter().rev().fold(0, |n, b| (n << 8) | u64::from(*b)))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An archive's directory and end, with the contents it would describe left out.
    pub fn archive(files: &[(&str, u32)]) -> Vec<u8> {
        let mut directory = Vec::new();
        for (name, bytes) in files {
            let mut entry = vec![0; ENTRY_LEN];
            entry[..4].copy_from_slice(ENTRY);
            entry[24..28].copy_from_slice(&bytes.to_le_bytes());
            entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend(entry);
            directory.extend(name.as_bytes());
        }
        let mut out = b"contents".to_vec();
        out.extend(&directory);
        let mut end = vec![0; 22];
        end[..4].copy_from_slice(END);
        end[12..16].copy_from_slice(&(directory.len() as u32).to_le_bytes());
        end[16..20].copy_from_slice(&8u32.to_le_bytes());
        out.extend(end);
        out
    }

    #[test]
    fn an_archive_lists_what_it_holds() {
        let bytes = archive(&[("a/", 0), ("a/one.txt", 12), ("été", 7)]);
        let (start, size) = directory(&bytes).unwrap();
        let held = entries(&bytes[start as usize..(start + size) as usize]);
        let said: Vec<(&str, u64)> = held.iter().map(|h| (h.name.as_str(), h.bytes)).collect();
        assert_eq!(said, [("a/", 0), ("a/one.txt", 12), ("été", 7)]);
        assert_eq!(directory(b"not an archive"), None);
        assert!(entries(b"PK\x01\x02 cut").is_empty());
    }
}
