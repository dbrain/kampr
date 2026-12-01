use anyhow::{Context, Result};
use kampr_node::child::PeerStdio;
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

/// What a child that was asked to end is given before it is killed.
const ENDING: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_millis(100);

/// A child whose link has just been dropped is on its way out.
const LEAVING: Duration = Duration::from_secs(3);

/// The one hosted node of this user, for as long as it is held.
pub struct Alone {
    _file: File,
}

impl Alone {
    /// A link that froze leaves its child serving nobody until sshd notices, which can be hours,
    /// so the same hub coming back for the same machine ends it and takes its place. Anybody else
    /// is refused: the child they would end is in use.
    pub async fn take(dir: &Path, spec: &PeerStdio) -> Result<Result<Self, String>> {
        kampr_auth::private_dir(dir)?;
        let path = dir.join("hosted.lock");
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        if !free(&file) {
            let held = Holder::read(&mut file)?;
            match held.refuses(spec) {
                None => held.end(&file).await?,
                Some(why) if !freed(&file, LEAVING).await => return Ok(Err(why)),
                Some(_) => {}
            }
        }
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        let held = Holder {
            pid: std::process::id() as i32,
            hub_key: spec.hub_key.clone(),
            node_id: spec.node_id.clone(),
            node_name: spec.node_name.clone(),
        };
        serde_json::to_writer(&mut file, &held)?;
        Ok(Ok(Self { _file: file }))
    }
}

fn free(file: &File) -> bool {
    flock(file, FlockOperation::NonBlockingLockExclusive).is_ok()
}

async fn freed(file: &File, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if free(file) {
            return true;
        }
        tokio::time::sleep(LOOK).await;
    }
    false
}

#[derive(Serialize, Deserialize)]
struct Holder {
    pid: i32,
    hub_key: String,
    node_id: String,
    node_name: String,
}

impl Holder {
    fn read(file: &mut File) -> Result<Self> {
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        serde_json::from_str(&text).context("the machine's hosted node is only just starting")
    }

    fn refuses(&self, spec: &PeerStdio) -> Option<String> {
        if self.hub_key != spec.hub_key {
            return Some("another kampr hub already runs this machine over ssh".into());
        }
        (self.node_id != spec.node_id).then(|| {
            format!(
                "this hub already runs this machine over ssh, as {}",
                self.node_name
            )
        })
    }

    async fn end(&self, file: &File) -> Result<()> {
        for signal in [libc::SIGTERM, libc::SIGKILL] {
            unsafe { libc::kill(self.pid, signal) };
            if freed(file, ENDING).await {
                return Ok(());
            }
        }
        anyhow::bail!("the hosted node already here (pid {}) would not end", self.pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(hub: &str, node: &str) -> PeerStdio {
        PeerStdio {
            node_id: node.into(),
            node_name: node.into(),
            key: "k".into(),
            hub_key: hub.into(),
        }
    }

    #[tokio::test]
    async fn anybody_but_the_hub_that_holds_the_machine_is_refused_until_it_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let first = Alone::take(dir.path(), &spec("hub-a", "box")).await.unwrap();
        assert!(first.is_ok());
        for (hub, node, why) in [("hub-b", "box", "another kampr hub"), ("hub-a", "bax", "as box")] {
            let second = Alone::take(dir.path(), &spec(hub, node)).await.unwrap();
            assert!(second.is_err_and(|e| e.contains(why)), "{why}");
        }
        drop(first);
        assert!(
            Alone::take(dir.path(), &spec("hub-b", "box"))
                .await
                .unwrap()
                .is_ok()
        );
    }
}
