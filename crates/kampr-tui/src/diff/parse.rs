use super::{Change, FileDiff, Hunk, Kind, Line, intra};

/// What stands before the first file: a commit's own heading and message.
pub fn message(patch: &str) -> &str {
    let mut at = 0;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --") {
            return &patch[..at];
        }
        at += line.len();
    }
    patch
}

/// The patch that took away a file which read `was`.
pub fn deleted(path: &str, was: &str) -> String {
    let path = path.trim_start_matches('/');
    let count = was.lines().count();
    let mut patch = format!("diff --git a/{path} b/{path}\ndeleted file mode 100644\n");
    if count > 0 {
        patch.push_str(&format!("--- a/{path}\n+++ /dev/null\n@@ -1,{count} +0,0 @@\n"));
    }
    for line in was.lines() {
        patch.push_str(&format!("-{line}\n"));
    }
    patch
}

pub fn parse(patch: &str) -> Vec<FileDiff> {
    let headed = ["diff --", "@@", "*** ", "+++ "];
    let bare = !patch.lines().any(|l| headed.iter().any(|h| l.starts_with(h)));
    let mut reader = Reader {
        body: bare && patch.lines().any(|l| l.starts_with(['+', '-'])),
        ..Reader::default()
    };
    let mut lines = patch.lines().peekable();
    while let Some(line) = lines.next() {
        let next = lines.peek().copied().unwrap_or_default();
        reader.line(line, next);
    }
    reader.done()
}

#[derive(Default)]
struct Reader {
    files: Vec<FileDiff>,
    /// Lines the open hunk still owes each side, where its header said how many.
    owed: Option<(u32, u32)>,
    at: Option<(u32, u32)>,
    /// How many files a merge was made from, which is how many signs each line begins with.
    parents: usize,
    codex: bool,
    /// The current file's hunks have begun, so `--- ` with nothing owed starts another file.
    body: bool,
}

impl Reader {
    fn line(&mut self, line: &str, next: &str) {
        if self.owed.is_some_and(|(old, new)| old > 0 || new > 0) || (self.body && line.starts_with('\\')) {
            return self.content(line);
        }
        if let Some(rest) = line.strip_prefix("*** ") {
            return self.envelope(rest);
        }
        if let Some(rest) = line.strip_prefix("diff --") {
            return self.open(named(rest));
        }
        if line.starts_with("@@") {
            return self.hunk(line);
        }
        if line.starts_with("--- ") && next.starts_with("+++ ") {
            if self.body || self.files.is_empty() {
                self.open(String::new());
            }
            return self.side(&line[4..], true);
        }
        if let Some(path) = line.strip_prefix("+++ ")
            && !self.body
            && !self.files.is_empty()
        {
            return self.side(path, false);
        }
        if self.body || self.codex {
            return self.loose(line);
        }
        self.about(line);
    }

    fn open(&mut self, path: String) {
        self.files.push(FileDiff {
            path,
            ..FileDiff::default()
        });
        self.body = false;
        self.owed = None;
        self.at = None;
        self.parents = 1;
    }

    fn file(&mut self) -> &mut FileDiff {
        if self.files.is_empty() {
            self.open(String::new());
        }
        self.files.last_mut().expect("a file was just opened")
    }

    fn envelope(&mut self, said: &str) {
        self.codex = true;
        let kinds = [
            ("Update File: ", Change::Modified),
            ("Add File: ", Change::Added),
            ("Delete File: ", Change::Deleted),
        ];
        for (mark, change) in kinds {
            if let Some(path) = said.strip_prefix(mark) {
                self.open(path.trim().into());
                self.file().change = change;
            }
        }
        if let Some(path) = said.strip_prefix("Move to: ") {
            let file = self.file();
            file.from = Some(std::mem::replace(&mut file.path, path.trim().into()));
            file.change = Change::Renamed;
        }
        self.body = false;
    }

    fn side(&mut self, said: &str, old: bool) {
        let said = said.split('\t').next().unwrap_or_default();
        let missing = said == "/dev/null";
        let path = unquoted(said);
        let path = path
            .strip_prefix(if old { "a/" } else { "b/" })
            .map(str::to_owned)
            .unwrap_or(path);
        let file = self.file();
        match (missing, old) {
            (true, true) => file.change = Change::Added,
            (true, false) => file.change = Change::Deleted,
            (false, true) if file.path.is_empty() => file.path = path,
            (false, true) => {}
            (false, false) => {
                if !file.path.is_empty()
                    && file.path != path
                    && file.from.is_none()
                    && file.change != Change::Added
                {
                    file.from = Some(std::mem::take(&mut file.path));
                    file.change = Change::Renamed;
                }
                file.path = path;
            }
        }
    }

    /// The lines git writes between a file's heading and its first hunk.
    fn about(&mut self, line: &str) {
        let Some(file) = self.files.last_mut() else { return };
        if line.starts_with("new file") {
            file.change = Change::Added;
        } else if line.starts_with("deleted file") {
            file.change = Change::Deleted;
        } else if let Some(from) = line
            .strip_prefix("rename from ")
            .or(line.strip_prefix("copy from "))
        {
            file.from = Some(unquoted(from));
            file.change = Change::Renamed;
        } else if let Some(to) = line.strip_prefix("rename to ").or(line.strip_prefix("copy to ")) {
            file.path = unquoted(to);
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            file.binary = true;
        }
    }

    fn hunk(&mut self, line: &str) {
        self.file();
        let marks = line.bytes().take_while(|b| *b == b'@').count();
        let fence = &line[..marks];
        let rest = line[marks..].trim_start();
        let (range, context) = match rest.split_once(fence) {
            Some((range, context)) => (range.trim(), context.trim()),
            None => ("", rest),
        };
        let spans: Vec<(u32, u32)> = range.split(' ').filter_map(numbers).collect();
        self.parents = marks.saturating_sub(1).max(1);
        let known = spans.len() == marks;
        // A merge owes each parent a count of its own; its lines are read until the next heading.
        self.owed = (known && marks == 2).then(|| (spans[0].1, spans[1].1));
        self.at = known.then(|| (spans[0].0, spans[marks - 1].0));
        self.body = true;
        let hunk = Hunk {
            range: match known {
                true => format!("{fence} {range} {fence}"),
                false => String::new(),
            },
            context: context.into(),
            lines: Vec::new(),
        };
        self.file().hunks.push(hunk);
    }

    fn loose(&mut self, line: &str) {
        if self.owed.is_some() && self.parents == 1 {
            return;
        }
        self.content(line);
    }

    fn content(&mut self, line: &str) {
        self.file();
        self.body = true;
        let signs: String = line.chars().take(self.parents.max(1)).collect();
        let kind = match signs.as_bytes() {
            [b'\\', ..] => Kind::Note,
            signs if signs.contains(&b'+') => Kind::Added,
            signs if signs.contains(&b'-') => Kind::Removed,
            _ => Kind::Context,
        };
        let text = match kind {
            Kind::Note => line.trim_start_matches(['\\', ' ']),
            // An agent's patch may leave a blank line blank, with no space to say it is context.
            _ if signs.trim_matches([' ', '+', '-']).is_empty() => &line[signs.len()..],
            _ => line,
        };
        let merge = self.parents > 1;
        let (old, new) = self.numbers(kind);
        if let Some((o, n)) = self.owed.as_mut() {
            *o = o.saturating_sub(u32::from(old.is_some()));
            *n = n.saturating_sub(u32::from(new.is_some()));
        }
        let line = Line {
            kind,
            old: old.filter(|_| !merge),
            new,
            text: text.into(),
            marks: Vec::new(),
        };
        let file = self.file();
        file.added += usize::from(kind == Kind::Added);
        file.removed += usize::from(kind == Kind::Removed);
        if file.hunks.is_empty() {
            file.hunks.push(Hunk::default());
        }
        if let Some(hunk) = file.hunks.last_mut() {
            hunk.lines.push(line);
        }
    }

    fn numbers(&mut self, kind: Kind) -> (Option<u32>, Option<u32>) {
        let Some((old, new)) = self.at.as_mut() else {
            return (None, None);
        };
        let take = |on: bool, at: &mut u32| {
            on.then(|| {
                *at += 1;
                *at - 1
            })
        };
        (
            take(matches!(kind, Kind::Context | Kind::Removed), old),
            take(matches!(kind, Kind::Context | Kind::Added), new),
        )
    }

    fn done(mut self) -> Vec<FileDiff> {
        for file in &mut self.files {
            file.hunks.retain(|hunk| !hunk.lines.is_empty());
            for hunk in &mut file.hunks {
                intra::mark(&mut hunk.lines);
            }
        }
        self.files
            .retain(|f| !f.path.is_empty() || !f.hunks.is_empty() || f.binary);
        self.files
    }
}

fn numbers(said: &str) -> Option<(u32, u32)> {
    let said = said.strip_prefix(['-', '+'])?;
    match said.split_once(',') {
        Some((at, count)) => Some((at.parse().ok()?, count.parse().ok()?)),
        None => Some((said.parse().ok()?, 1)),
    }
}

/// The path in `git a/x b/x` or `cc x`. The first is only readable where both names are one, which
/// is also the only time nothing below it says the name again.
fn named(heading: &str) -> String {
    if let Some(path) = heading.strip_prefix("cc ").or(heading.strip_prefix("combined ")) {
        return unquoted(path);
    }
    let Some(both) = heading.strip_prefix("git ") else {
        return String::new();
    };
    let half = both.len() / 2;
    let (Some(old), Some(new)) = (both.get(..half), both.get(half + 1..)) else {
        return String::new();
    };
    let (old, new) = (unquoted(old), unquoted(new));
    match (old.strip_prefix("a/"), new.strip_prefix("b/")) {
        (Some(old), Some(new)) if old == new => new.to_owned(),
        _ => String::new(),
    }
}

/// Git writes a name with anything unusual in it as a C string.
fn unquoted(said: &str) -> String {
    let Some(inner) = said.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return said.to_owned();
    };
    let mut out = Vec::new();
    let mut bytes = inner.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(d @ b'0'..=b'7') => {
                let mut value = u32::from(d - b'0');
                for _ in 0..2 {
                    if let Some(d) = bytes.next_if(|b| (b'0'..=b'7').contains(b)) {
                        value = value * 8 + u32::from(d - b'0');
                    }
                }
                out.push(value as u8);
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Shape<'a> = (&'a str, Option<&'a str>, Change, usize, usize);

    fn shape(file: &FileDiff) -> Shape<'_> {
        (
            &file.path,
            file.from.as_deref(),
            file.change,
            file.added,
            file.removed,
        )
    }

    #[test]
    fn every_kind_of_patch_names_its_files_and_counts_its_lines() {
        let table: &[(&str, &str, &[Shape])] = &[
            (
                "git",
                "commit abc\n\n    why\n\ndiff --git a/x.rs b/x.rs\nindex 1..2 100644\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,2 @@ fn a\n one\n-two\n+three\ndiff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1 @@\n+hi\n\\ No newline at end of file\n",
                &[
                    ("x.rs", None, Change::Modified, 1, 1),
                    ("n", None, Change::Added, 1, 0),
                ],
            ),
            (
                "rename, binary and mode",
                "diff --git a/old b/new\nsimilarity index 100%\nrename from old\nrename to new\ndiff --git a/p.png b/p.png\nBinary files a/p.png and b/p.png differ\ndiff --git a/run b/run\nold mode 100644\nnew mode 100755\n",
                &[
                    ("new", Some("old"), Change::Renamed, 0, 0),
                    ("p.png", None, Change::Modified, 0, 0),
                    ("run", None, Change::Modified, 0, 0),
                ],
            ),
            (
                "a removed line that looks like a heading",
                "--- a/q.sql\n+++ b/q.sql\n@@ -1,2 +1,1 @@\n--- a comment\n-++ b\n+++ c\n--- a/z\n+++ b/z\n@@ -1 +0,0 @@\n-z\n",
                &[
                    ("q.sql", None, Change::Modified, 1, 2),
                    ("z", None, Change::Modified, 0, 1),
                ],
            ),
            (
                "codex",
                "*** Begin Patch\n*** Update File: src/a.py\n@@ def go\n-x\n+y\n*** Add File: b\n+one\n+two\n*** Update File: c\n*** Move to: d\n@@\n+z\n*** End Patch\n",
                &[
                    ("src/a.py", None, Change::Modified, 1, 1),
                    ("b", None, Change::Added, 2, 0),
                    ("d", Some("c"), Change::Renamed, 1, 0),
                ],
            ),
            ("no heading", " a\n-b\n+c", &[("", None, Change::Modified, 1, 1)]),
            (
                "hunk alone",
                "@@ -4 +4 @@\n-b\n+c",
                &[("", None, Change::Modified, 1, 1)],
            ),
            (
                "quoted",
                "diff --git \"a/\\303\\251 x\" \"b/\\303\\251 x\"\nold mode 1\n",
                &[("é x", None, Change::Modified, 0, 0)],
            ),
            (
                "merge",
                "diff --cc m.rs\nindex 1,2..3\n--- a/m.rs\n+++ b/m.rs\n@@@ -1,2 -1,2 +1,2 @@@\n  same\n- ours\n -theirs\n++both\n",
                &[("m.rs", None, Change::Modified, 1, 2)],
            ),
            ("nothing", "", &[]),
            ("prose", "no patch here\nat all", &[]),
        ];
        for (name, patch, files) in table {
            let got = parse(patch);
            assert_eq!(got.iter().map(shape).collect::<Vec<_>>(), *files, "{name}");
        }
    }

    #[test]
    fn lines_carry_both_numbers_and_blank_context_survives() {
        let got = parse("@@ -10,4 +20,4 @@ fn go() {\n a\n-b\n+c\n\n d\n");
        let hunk = &got[0].hunks[0];
        assert_eq!(
            (hunk.range.as_str(), hunk.context.as_str()),
            ("@@ -10,4 +20,4 @@", "fn go() {")
        );
        let numbers: Vec<_> = hunk
            .lines
            .iter()
            .map(|l| (l.old, l.new, l.text.as_str()))
            .collect();
        assert_eq!(
            numbers,
            [
                (Some(10), Some(20), "a"),
                (Some(11), None, "b"),
                (None, Some(21), "c"),
                (Some(12), Some(22), ""),
                (Some(13), Some(23), "d"),
            ]
        );
    }

    #[test]
    fn a_deleted_file_is_every_line_it_had() {
        let got = parse(&deleted("/r/a.rs", "one\ntwo\n"));
        assert_eq!(shape(&got[0]), ("r/a.rs", None, Change::Deleted, 0, 2));
        assert_eq!(
            shape(&parse(&deleted("e", ""))[0]),
            ("e", None, Change::Deleted, 0, 0)
        );
    }

    #[test]
    fn a_commit_message_ends_where_its_files_begin() {
        assert_eq!(
            message("commit a\n\n  why\ndiff --git a/x b/x\n"),
            "commit a\n\n  why\n"
        );
        assert_eq!(message("commit a\n"), "commit a\n");
    }
}
