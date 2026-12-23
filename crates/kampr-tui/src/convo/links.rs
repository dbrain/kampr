//! What in a transcript can be opened: a web address, or a file on the machine the pane is on.
//! The rules are the web client's (`md/Urls.kt`, `PathTokens.kt`), so the same words are links on both.

use std::ops::Range;

const SCHEMES: [&str; 2] = ["https://", "http://"];
const URL_TAIL: &str = ".,;:!?*_~'\"";
const PATH_TAIL: &str = ".,;:!?)'\"";
const NOT_IN_A_PATH: &str = "<>\"'`|*?{}$;=()[],";
const LONGEST_PATH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    Url(String),
    Path(String),
}

/// Every target in running prose, in order.
pub(super) fn found(text: &str) -> Vec<(Range<usize>, Target)> {
    let mut out = Vec::new();
    let mut before: Option<char> = None;
    let mut next = 0;
    for (at, c) in text.char_indices() {
        if at >= next {
            let hit = match before {
                Some(b) if b.is_alphanumeric() => None,
                _ => url_at(&text[at..]).map(|url| (url.len(), Target::Url(url.to_string()))),
            }
            .or_else(|| match before {
                Some(b) if !b.is_whitespace() && !"([\"'".contains(b) => None,
                _ => path_at(&text[at..]).map(|(len, path)| (len, Target::Path(path))),
            });
            if let Some((len, target)) = hit {
                next = at + len;
                out.push((at..next, target));
            }
        }
        before = Some(c);
    }
    out
}

fn url_at(text: &str) -> Option<&str> {
    let scheme = SCHEMES.into_iter().find(|s| {
        text.get(..s.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(s))
    })?;
    let end = text
        .find(|c: char| c.is_whitespace() || c.is_control() || "<>\"`".contains(c))
        .unwrap_or(text.len());
    let mut url = &text[..end];
    while let Some(last) = url.chars().next_back().filter(|_| url.len() > scheme.len()) {
        let unopened = last == ')' && url.matches(')').count() > url.matches('(').count();
        if !URL_TAIL.contains(last) && !unopened {
            break;
        }
        url = &url[..url.len() - last.len_utf8()];
    }
    (url.len() > scheme.len()).then_some(url)
}

fn path_at(text: &str) -> Option<(usize, String)> {
    let first = text.chars().next()?;
    if !first.is_alphanumeric() && !"/~._".contains(first) {
        return None;
    }
    let end = text
        .find(|c: char| c.is_whitespace() || c == '`')
        .unwrap_or(text.len());
    let token = text[..end].trim_end_matches(|c| PATH_TAIL.contains(c));
    Some((token.len(), as_path(token, true)?))
}

/// `bare` is a word of prose, where a slash is common English and a dotted word an abbreviation, so
/// only an anchored path or a nested one ending in an extension is taken. A code span is somebody
/// saying "this is a name", so there a lone file name will do. A line written after it is kept.
pub(super) fn as_path(token: &str, bare: bool) -> Option<String> {
    let path = without_line(token);
    if path.len() < 2 || path.len() > LONGEST_PATH {
        return None;
    }
    if path
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || NOT_IN_A_PATH.contains(c))
    {
        return None;
    }
    if path.contains("://") || path.starts_with("//") || path.contains("::") {
        return None;
    }
    let inner = path.strip_prefix('/').unwrap_or(path);
    let segments: Vec<&str> = inner.strip_suffix('/').unwrap_or(inner).split('/').collect();
    if segments.iter().any(|s| s.is_empty()) || !segments.iter().any(|s| s.chars().any(char::is_alphabetic)) {
        return None;
    }
    let anchored = ["/", "~/", "./", "../"].iter().any(|a| path.starts_with(a));
    let named = segments.last().is_some_and(|s| extension(s));
    let taken = match () {
        _ if anchored => path != "./" && path != "../",
        _ if path.contains('/') || !bare => named,
        _ => false,
    };
    taken.then(|| token.to_string())
}

fn extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// `src/main.rs:12:4` names `src/main.rs`.
fn without_line(token: &str) -> &str {
    let mut path = token;
    while let Some((head, line)) = path.rsplit_once(':') {
        if line.is_empty() || !line.chars().all(|c| c.is_ascii_digit()) {
            break;
        }
        path = head;
    }
    path
}

/// A written link's destination. The brackets say it is one, so a file needs no shape of a path; only
/// a scheme makes it something else, and the one scheme opened is the web's.
pub(super) fn written(dest: &str) -> Option<Target> {
    if let Some(url) = url_at(dest) {
        return Some(Target::Url(url.to_string()));
    }
    let scheme = dest
        .split_once(':')
        .is_some_and(|(s, _)| s.starts_with(|c: char| c.is_ascii_alphabetic()) && !s.contains(['/', '.']));
    let path = dest.split(['#', '?']).next().unwrap_or_default();
    if scheme || path.is_empty() || path.starts_with("//") || path.chars().any(char::is_control) {
        return None;
    }
    Some(Target::Path(path.replace("%20", " ")))
}

/// What the node is asked for: it refuses a path that is neither absolute nor under `~/`, so a
/// relative one is read from the pane's own directory.
pub fn resolve(path: &str, cwd: Option<&str>) -> String {
    if path.starts_with('/') || path.starts_with("~/") {
        return path.to_string();
    }
    let base = cwd.filter(|c| c.starts_with(['/', '~'])).unwrap_or("~");
    let mut parts: Vec<&str> = base.trim_end_matches('/').split('/').collect();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." if parts.len() > 1 => {
                parts.pop();
            }
            ".." => {}
            name => parts.push(name),
        }
    }
    match parts.join("/") {
        joined if joined.is_empty() => "/".to_string(),
        joined => joined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_names_addresses_and_files_without_the_sentences_punctuation() {
        let url = |s: &str| Target::Url(s.into());
        let path = |s: &str| Target::Path(s.into());
        for (text, want) in [
            ("see https://a.dev/x_(1), then", vec![url("https://a.dev/x_(1)")]),
            ("(https://a.dev/b)", vec![url("https://a.dev/b")]),
            (
                "edit ./a.sh. and src/main.rs:12:4",
                vec![path("./a.sh"), path("src/main.rs:12:4")],
            ),
            ("and/or 1/2 e.g. v1.2 main.rs", vec![]),
            (
                "/etc/hosts ~/notes.md",
                vec![path("/etc/hosts"), path("~/notes.md")],
            ),
            ("javascript:alert(1) file:///etc/passwd", vec![]),
        ] {
            let got: Vec<Target> = found(text).into_iter().map(|(_, t)| t).collect();
            assert_eq!(got, want, "{text}");
        }
        assert_eq!(as_path("main.rs", false).as_deref(), Some("main.rs"));
    }

    #[test]
    fn a_written_link_goes_to_the_web_or_to_a_file_and_nowhere_else() {
        for (dest, want) in [
            ("https://a.dev", Some(Target::Url("https://a.dev".into()))),
            ("docs/a%20b.md#part", Some(Target::Path("docs/a b.md".into()))),
            ("Makefile", Some(Target::Path("Makefile".into()))),
            ("javascript:x", None),
            ("mailto:a@b.c", None),
            ("#part", None),
            ("//evil.example/x", None),
        ] {
            assert_eq!(written(dest), want, "{dest}");
        }
    }

    #[test]
    fn a_relative_path_is_read_from_the_panes_directory() {
        for (path, cwd, want) in [
            ("src/a.rs", Some("/home/x/p"), "/home/x/p/src/a.rs"),
            ("../b", Some("/home/x/p/"), "/home/x/b"),
            ("./c", None, "~/c"),
            ("/abs", Some("/home"), "/abs"),
            ("../../../z", Some("/a"), "/z"),
        ] {
            assert_eq!(resolve(path, cwd), want);
        }
    }
}
