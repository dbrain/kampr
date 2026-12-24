//! `kampr mcp`: Kampr's herd as tools for an agent (docs/28). Every command runs as a fleet run on
//! the node it names, labelled with this agent's grant, so it survives the agent, shows up in the
//! herd and can be taken over from the phone.

mod copy;
mod gate;
mod grant;
mod link;
mod report;
mod run;
mod tools;

pub use gate::Answers;
pub use grant::{Asking, enrol};
pub use link::Link;
pub use tools::Kampr;

use rmcp::ServiceExt;
use std::path::PathBuf;
use std::sync::Arc;

/// Serves MCP on stdio.
pub async fn serve(config_dir: PathBuf, state_dir: Option<PathBuf>, asking: Asking) -> anyhow::Result<()> {
    let question = asking.question();
    let asked = Arc::new((config_dir, state_dir, asking));
    let kampr = Kampr::asking(&question, move |answers| {
        let asked = asked.clone();
        async move {
            let (config_dir, state_dir, asking) = &*asked;
            grant::link(config_dir, state_dir.as_deref(), asking, &answers)
                .await
                .map(Arc::new)
                .map_err(|e| format!("{e:#}"))
        }
    });
    let service = kampr.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
