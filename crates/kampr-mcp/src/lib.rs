//! `kampr mcp`: Kampr's herd as tools for an agent (docs/28). Every command runs as a fleet run on
//! the node it names, labelled with this agent's grant, so it survives the agent, shows up in the
//! herd and can be taken over from the phone.

mod grant;
mod link;
mod report;
mod tools;

pub use grant::{Asking, enrol};
pub use link::Link;
pub use tools::Kampr;

use rmcp::ServiceExt;
use std::path::PathBuf;
use std::sync::Arc;

/// Serves MCP on stdio. The grant is asked for at once and in the background, so the operator's
/// card is up before the agent's first call needs it.
pub async fn serve(config_dir: PathBuf, state_dir: Option<PathBuf>, asking: Asking) -> anyhow::Result<()> {
    let (tx, rx) = tokio::sync::watch::channel(None);
    tokio::spawn(async move {
        let link = grant::link(&config_dir, state_dir.as_deref(), &asking)
            .await
            .map(Arc::new)
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(Some(link));
    });
    let service = Kampr::pending(rx).serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
