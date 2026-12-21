//! `history.search`'s scan (docs/30 §3): Kampr session logs read newest session first, a line a
//! hit when it holds every word of the query once its colour and cursor codes are gone.

use serde::Serialize;
use std::io::Read;
use std::path::PathBuf;
use std::time::Instant;

const PER_SESSION: usize = 3;
const CHUNK: usize = 64 * 1024;
/// A line longer than this is a screen drawn without newlines, and is cut rather than carried.
const LONGEST_LINE: usize = 16 * 1024;
const SHOWN: usize = 400;

pub(crate) struct Source {
    pub pane: String,
    pub dir: PathBuf,
    pub ended: bool,
    pub title: String,
}

pub(crate) struct Limits {
    pub max_bytes: u64,
    pub deadline: Instant,
    pub max_hits: usize,
}

#[derive(Debug, Serialize)]
pub(crate) struct Hit {
    pub pane: String,
    pub line: String,
    pub ended: bool,
    pub title: String,
}

#[derive(Debug, Default)]
pub(crate) struct Found {
    pub hits: Vec<Hit>,
    pub total: u64,
    pub scanned_bytes: u64,
    pub stopped: Option<&'static str>,
}

pub(crate) fn scan(sources: &[Source], query: &str, limits: &Limits) -> Found {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut found = Found::default();
    if words.is_empty() {
        return found;
    }
    for source in sources {
        if let Some(stopped) = scan_one(source, &words, limits, &mut found) {
            found.stopped = Some(stopped);
            break;
        }
    }
    found
}

fn scan_one(source: &Source, words: &[String], limits: &Limits, found: &mut Found) -> Option<&'static str> {
    let mut mine = 0;
    let mut line: Vec<u8> = Vec::new();
    let mut matched = |line: &[u8], found: &mut Found| {
        let text = plain(line);
        let lower = text.to_lowercase();
        if !words.iter().all(|w| lower.contains(w.as_str())) {
            return;
        }
        found.total += 1;
        if mine < PER_SESSION && found.hits.len() < limits.max_hits {
            mine += 1;
            found.hits.push(Hit {
                pane: source.pane.clone(),
                line: text.chars().take(SHOWN).collect(),
                ended: source.ended,
                title: source.title.clone(),
            });
        }
    };
    let segments = kampr_keep::segments(&source.dir).unwrap_or_default();
    let mut buf = vec![0u8; CHUNK];
    for offset in segments {
        let Ok(mut file) = std::fs::File::open(source.dir.join(kampr_keep::segment_name(offset))) else {
            continue;
        };
        loop {
            if Instant::now() >= limits.deadline {
                return Some("timeout");
            }
            let room = limits.max_bytes.saturating_sub(found.scanned_bytes);
            if room == 0 {
                let more = file.read(&mut buf[..1]).unwrap_or(0) > 0;
                return more.then_some("bytes");
            }
            let take = (room as usize).min(CHUNK);
            let n = match file.read(&mut buf[..take]) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            found.scanned_bytes += n as u64;
            for piece in buf[..n].split_inclusive(|b| *b == b'\n') {
                if line.len() < LONGEST_LINE {
                    line.extend_from_slice(&piece[..piece.len().min(LONGEST_LINE - line.len())]);
                }
                if piece.ends_with(b"\n") {
                    matched(&line, found);
                    line.clear();
                }
            }
        }
    }
    if !line.is_empty() {
        matched(&line, found);
    }
    None
}

/// What the line showed: escape sequences and control characters gone, and of a line a carriage
/// return wrote over, the last part written.
pub(crate) fn plain(line: &[u8]) -> String {
    let text = String::from_utf8_lossy(line);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+' | '#' | '%') => {
                    chars.next();
                }
                _ => {}
            },
            '\r' if chars.peek().is_some_and(|n| *n != '\n') => out.clear(),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    kampr_core::placeholder::spaced(out.trim_end()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn colour_cursor_and_titles_are_not_what_the_line_said() {
        for (raw, said) in [
            (&b"\x1b[31mneedle\x1b[0m-in-red now\r\n"[..], "needle-in-red now"),
            (b"\x1b]0;a title\x07$ ls\r\n", "$ ls"),
            (b"\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\n", "link"),
            (b"10%\r50%\r100% done\n", "100% done"),
            (b"\x1b(Bplain\x1b[?25l\n", "plain"),
            (
                "a\u{10EEEE}\u{305}\u{305}\u{10EEEE}\u{305}\u{30d}b\u{305}\n".as_bytes(),
                "a  b\u{305}",
            ),
        ] {
            assert_eq!(plain(raw), said, "{:?}", String::from_utf8_lossy(raw));
        }
    }
}
