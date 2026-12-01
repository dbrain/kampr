use super::command;
use super::explain::{Ssh, plain};
use crate::child::{Ended, Explain};
use crate::config::ssh::SshHost;
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const ANSWERED: Duration = Duration::from_secs(30);

/// What `kampr hosted --check` says of the machine it runs on, having changed nothing there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub kampr: String,
    /// Why this machine would not be run from another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// `Some(false)` is a systemd user whose sessions end when ssh does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lingers: Option<bool>,
    #[serde(default)]
    pub user: String,
}

/// What ssh finds the caller's agent by, which a node run as a service may not have.
pub const AGENT: &str = "SSH_AUTH_SOCK";

pub async fn probe(host: &SshHost) -> Result<Answer, String> {
    ask(host, |_| ()).await
}

pub async fn probe_without_agent(host: &SshHost) -> Result<Answer, String> {
    ask(host, |command| {
        command.env_remove(AGENT);
    })
    .await
}

async fn ask(host: &SshHost, tweak: impl FnOnce(&mut Command)) -> Result<Answer, String> {
    host.validate()?;
    let argv = command::argv(host, &["hosted", "--check"]);
    let mut command = Command::new(&argv[0]);
    tweak(&mut command);
    let output = command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = match tokio::time::timeout(ANSWERED, output).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return Err(format!("{} could not be run: {e}", host.program)),
        Err(_) => {
            return Err(format!(
                "{} did not answer in {} s",
                host.target,
                ANSWERED.as_secs()
            ));
        }
    };
    let answer = String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Answer>(line).ok());
    if let Some(answer) = answer {
        return Ok(Answer {
            kampr: plain(&answer.kampr),
            refused: answer.refused.as_deref().map(plain),
            user: plain(&answer.user),
            ..answer
        });
    }
    let stderr: Vec<String> = String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(str::to_string)
        .collect();
    let last = stderr.last().map(|l| plain(l)).unwrap_or_default();
    let ended = Ended {
        code: output.status.code(),
        stderr,
        error: String::new(),
    };
    match Ssh::new(host).explain(&ended) {
        Some(refusal) => Err(refusal.why),
        None => Err(format!(
            "{} did not answer as kampr ({}) {last}",
            host.target, output.status
        )),
    }
}
