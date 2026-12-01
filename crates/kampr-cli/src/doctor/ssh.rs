use super::Check;
use crate::ssh::{KEY_FILE, only_by_agent, only_by_agent_said};
use futures_util::future::join_all;
use kampr_node::Config;
use kampr_node::config::ssh::SshHost;
use kampr_node::ssh::probe;

const ID: &str = "ssh";

/// One per machine, asked side by side: each may take its whole connect timeout.
pub async fn checks(config: &Config) -> Vec<Check> {
    let (hosts, bad) = config.ssh_hosts();
    let mut checks: Vec<Check> = bad
        .into_iter()
        .map(|why| Check::fail(ID, why).fix("correct the [[ssh]] entry in config.toml"))
        .collect();
    checks.extend(join_all(hosts.iter().map(check)).await);
    checks
}

async fn check(host: &SshHost) -> Check {
    let SshHost { name, target, .. } = host;
    let answer = match probe(host).await {
        Ok(answer) => answer,
        Err(why) => {
            return Check::fail(ID, format!("{name}: {why}")).fix(format!(
                "`ssh -o BatchMode=yes {target} {} --version` has to answer",
                host.path
            ));
        }
    };
    if let Some(why) = &answer.refused {
        return Check::fail(ID, format!("{name}: {why}")).fix(format!("kampr ssh remove {name}"));
    }
    if only_by_agent(host).await {
        return Check::warn(ID, format!("{name}: {}", only_by_agent_said(host))).fix(KEY_FILE);
    }
    match answer.lingers {
        Some(false) => Check::warn(
            ID,
            format!("{name} answers ({target}, kampr {}), and its sessions end when ssh drops: lingering is off there", answer.kampr),
        )
        .fix(format!("loginctl enable-linger {}, on {target}", answer.user)),
        _ => Check::ok(ID, format!("{name} answers ({target}, kampr {})", answer.kampr)),
    }
}
