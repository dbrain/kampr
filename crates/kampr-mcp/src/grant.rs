use crate::gate::Answers;
use crate::link::{Link, Refused};
use anyhow::{Context, bail};
use kampr_client::{AgentGrant, ClientConfig, Role, Session, Via};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const REPLY_MOST: u64 = 1 << 20;

/// What the operator's card says about who is asking.
pub struct Asking {
    pub socket: PathBuf,
    pub agent: String,
    pub host: String,
    pub cwd: String,
    /// Which agent this is, on every approval it asks for.
    pub session: String,
}

impl Asking {
    fn name(&self) -> String {
        format!("{} on {}", self.agent, self.host)
    }

    pub(crate) fn question(&self) -> String {
        kampr_core::grant::question(Some(&self.agent), Some(&self.cwd), Some(&self.host))
    }
}

/// The agent's own connection: the saved grant when the hub still honours it, or a new one the
/// operator allows from the card. One refusal of a saved grant means it was revoked, so the
/// operator is asked again rather than the agent left with nothing.
pub(crate) async fn link(
    config_dir: &Path,
    state_dir: Option<&Path>,
    asking: &Asking,
    answers: &Answers,
) -> anyhow::Result<Link> {
    let resolved = kampr_client::resolve(config_dir, state_dir, false)
        .await
        .context("this machine has no herd to reach")?;
    let (operator, hub) = (resolved.session, resolved.hub);
    if let Some(saved) = saved(config_dir, &operator.origin)? {
        // The operator's address is the current one: a gate rotated since the grant was saved.
        let saved = AgentGrant {
            gate: operator.gate.clone(),
            ..saved
        };
        match Link::open(session(&saved), saved.name.clone(), Some(asking.session.clone())).await {
            Ok(link) => return Ok(link.beside(hub)),
            Err(e) if e.is::<Refused>() => forget(config_dir)?,
            Err(e) => return Err(e),
        }
    }
    let mode = ask(asking, answers).await?;
    let grant = enrol(config_dir, &operator, &asking.name(), &mode).await?;
    let link = Link::open(session(&grant), grant.name, Some(asking.session.clone())).await?;
    Ok(link.beside(hub))
}

/// Mints an `agent` device in `mode` with the operator's credential and keeps its token for next
/// time.
pub async fn enrol(
    config_dir: &Path,
    operator: &Session,
    name: &str,
    mode: &str,
) -> anyhow::Result<AgentGrant> {
    let minted = kampr_client::mint(operator, Role::Agent)
        .await
        .context("asking the herd for an agent pairing")?;
    let redeemed = kampr_client::redeem(&operator.address(), &minted.code, name)
        .await
        .context("redeeming the agent pairing")?;
    kampr_client::set_grant_mode(operator, &redeemed.device, mode)
        .await
        .context("setting the grant's mode")?;
    let token = redeemed.token;
    let grant = AgentGrant {
        origin: operator.origin.clone(),
        token,
        name: name.to_string(),
        gate: operator.gate.clone(),
    };
    let mut config = ClientConfig::load(config_dir)?;
    config.agent = Some(grant.clone());
    config.save(config_dir)?;
    Ok(grant)
}

/// The mode the operator chose, on the node's card or in the agent's own terminal, or their refusal.
/// The card's connection closes with this future, which is how the node learns to take it down
/// when the terminal answers first.
async fn ask(asking: &Asking, answers: &Answers) -> anyhow::Result<String> {
    let mut answered = answers.subscribe();
    let mode = tokio::select! {
        mode = card(asking) => mode?,
        seen = answered.wait_for(Option::is_some) => {
            seen.context("the terminal's answers went away")?;
            answers.send_replace(None).context("an answer that was not there")?
        }
    };
    match mode.as_str() {
        "deny" => bail!("the operator denied this agent's request to reach the herd"),
        _ => Ok(mode),
    }
}

async fn card(asking: &Asking) -> anyhow::Result<String> {
    let event = serde_json::json!({
        "hook_event_name": "KamprGrant",
        "agent": asking.agent,
        "host": asking.host,
        "cwd": asking.cwd,
    })
    .to_string();
    let reached = || format!("reaching this machine's node at {}", asking.socket.display());
    let mut stream = UnixStream::connect(&asking.socket).await.with_context(reached)?;
    stream.write_all(event.as_bytes()).await.with_context(reached)?;
    stream.shutdown().await.with_context(reached)?;
    let mut reply = Vec::new();
    (&mut stream)
        .take(REPLY_MOST)
        .read_to_end(&mut reply)
        .await
        .with_context(reached)?;
    let said: serde_json::Value = serde_json::from_slice(&reply).unwrap_or_default();
    match said["grant"].as_str() {
        Some(mode) => Ok(mode.to_string()),
        None => bail!(
            "nobody could be asked: the node shows the card on the pane this agent runs in, and \
             found none. Run the agent in a terminal Kampr serves (a herdr pane or a Kampr session)."
        ),
    }
}

fn saved(config_dir: &Path, origin: &str) -> anyhow::Result<Option<AgentGrant>> {
    let config = ClientConfig::load(config_dir)?;
    Ok(config
        .agent
        .filter(|a| a.origin.trim_end_matches('/') == origin.trim_end_matches('/')))
}

fn forget(config_dir: &Path) -> anyhow::Result<()> {
    let mut config = ClientConfig::load(config_dir)?;
    config.agent = None;
    config.save(config_dir)?;
    Ok(())
}

fn session(grant: &AgentGrant) -> Session {
    Session {
        origin: grant.origin.clone(),
        token: grant.token.clone(),
        gate: grant.gate.clone(),
        via: Via::Profile {
            name: grant.name.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::UnixListener;
    use tokio::sync::watch;

    fn asking(socket: PathBuf) -> Asking {
        Asking {
            socket,
            agent: "Claude".into(),
            host: "dev".into(),
            cwd: "~/dev/kampr".into(),
            session: "~/dev/kampr".into(),
        }
    }

    /// The node holds the card's connection until it is answered and takes the card down when the
    /// connection closes, so an answer from the agent's own terminal has to close it.
    #[tokio::test]
    async fn an_answer_in_the_terminal_wins_and_takes_the_card_down() {
        for (said, granted) in [("yolo", true), ("deny", false)] {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("hooks.sock");
            let node = UnixListener::bind(&socket).unwrap();
            let answers: Answers = Arc::new(watch::channel(None).0);
            let asking = asking(socket);
            let asked = tokio::spawn({
                let answers = answers.clone();
                async move { ask(&asking, &answers).await.map_err(|e| e.to_string()) }
            });
            let (mut card, _) = node.accept().await.unwrap();
            let mut event = Vec::new();
            card.read_to_end(&mut event).await.unwrap();
            assert!(String::from_utf8_lossy(&event).contains("KamprGrant"));

            answers.send_replace(Some(said.into()));
            let answered = tokio::time::timeout(Duration::from_secs(5), asked)
                .await
                .expect("answered in time")
                .unwrap();
            assert_eq!(answered.is_ok(), granted, "{said}: {answered:?}");
            if granted {
                assert_eq!(answered.unwrap(), said);
            }
            assert!(
                answers.borrow().is_none(),
                "the answer is taken by the ask it answered"
            );
            let closed = tokio::time::timeout(Duration::from_secs(5), card.write_all(b"{}"))
                .await
                .expect("in time");
            let shut = closed.is_err() || card.read(&mut [0; 1]).await.is_ok_and(|n| n == 0);
            assert!(shut, "the card's connection is still open");
        }
    }
}
