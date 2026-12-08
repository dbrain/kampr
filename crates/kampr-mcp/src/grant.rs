use crate::link::{Link, Refused};
use anyhow::{Context, bail};
use kampr_client::{AgentGrant, ClientConfig, Role, Session, Via};
use std::path::{Path, PathBuf};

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
}

/// The agent's own connection: the saved grant when the hub still honours it, or a new one the
/// operator allows from the card. One refusal of a saved grant means it was revoked, so the
/// operator is asked again rather than the agent left with nothing.
pub(crate) async fn link(
    config_dir: &Path,
    state_dir: Option<&Path>,
    asking: &Asking,
) -> anyhow::Result<Link> {
    let operator = kampr_client::resolve(config_dir, state_dir, false)
        .await
        .context("this machine has no herd to reach")?
        .session;
    if let Some(saved) = saved(config_dir, &operator.origin)? {
        match Link::open(session(&saved), saved.name.clone(), Some(asking.session.clone())).await {
            Ok(link) => return Ok(link),
            Err(e) if e.is::<Refused>() => forget(config_dir)?,
            Err(e) => return Err(e),
        }
    }
    let mode = ask(asking).await?;
    let grant = enrol(config_dir, &operator, &asking.name(), &mode).await?;
    Link::open(session(&grant), grant.name, Some(asking.session.clone())).await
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
    let redeemed = kampr_client::redeem(&operator.origin, &minted.code, name)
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
    };
    let mut config = ClientConfig::load(config_dir)?;
    config.agent = Some(grant.clone());
    config.save(config_dir)?;
    Ok(grant)
}

/// The mode the operator chose, or their refusal.
async fn ask(asking: &Asking) -> anyhow::Result<String> {
    let event = serde_json::json!({
        "hook_event_name": "KamprGrant",
        "agent": asking.agent,
        "host": asking.host,
        "cwd": asking.cwd,
    })
    .to_string();
    let socket = asking.socket.clone();
    let reply = tokio::task::spawn_blocking(move || kampr_client::hooks::exchange(&socket, event.as_bytes()))
        .await?
        .with_context(|| format!("reaching this machine's node at {}", asking.socket.display()))?;
    let said: serde_json::Value = serde_json::from_slice(&reply).unwrap_or_default();
    match said["grant"].as_str() {
        Some("deny") => bail!("the operator denied this agent's request to reach the herd"),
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
        via: Via::Profile {
            name: grant.name.clone(),
        },
    }
}
