//! `kampr_copy`: this machine's end of a copy. What it may do is the hub's to say; what is here is
//! naming the two ends, and reading or writing the one that is on this machine.

use crate::link::Link;
use anyhow::{Context, bail};
use futures_util::{Stream, StreamExt, stream};
use kampr_client::copy::Copy;
use kampr_copy::{Fault, Landed, Landing, Source, Target, Wanted, size};
use kampr_core::wire::NodeEntry;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const OP: &str = "file.copy";

/// One end of a copy as an agent wrote it.
#[derive(Debug, Clone, PartialEq)]
struct End {
    node: Option<NodeEntry>,
    path: String,
}

impl End {
    fn say(&self, path: &Path) -> String {
        match &self.node {
            Some(node) => format!("{}:{}", node.name, path.display()),
            None => path.display().to_string(),
        }
    }

    fn json(&self) -> Value {
        match &self.node {
            Some(node) => json!({ "node": node.id, "path": self.path }),
            None => json!({ "path": self.path }),
        }
    }
}

pub(crate) async fn copy(link: &Link, from: &str, to: &str, overwrite: bool) -> anyhow::Result<String> {
    let nodes = link.nodes();
    let (from, to) = (end(&nodes, from)?, end(&nodes, to)?);
    if from.node.is_none() && to.node.is_none() {
        bail!("neither end names a machine, so there is nothing for Kampr to carry: use cp");
    }
    takes_copies(&nodes)?;
    let began = Instant::now();
    let (source, landed) = match (&from.node, &to.node) {
        (None, _) => send(link, &from, &to, overwrite).await?,
        (Some(_), None) => fetch(link, &from, &to, overwrite).await?,
        (Some(_), Some(_)) => {
            let (ticket, source) = allowed(link, &from, None, &to, overwrite).await?;
            let nothing: Option<stream::Empty<Result<Vec<u8>, Fault>>> = None;
            (
                source,
                landed(Copy::new(link.herd(), &ticket)?.send(nothing).await?)?,
            )
        }
    };
    Ok(report(
        &from,
        &to,
        &source,
        &landed,
        began.elapsed().as_secs_f64(),
    ))
}

async fn send(link: &Link, from: &End, to: &End, overwrite: bool) -> anyhow::Result<(Source, Landed)> {
    let source = here(from.path.clone(), |path, home, base| {
        kampr_copy::source(path, home, base)
    })
    .await?;
    let (ticket, _) = allowed(link, from, Some(&source), to, overwrite).await?;
    let chunks = stream::unfold(
        kampr_copy::pack(&source.path, source.dir),
        |mut chunks| async move { chunks.recv().await.map(|chunk| (chunk, chunks)) },
    );
    // The hub sees only that the body ended early; why is known here.
    let broke = Arc::new(Mutex::new(None));
    let noted = broke.clone();
    let chunks = chunks.inspect(move |chunk| {
        if let Err(why) = chunk {
            *noted.lock().unwrap() = Some(why.clone());
        }
    });
    let sent = Copy::new(link.herd(), &ticket)?.send(Some(chunks)).await;
    if let Some(why) = broke.lock().unwrap().take() {
        bail!("{why}, so nothing was written");
    }
    Ok((source, landed(sent?)?))
}

async fn fetch(link: &Link, from: &End, to: &End, overwrite: bool) -> anyhow::Result<(Source, Landed)> {
    // Asked first with what can be known, so the operator is not asked to allow a copy that then
    // has nowhere to go.
    if let Some(name) = kampr_copy::last_name(&from.path) {
        target(to, name, None, overwrite).await?;
    }
    let (ticket, source) = allowed(link, from, None, to, overwrite).await?;
    let target = target(to, &source.name, Some(source.dir), overwrite).await?;
    if source.bytes > target.free {
        bail!(
            "no space on this machine: the copy is {} and {} is free",
            size(source.bytes),
            size(target.free)
        );
    }
    let chunks = Copy::new(link.herd(), &ticket)?.fetch().await?;
    let landed = land(chunks, target).await?;
    Ok((source, landed))
}

async fn land<E>(chunks: impl Stream<Item = Result<Vec<u8>, E>>, target: Target) -> anyhow::Result<Landed>
where
    E: std::error::Error + Send + Sync + 'static,
{
    let mut chunks = std::pin::pin!(chunks);
    let mut landing = Landing::open(target, None);
    while let Some(chunk) = chunks.next().await {
        landing.send(chunk?).await?;
    }
    Ok(landing.finish().await?)
}

/// The hub's leave to make the copy, waited for if it is the operator's to give.
async fn allowed(
    link: &Link,
    from: &End,
    found: Option<&Source>,
    to: &End,
    overwrite: bool,
) -> anyhow::Result<(String, Source)> {
    let (mut from, mut to) = (from.json(), to.json());
    if let Some(found) = found {
        from["path"] = json!(found.path);
        from["found"] = json!(found);
    }
    if to.get("node").is_none() {
        let (home, base) = around()?;
        let path = to["path"].as_str().unwrap_or_default();
        to["path"] = json!(kampr_copy::absolute(path, &home, &base));
    }
    let op = json!({ "op": OP, "copy": { "from": from, "to": to, "overwrite": overwrite } });
    let mut copy = link.manage(op).await?.copy.unwrap_or_default();
    let ticket = copy["ticket"]
        .as_str()
        .context("the hub gave no ticket for the copy")?;
    let ticket = ticket.to_string();
    let source =
        serde_json::from_value(copy["source"].take()).context("the hub did not say what it is copying")?;
    Ok((ticket, source))
}

async fn target(to: &End, name: &str, dir: Option<bool>, overwrite: bool) -> anyhow::Result<Target> {
    let name = name.to_string();
    here(to.path.clone(), move |path, home, base| {
        let wanted = Wanted {
            path,
            name: Some(&name),
            dir,
            overwrite,
        };
        kampr_copy::target(&wanted, home, base)
    })
    .await
}

/// `look` at a path on this machine: `~` is this user's home, and a relative one is relative to the
/// directory the agent runs in.
async fn here<T: Send + 'static>(
    path: String,
    look: impl FnOnce(&str, &Path, &Path) -> Result<T, Fault> + Send + 'static,
) -> anyhow::Result<T> {
    let (home, base) = around()?;
    Ok(tokio::task::spawn_blocking(move || look(&path, &home, &base)).await??)
}

fn around() -> anyhow::Result<(PathBuf, PathBuf)> {
    let base = std::env::current_dir().context("the directory this agent runs in is gone")?;
    let home = std::env::home_dir().unwrap_or_else(|| base.clone());
    Ok((home, base))
}

fn landed(said: Value) -> anyhow::Result<Landed> {
    serde_json::from_value(said).context("the hub did not say what was written")
}

fn takes_copies(nodes: &[NodeEntry]) -> anyhow::Result<()> {
    let Some(hub) = nodes.iter().find(|n| n.kind == "local") else {
        return Ok(());
    };
    if !hub.ops.iter().any(|op| op == OP) {
        bail!(
            "{}, the hub of this herd, runs Kampr {}, which is too old to copy files: update it first",
            hub.name,
            hub.build.as_deref().unwrap_or("of an unknown version")
        );
    }
    Ok(())
}

/// `machine:path`, as scp reads it: a `/` before the first `:` makes it a path here. The longest
/// machine name that fits wins, for a name with a `:` of its own.
fn end(nodes: &[NodeEntry], written: &str) -> anyhow::Result<End> {
    let named = |name: &str| {
        let (head, rest) = written.split_at_checked(name.len())?;
        let path = rest.strip_prefix(':')?;
        (!name.is_empty() && head.eq_ignore_ascii_case(name)).then_some(path)
    };
    let known = nodes
        .iter()
        .flat_map(|node| [(node, node.name.as_str()), (node, node.id.as_str())])
        .filter_map(|(node, name)| Some((name.len(), node, named(name)?)))
        .max_by_key(|(len, ..)| *len);
    let (node, path) = match known {
        Some((_, node, path)) => (Some(node.clone()), path),
        None => match written.split_once(':') {
            Some((machine, _)) if !machine.contains('/') => {
                let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
                bail!(
                    "no machine is called {machine:?}; the herd has {}. For a file here with a : in its name, write ./{written}",
                    names.join(", ")
                );
            }
            _ => (None, written),
        },
    };
    if path.is_empty() {
        bail!("{written:?} names no path");
    }
    Ok(End {
        node,
        path: path.to_string(),
    })
}

fn report(from: &End, to: &End, source: &Source, landed: &Landed, secs: f64) -> String {
    let files = match landed.files {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    let mut out = format!(
        "copied {} to {}\n{files}, {} ({} bytes) in {secs:.1}s, checked by hash",
        from.say(&source.path),
        to.say(&landed.path),
        size(landed.bytes),
        landed.bytes,
    );
    if !source.left_out.is_empty() {
        out += &format!("\nleft out: {}", source.left_out.join(", "));
        if source.left_out_more > 0 {
            out += &format!(", and {} more", source.left_out_more);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes() -> Vec<NodeEntry> {
        [("01A", "dev"), ("01B", "dev:work"), ("01C", "Shed")]
            .into_iter()
            .map(|(id, name)| {
                serde_json::from_value(json!({ "id": id, "name": name, "kind": "peer", "online": true }))
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn a_machine_is_named_before_a_colon_and_anything_else_is_a_path_here() {
        for (written, node, path) in [
            ("dev:/etc/hosts", Some("01A"), "/etc/hosts"),
            ("dev:work:~/x", Some("01B"), "~/x"),
            ("shed:a:b", Some("01C"), "a:b"),
            ("01C:x", Some("01C"), "x"),
            ("/tmp/a:b", None, "/tmp/a:b"),
            ("./dev:x", None, "./dev:x"),
            ("notes.txt", None, "notes.txt"),
        ] {
            let end = end(&nodes(), written).unwrap();
            assert_eq!(end.node.as_ref().map(|n| n.id.as_str()), node, "{written}");
            assert_eq!(end.path, path, "{written}");
        }
        let said = end(&nodes(), "shde:/x").unwrap_err().to_string();
        assert!(said.contains("the herd has dev, dev:work, Shed"), "{said}");
        assert!(end(&nodes(), "dev:").is_err());
    }
}
