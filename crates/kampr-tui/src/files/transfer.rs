//! A file brought to this machine or sent from it, with how far it has got.

use super::load::accepted;
use futures_util::StreamExt;
use kampr_client::Api;
use reqwest::{Body, Method};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::UnboundedSender;

pub struct Transfer {
    pub name: String,
    pub up: bool,
    pub done: Arc<AtomicU64>,
}

impl Transfer {
    pub fn said(&self) -> String {
        let verb = if self.up { "sending" } else { "saving" };
        let done = super::wire::size(self.done.load(Ordering::Relaxed));
        format!("{verb} {} · {done}", self.name)
    }
}

pub struct Ended {
    pub name: String,
    pub up: bool,
    pub how: Result<String, String>,
}

pub fn save(api: Api, route: String, dir: PathBuf, name: String, out: UnboundedSender<Ended>) -> Transfer {
    let transfer = Transfer {
        name: name.clone(),
        up: false,
        done: Arc::default(),
    };
    let done = transfer.done.clone();
    tokio::spawn(async move {
        let how = fetched(&api, &route, &dir, &name, &done).await;
        let how = how.map(|to| format!("saved {}", to.display()));
        let _ = out.send(Ended { name, up: false, how });
    });
    transfer
}

async fn fetched(
    api: &Api,
    route: &str,
    dir: &Path,
    name: &str,
    done: &AtomicU64,
) -> Result<PathBuf, String> {
    let response = api.send(api.request(Method::GET, route)).await;
    let response = accepted(response.map_err(|e| e.to_string())?).await?;
    let (to, mut file) = vacant(dir, name).await.map_err(|e| e.to_string())?;
    let mut stream = std::pin::pin!(response.bytes_stream());
    let written = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        file.flush().await.map_err(|e| e.to_string())
    }
    .await;
    match written {
        Ok(()) => Ok(to),
        Err(why) => {
            let _ = tokio::fs::remove_file(&to).await;
            Err(why)
        }
    }
}

/// A new file in `dir`, numbered past every one already called `name`.
async fn vacant(dir: &Path, name: &str) -> std::io::Result<(PathBuf, tokio::fs::File)> {
    let name = local(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name.as_str(), String::new()),
    };
    for n in 0.. {
        let to = match n {
            0 => dir.join(&name),
            n => dir.join(format!("{stem} ({n}){ext}")),
        };
        let opened = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
            .await;
        match opened {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            opened => return opened.map(|file| (to, file)),
        }
    }
    unreachable!("a directory runs out before the numbers do")
}

/// The name came from another machine, so it names a file in one directory and never a path.
fn local(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\') {
                '_'
            } else {
                c
            }
        })
        .collect();
    match name.trim_matches(['.', ' ']).is_empty() {
        true => "file".into(),
        false => name,
    }
}

pub fn send(api: Api, node: &str, dir: String, from: PathBuf, out: UnboundedSender<Ended>) -> Transfer {
    let name = from
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let transfer = Transfer {
        name: name.clone(),
        up: true,
        done: Arc::default(),
    };
    let done = transfer.done.clone();
    let route = format!("/api/upload/{node}/_");
    tokio::spawn(async move {
        let how = sent(&api, &route, &dir, &from, &name, done).await;
        let _ = out.send(Ended { name, up: true, how });
    });
    transfer
}

async fn sent(
    api: &Api,
    route: &str,
    dir: &str,
    from: &Path,
    name: &str,
    done: Arc<AtomicU64>,
) -> Result<String, String> {
    let file = tokio::fs::File::open(from).await.map_err(|e| e.to_string())?;
    if !file.metadata().await.map_err(|e| e.to_string())?.is_file() {
        return Err("only a file can be sent".into());
    }
    let chunks = futures_util::stream::unfold(file, move |mut file| {
        let done = done.clone();
        async move {
            let mut chunk = vec![0; 256 * 1024];
            match tokio::io::AsyncReadExt::read(&mut file, &mut chunk).await {
                Ok(0) => None,
                Ok(n) => {
                    chunk.truncate(n);
                    done.fetch_add(n as u64, Ordering::Relaxed);
                    Some((Ok(chunk), file))
                }
                Err(e) => Some((Err(e), file)),
            }
        }
    });
    let request = api
        .request(Method::POST, route)
        .query(&[("dir", dir), ("name", name)])
        .body(Body::wrap_stream(chunks));
    let response = api.send(request).await.map_err(|e| e.to_string())?;
    let made: serde_json::Value = accepted(response).await?.json().await.unwrap_or_default();
    Ok(format!("sent {}", made["path"].as_str().unwrap_or(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_saved_file_never_lands_on_another_or_outside_its_directory() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            ("a.tar.gz", "a.tar.gz"),
            ("a.tar.gz", "a.tar (1).gz"),
            ("a.tar.gz", "a.tar (2).gz"),
            (".env", ".env"),
            (".env", ".env (1)"),
            ("../../x", ".._.._x"),
            ("..", "file"),
        ];
        for (asked, made) in names {
            let (to, _) = vacant(dir.path(), asked).await.unwrap();
            assert_eq!(to, dir.path().join(made));
        }
    }
}
