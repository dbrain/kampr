//! `kampr ssh`: the machines this node runs over ssh (docs/15).

use crate::report::Local;
use crate::service::{Supervisor, manager_env};
use anyhow::{Result, bail};
use kampr_auth::NodeIdentity;
use kampr_node::Config;
use kampr_node::config::ssh::{self, DEFAULT_PATH, SshHost};
use kampr_node::ssh::{AGENT, Answer, key, probe, probe_without_agent};
use std::path::Path;

pub struct Add {
    pub target: String,
    pub name: Option<String>,
    pub path: Option<String>,
    pub program: Option<String>,
}

/// Asks before it writes: a machine that cannot be run is not added.
pub async fn add(config_dir: &Path, options: Add) -> Result<()> {
    let config = Config::load(config_dir)?;
    let name = options
        .name
        .unwrap_or_else(|| SshHost::name_from(&options.target));
    let mut host = SshHost::new(&name, &options.target);
    if let Some(path) = options.path {
        host.path = path;
    }
    if let Some(program) = options.program {
        host.program = program;
    }
    host.validate().map_err(anyhow::Error::msg)?;
    if config.ssh.iter().any(|h| h.name == host.name) {
        bail!(
            "there is already a machine called {name}. Name this one with --name, or run `kampr ssh remove {name}` first."
        );
    }
    if config.ssh.iter().any(|h| h.target == host.target) {
        bail!("{} is already here; `kampr ssh list` says as what.", host.target);
    }
    println!("asking {} …", host.target);
    let answer = probe(&host).await.map_err(anyhow::Error::msg)?;
    if let Some(why) = &answer.refused {
        bail!("{}: {why}", host.target);
    }
    ssh::add(config_dir, &host)?;
    println!(
        "added {name} ({}), which runs kampr {}",
        host.target, answer.kampr
    );
    let agents = only_by_agent(&host)
        .await
        .then(|| format!("{}. {}.", only_by_agent_said(&host), KEY_FILE));
    for note in agents.into_iter().chain(ends_with_ssh(&answer)) {
        println!();
        println!("{note}");
    }
    println!();
    println!("{}", applies(&config));
    Ok(())
}

pub fn list(config_dir: &Path) -> Result<()> {
    let config = Config::load(config_dir)?;
    let (hosts, bad) = config.ssh_hosts();
    if hosts.is_empty() && bad.is_empty() {
        println!("no machines are run over ssh. Add one with `kampr ssh add user@host`.");
        return Ok(());
    }
    for host in &hosts {
        let path = match host.path.as_str() {
            DEFAULT_PATH => "",
            path => path,
        };
        println!("{:<20} {:<32} {path}", host.name, host.target);
    }
    for why in bad {
        println!("not used: {why}");
    }
    println!();
    println!("`kampr doctor` asks each of them; the herd shows which are up.");
    Ok(())
}

/// What runs on the machine is left running.
pub async fn remove(config_dir: &Path, state: Option<&Path>, name: &str) -> Result<()> {
    let config = Config::load(config_dir)?;
    if !ssh::remove(config_dir, name)? {
        bail!("no machine here is called {name}; `kampr ssh list` names them");
    }
    let local = Local::open(config_dir, state).await?;
    let key = key(&config.resolve_state_dir(state), name);
    if let Some(identity) = NodeIdentity::load(&key)? {
        local
            .auth
            .store()
            .mesh()
            .revoke(&identity.public_hex(), kampr_auth::now())
            .await?;
        std::fs::remove_file(&key)?;
    }
    println!("removed {name}. Nothing was changed on the machine, and its sessions are still there.");
    println!("{}", applies(&config));
    Ok(())
}

/// launchd hands its jobs an agent of its own, and a node nothing supervises has its shell's.
pub async fn only_by_agent(host: &SshHost) -> bool {
    std::env::var_os(AGENT).is_some_and(|agent| !agent.is_empty())
        && Supervisor::detect() == Supervisor::Systemd
        && manager_env(AGENT).is_none()
        && probe_without_agent(host).await.is_err()
}

pub fn only_by_agent_said(host: &SshHost) -> String {
    format!(
        "{} answers only this shell's ssh agent, which the kampr service does not have",
        host.target
    )
}

pub const KEY_FILE: &str = "Give it a key file with no passphrase, named by IdentityFile in ~/.ssh/config";

pub fn ends_with_ssh(answer: &Answer) -> Option<String> {
    (answer.lingers == Some(false)).then(|| {
        format!(
            "Lingering is off for {user} there, so systemd ends that machine's sessions when ssh drops. Run this on it once:\n\n  loginctl enable-linger {user}",
            user = answer.user
        )
    })
}

fn applies(config: &Config) -> &'static str {
    match config.config_dir.is_empty() {
        false => "A running `kampr serve` picks this up within seconds.",
        true => "Restart `kampr serve` to pick this up.",
    }
}
