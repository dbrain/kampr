use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;

/// `base64url-no-pad` of the fields a path form is made of.
pub fn id(fields: &[&str]) -> String {
    URL_SAFE_NO_PAD.encode(fields.join("\u{1f}"))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Listing {
    pub path: String,
    pub parent: Option<String>,
    pub home: Option<String>,
    pub entries: Vec<Entry>,
    pub truncated: bool,
    pub repo: Option<Head>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub name: String,
    pub kind: String,
    pub target_kind: Option<String>,
    pub bytes: Option<u64>,
    pub mtime: Option<i64>,
    pub git: Option<String>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == "dir" || self.target_kind.as_deref() == Some("dir")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Head {
    pub root: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub changed: usize,
}

impl Head {
    pub fn said(&self) -> String {
        let mut said = match (&self.branch, &self.head) {
            (Some(branch), _) => branch.clone(),
            (None, Some(head)) => format!("detached at {}", head.chars().take(9).collect::<String>()),
            (None, None) => "no commits yet".into(),
        };
        if self.ahead > 0 {
            said.push_str(&format!(" ↑{}", self.ahead));
        }
        if self.behind > 0 {
            said.push_str(&format!(" ↓{}", self.behind));
        }
        said
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Repo {
    #[serde(flatten)]
    pub head: Head,
    pub changes: Vec<RepoChange>,
    pub log: Vec<Commit>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RepoChange {
    pub path: String,
    pub abs: String,
    pub staged: String,
    pub unstaged: String,
    pub orig: Option<String>,
}

impl RepoChange {
    pub fn untracked(&self) -> bool {
        self.staged == "?"
    }

    pub fn is_staged(&self) -> bool {
        marked(&self.staged)
    }

    pub fn is_unstaged(&self) -> bool {
        marked(&self.unstaged)
    }
}

fn marked(letter: &str) -> bool {
    !matches!(letter.trim(), "" | "?" | "!")
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Commit {
    pub sha: String,
    pub short: String,
    pub subject: String,
    pub author: String,
    pub when: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Names {
    pub matches: Vec<Match>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Match {
    pub path: String,
    pub dir: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Found {
    pub matches: Vec<String>,
}

pub fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    let units = ["KB", "MB", "GB", "TB"];
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    let shown = match value >= 10.0 {
        true => format!("{}", value.floor()),
        false => format!("{:.1}", (value * 10.0).floor() / 10.0),
    };
    format!("{shown} {}", units[unit])
}

pub fn git_word(letter: &str) -> &'static str {
    match letter {
        "M" => "modified",
        "A" => "added",
        "D" => "deleted",
        "R" => "renamed",
        "C" => "copied",
        "U" => "conflicted",
        "?" => "untracked",
        _ => "changed",
    }
}

pub fn join(dir: &str, name: &str) -> String {
    match name.starts_with(['/', '~']) {
        true => name.to_owned(),
        false => format!("{}/{}", dir.trim_end_matches('/'), name.trim_start_matches("./")),
    }
}

pub fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/",
        Some((dir, _)) => dir,
    }
}

pub fn base(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

/// `path` with the machine's home written `~`.
pub fn short(path: &str, home: Option<&str>) -> String {
    match home.and_then(|home| path.strip_prefix(home.trim_end_matches('/'))) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_the_web_writes_them() {
        for (bytes, said) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1536, "1.5 KB"),
            (10 * 1024, "10 KB"),
            (5 << 20, "5.0 MB"),
            (3 << 40, "3.0 TB"),
        ] {
            assert_eq!(size(bytes), said);
        }
    }

    #[test]
    fn paths_join_split_and_shorten() {
        assert_eq!(join("/a/b", "c"), "/a/b/c");
        assert_eq!(join("/", "c"), "/c");
        assert_eq!(join("/a", "./c"), "/a/c");
        assert_eq!(join("/a", "/c"), "/c");
        assert_eq!((parent("/a/b"), parent("/a"), parent("/")), ("/a", "/", "/"));
        assert_eq!(short("/home/op/x", Some("/home/op")), "~/x");
        assert_eq!(short("/home/operator", Some("/home/op")), "/home/operator");
        assert_eq!(short("/home/op", Some("/home/op")), "~");
    }
}
