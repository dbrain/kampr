//! Every request the file browser makes, each answered on one channel with the ticket it was sent for.

use super::wire::{self, Found, Listing, Names, id};
use super::zip::{self, Held};
use crate::diff;
use futures_util::StreamExt;
use kampr_client::Api;
use kampr_client::git::{Between, Reading, Repo, diff_id};
use reqwest::header::{CONTENT_RANGE, CONTENT_TYPE, RANGE};
use reqwest::{Method, Response, StatusCode};
use serde::de::DeserializeOwned;
use tokio::sync::mpsc::UnboundedSender;

/// How much of a file is asked for at a time.
pub const SLICE: u64 = 2 * 1024 * 1024;
/// How many patches are asked for at once.
const AT_ONCE: usize = 6;

const MISSING: &str = "Not found, not readable, or this device may not browse files.";

/// Which two states of a file a change is between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    All,
    Staged,
    Unstaged,
}

impl Which {
    fn between(self) -> Between {
        match self {
            Self::All => Between::Head,
            Self::Staged => Between::Staged,
            Self::Unstaged => Between::Unstaged,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::All => "all changes",
            Self::Staged => "staged",
            Self::Unstaged => "not staged",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Staged,
            Self::Staged => Self::Unstaged,
            Self::Unstaged => Self::All,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Dir(String),
    File {
        path: String,
        line: Option<u32>,
    },
    /// A path as somebody wrote it, to be found from `near`.
    Look {
        path: String,
        near: String,
        line: Option<u32>,
    },
    Repo(String),
    /// The changes in `paths`, one after another.
    Changes {
        root: String,
        paths: Vec<String>,
        which: Which,
        reading: Reading,
    },
    /// One commit, or with no sha every one the branch has since its base.
    Made {
        root: String,
        sha: Option<String>,
        reading: Reading,
    },
    /// The comments kept here for the repository at this root.
    Review(String),
}

pub enum Got {
    Dir(Listing),
    Slice {
        start: u64,
        bytes: Vec<u8>,
        total: u64,
    },
    Archive {
        held: Vec<Held>,
        total: u64,
    },
    Repo(Repo),
    /// The repository a patch is of, asked for beside it.
    Known(Repo),
    /// What the last commit there says.
    LastMessage(String),
    Patch(String),
    Names {
        query: String,
        names: Result<Names, String>,
    },
    /// What was asked for turned out to be this.
    Instead(Ask),
    Failed(String),
}

pub struct Landed {
    pub ticket: u64,
    pub got: Got,
}

#[derive(Clone)]
pub struct Loader {
    pub api: Api,
    pub node: String,
    pub out: UnboundedSender<Landed>,
}

type Answer<T> = Result<T, String>;

impl Loader {
    pub fn ask(&self, ticket: u64, ask: Ask) {
        let this = self.clone();
        tokio::spawn(async move {
            let got = this.answer(ask).await.unwrap_or_else(Got::Failed);
            let _ = this.out.send(Landed { ticket, got });
        });
    }

    pub fn slice(&self, ticket: u64, path: String, start: u64) {
        let this = self.clone();
        tokio::spawn(async move {
            let got = this.span(&path, start, start + SLICE).await;
            let got = got.unwrap_or_else(Got::Failed);
            let _ = this.out.send(Landed { ticket, got });
        });
    }

    pub fn names(&self, ticket: u64, dir: String, query: String) {
        let this = self.clone();
        tokio::spawn(async move {
            let names = this.json(&["names", &dir, &query]).await;
            let names = names.map_err(|_| "This node can't search below this folder.".to_owned());
            let got = Got::Names { query, names };
            let _ = this.out.send(Landed { ticket, got });
        });
    }

    /// Asks for the repository at `root` without going there.
    pub fn known(&self, root: String) {
        self.aside(|this| async move { Ok(Got::Known(this.json(&["repo", &root]).await?)) });
    }

    pub fn last_message(&self, root: String) {
        self.aside(|this| async move {
            let patch = this.text(&["commit", &root, "HEAD"]).await?;
            Ok(Got::LastMessage(written(diff::message(&patch))))
        });
    }

    fn aside<F: Future<Output = Answer<Got>> + Send>(&self, ask: impl FnOnce(Self) -> F + Send + 'static) {
        let (this, out) = (self.clone(), self.out.clone());
        tokio::spawn(async move {
            if let Ok(got) = ask(this).await {
                let _ = out.send(Landed { ticket: 0, got });
            }
        });
    }

    async fn answer(&self, ask: Ask) -> Answer<Got> {
        Ok(match ask {
            Ask::Dir(path) => Got::Dir(self.json(&["ls", &path]).await?),
            Ask::File { path, .. } => self.file(&path).await?,
            Ask::Look { path, near, line } => self.look(path, &near, line).await?,
            Ask::Repo(path) => Got::Repo(self.json(&["repo", &path]).await?),
            Ask::Made { root, sha, reading } => Got::Patch(self.made(&root, sha.as_deref(), reading).await?),
            Ask::Review(root) => Got::Known(self.json(&["repo", &root]).await?),
            Ask::Changes {
                root,
                paths,
                which,
                reading,
            } if root.is_empty() => {
                // From a file alone, and what is staged or said of it is its repository's.
                let near = wire::parent(&paths[0]).to_owned();
                let repo = self.json::<Repo>(&["repo", &near]).await;
                let root = repo.map(|repo| repo.root).unwrap_or(near);
                Got::Instead(Ask::Changes {
                    root,
                    paths,
                    which,
                    reading,
                })
            }
            Ask::Changes {
                root,
                paths,
                which,
                reading,
            } => {
                let root = root.as_str();
                let one = paths.len() == 1;
                let patches: Vec<Answer<String>> = futures_util::stream::iter(paths)
                    .map(|path| async move { self.patch(which, reading, root, &path).await })
                    .buffered(AT_ONCE)
                    .collect()
                    .await;
                // Git has nothing to say of a path with no change of this kind, and answers as if
                // it were missing.
                let whole: String = patches
                    .iter()
                    .filter_map(|p| p.as_ref().ok())
                    .map(String::as_str)
                    .collect();
                match whole.is_empty() && one {
                    true => Got::Failed(format!("Git shows nothing here: {}.", which.word())),
                    false => Got::Patch(whole),
                }
            }
        })
    }

    /// The node has no more context for what is committed, so the rest of each file is read beside it.
    async fn made(&self, root: &str, sha: Option<&str>, reading: Reading) -> Answer<String> {
        let mut fields = match sha {
            Some(sha) => vec!["commit", root, sha],
            None => vec!["branch", root],
        };
        if reading.ignore_whitespace {
            fields.push("w");
        }
        let patch = self.text(&fields).await?;
        let Some(by) = reading.context else {
            return Ok(patch);
        };
        let rev = sha.unwrap_or("HEAD");
        let each = diff::by_file(&patch).into_iter().map(str::to_owned);
        let files: Vec<(String, String)> = each
            .zip(diff::parse(&patch).into_iter().map(|file| file.path))
            .collect();
        let files = futures_util::stream::iter(files)
            .map(|(patch, path)| async move {
                match self.text(&["show", &wire::join(root, &path), rev]).await {
                    Ok(text) => diff::widen(&patch, &text, by as usize),
                    Err(_) => patch,
                }
            })
            .buffered(AT_ONCE);
        let files: Vec<String> = files.collect().await;
        Ok(format!("{}{}", diff::message(&patch), files.concat()))
    }

    /// The node resolves a path before it diffs it, so a file that is gone is told from HEAD.
    async fn patch(&self, which: Which, reading: Reading, root: &str, path: &str) -> Answer<String> {
        let why = match self.fetch(&diff_id(which.between(), path, reading)).await {
            Ok(patch) => return Ok(patch),
            Err(why) => why,
        };
        if self.span(path, 0, 1).await.is_ok() {
            return Err(why);
        }
        // Gone, and which of the two diffs has it going is what the repository says.
        let repo = self.json::<Repo>(&["repo", root]).await.unwrap_or_default();
        let change = repo.changes.iter().find(|change| change.abs == path);
        let going = change.is_none_or(|change| match which {
            Which::All => true,
            Which::Staged => change.staged == "D",
            Which::Unstaged => change.unstaged == "D",
        });
        if !going {
            return Err(why);
        }
        let was = self.text(&["show", path, "HEAD"]).await?;
        Ok(diff::deleted(path.strip_prefix(root).unwrap_or(path), &was))
    }

    async fn file(&self, path: &str) -> Answer<Got> {
        let first = match self.span(path, 0, SLICE).await {
            Ok(first) => first,
            // A path a program printed does not say it is a folder.
            Err(why) => {
                let dir = self.json::<Listing>(&["ls", path]).await;
                return dir.map(|_| Got::Instead(Ask::Dir(path.into()))).map_err(|_| why);
            }
        };
        let Got::Slice { bytes, total, .. } = &first else {
            return Ok(first);
        };
        if !zip::is_archive(path) {
            return Ok(first);
        }
        let held = self.archive(path, bytes, *total).await;
        Ok(held.map_or(first, |(held, total)| Got::Archive { held, total }))
    }

    async fn archive(&self, path: &str, bytes: &[u8], total: u64) -> Option<(Vec<Held>, u64)> {
        let part = async |start: u64, end: u64| match bytes.get(start as usize..end as usize) {
            Some(held) => Some(held.to_vec()),
            None => match self.span(path, start, end).await {
                Ok(Got::Slice { bytes, .. }) => Some(bytes),
                _ => None,
            },
        };
        let tail = part(total.saturating_sub(zip::TAIL), total).await?;
        let (start, size) = zip::directory(&tail)?;
        // The numbers come out of the file, so they are held to it.
        let end = start
            .checked_add(size)
            .filter(|end| *end <= total && size <= SLICE * 8)?;
        Some((zip::entries(&part(start, end).await?), total))
    }

    async fn look(&self, path: String, near: &str, line: Option<u32>) -> Answer<Got> {
        let full = wire::join(near, &path);
        if self.span(&full, 0, 1).await.is_ok() {
            return Ok(Got::Instead(Ask::File { path: full, line }));
        }
        if self.json::<Listing>(&["ls", &full]).await.is_ok() {
            return Ok(Got::Instead(Ask::Dir(full)));
        }
        if path.starts_with(['/', '~']) {
            return Err(format!("{path}: {MISSING}"));
        }
        let tail = path.trim_start_matches("./").trim_start_matches("../");
        let found: Found = self.json(&["find", near, tail]).await.unwrap_or_default();
        let best = found
            .matches
            .into_iter()
            .min_by_key(|m| (m.matches('/').count(), m.clone()));
        match best {
            Some(path) => Ok(Got::Instead(Ask::File {
                path: wire::join(near, &path),
                line,
            })),
            None => Err(format!("Nothing below {near} is called {path}.")),
        }
    }

    async fn span(&self, path: &str, start: u64, end: u64) -> Answer<Got> {
        let range = format!("bytes={start}-{}", end.saturating_sub(1).max(start));
        let request = self.api.request(Method::GET, &self.path(&["file", path]));
        let answered = self.api.send(request.header(RANGE, range)).await;
        let response = answered.map_err(|e| e.to_string())?;
        if response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(Got::Slice {
                start,
                bytes: Vec::new(),
                total: start,
            });
        }
        let response = accepted(response).await?;
        let total = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()?.rsplit_once('/')?.1.parse().ok());
        // A node that sends the whole file however little was asked for is only read so far.
        let mut stream = std::pin::pin!(response.bytes_stream());
        let mut bytes: Vec<u8> = Vec::new();
        let mut more = false;
        while let Some(chunk) = stream.next().await {
            bytes.extend(chunk.map_err(|e| e.to_string())?);
            if bytes.len() as u64 > SLICE * 8 {
                more = true;
                break;
            }
        }
        let start = if total.is_some() { start } else { 0 };
        let total = total.unwrap_or(bytes.len() as u64 + u64::from(more));
        Ok(Got::Slice { start, bytes, total })
    }

    async fn text(&self, fields: &[&str]) -> Answer<String> {
        self.fetch(&id(fields)).await
    }

    async fn fetch(&self, id: &str) -> Answer<String> {
        let request = self.api.request(Method::GET, &attachment(&self.node, id));
        let response = self.api.send(request).await.map_err(|e| e.to_string())?;
        let bytes = accepted(response)
            .await?
            .bytes()
            .await
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn json<T: DeserializeOwned>(&self, fields: &[&str]) -> Answer<T> {
        serde_json::from_str(&self.text(fields).await?).map_err(|e| e.to_string())
    }

    fn path(&self, fields: &[&str]) -> String {
        route(&self.node, fields)
    }
}

pub fn route(node: &str, fields: &[&str]) -> String {
    attachment(node, &id(fields))
}

fn attachment(node: &str, id: &str) -> String {
    format!("/api/attachment/{node}/_/{id}")
}

/// A commit's own words out of `git show`, which sets them four spaces in below its heading.
fn written(shown: &str) -> String {
    let body = shown.split_once("\n\n").map_or("", |(_, body)| body);
    let lines: Vec<&str> = body
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("    "))
        .map(|line| line.strip_prefix("    ").unwrap_or(line))
        .collect();
    lines.join("\n").trim_end().to_owned()
}

/// The response, or why there is none worth reading.
pub async fn accepted(response: Response) -> Answer<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("json"));
    let said: serde_json::Value = match json {
        true => response.json().await.unwrap_or_default(),
        false => serde_json::Value::Null,
    };
    Err(match (status, said["error"].as_str()) {
        (StatusCode::NOT_FOUND, _) => MISSING.into(),
        (_, Some(why)) => why.to_owned(),
        _ => format!("The node answered {status}."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commits_words_are_read_out_from_under_its_heading() {
        let shown = "commit abc\nAuthor: A\nDate: D\n\n    Fix it\n    \n        indented\n    end\n---\n x | 1 +\n\ndiff --git a/x b/x\n";
        assert_eq!(written(shown), "Fix it\n\n    indented\nend");
    }
}
