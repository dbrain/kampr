//! Paths in what a conversation says, found where they were drawn.

use super::place_in;
use crate::image::image_mime;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

/// Each path on screen in `area`, underlined, and the cells it is in.
pub fn mark(buf: &mut Buffer, area: Rect) -> Vec<(String, Rect)> {
    let mut out = Vec::new();
    for y in area.y..area.bottom() {
        let mut word = String::new();
        let mut from = area.x;
        for x in area.x..=area.right() {
            let symbol = match x < area.right() {
                true => buf[(x, y)].symbol(),
                false => " ",
            };
            if !symbol.chars().all(ends) {
                if word.is_empty() {
                    from = x;
                }
                word.push_str(symbol);
                continue;
            }
            let said = word.trim_end_matches(['.', ':', ';', '!', '?']);
            // Cut by the edge of the pane, it is the beginning of some other name.
            if is_path(said) && x < area.right() {
                let rect = Rect {
                    x: from,
                    y,
                    width: said.chars().count() as u16,
                    height: 1,
                };
                for x in rect.x..rect.right() {
                    buf[(x, y)].modifier.insert(Modifier::UNDERLINED);
                }
                out.push((said.to_owned(), rect));
            }
            word.clear();
        }
    }
    out
}

fn ends(c: char) -> bool {
    c.is_whitespace() || "\"'`()[]{}<>,|│·".contains(c)
}

fn is_path(word: &str) -> bool {
    if word.contains("://") || word.contains(['…', '*', '=', '@', '$']) || !word.is_ascii() {
        return false;
    }
    let (path, _) = place_in(word);
    let name = path.rsplit('/').next().unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let has_ext = (1..=8).contains(&ext.len())
        && ext.starts_with(|c: char| c.is_ascii_alphabetic())
        && ext.chars().all(|c| c.is_ascii_alphanumeric());
    if !path.contains('/') {
        return has_ext && !path.starts_with('.') && (known(name) || image_mime(name).is_some());
    }
    let rooted = ["/", "~/", "./", "../"].iter().any(|lead| path.starts_with(lead));
    let deep = path.trim_matches('/').contains('/');
    has_ext || (rooted && deep)
}

/// A bare word is only a file where its ending is one files have: `e.g` and `Foo.bar` are not.
fn known(name: &str) -> bool {
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    matches!(ext, "md" | "txt" | "log" | "csv" | "lock") || crate::syntax::of_name(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_told_from_prose() {
        let table: &[(&str, &[&str])] = &[
            ("  ✓ Read · /home/op/a.rs · 12 lines · done", &["/home/op/a.rs"]),
            (
                "see src/app/mod.rs:42:7, and README.md. ",
                &["src/app/mod.rs:42:7", "README.md"],
            ),
            ("edit `Cargo.toml` (or ~/x/y)", &["Cargo.toml", "~/x/y"]),
            ("and/or either 1/2 e.g. foo.bar https://a.b/c.rs", &[]),
            ("a/b is a ratio, /tmp is a folder", &[]),
            ("src/very/long/nam….rs", &[]),
            ("the end is cut src/app/mod.r", &[]),
        ];
        for (line, wanted) in table {
            let area = Rect::new(0, 0, line.chars().count() as u16, 1);
            let mut buf = Buffer::empty(area);
            buf.set_string(0, 0, line, ratatui::style::Style::default());
            let got = mark(&mut buf, area);
            let said: Vec<&str> = got.iter().map(|(path, _)| path.as_str()).collect();
            assert_eq!(said, *wanted, "{line}");
        }
    }
}
