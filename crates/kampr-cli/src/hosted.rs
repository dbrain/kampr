//! `kampr hosted`: what another machine's node runs here over ssh (docs/15 "A machine reached over
//! ssh"). Its stdin and stdout are the link, it binds nothing, and it keeps its own config, key and
//! device store beside this machine's own, whose settings it takes.

mod alone;
mod standing;

use crate::dirs::Dirs;
use crate::peer_stdio::{log_to_stderr, take_stdout};
use crate::service;
use alone::Alone;
use anyhow::Result;
use kampr_node::child::hosted::{REFUSED, greeting};
use kampr_node::child::{PeerStdio, Refusal, serve_parent, settle};
use kampr_node::config::Config;
use kampr_node::ssh::Answer;
use kampr_node::{BUILD, Node, hooks};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

/// How often a child looks for a node of this machine's own, which it makes way for.
const LOOK: Duration = Duration::from_secs(5);

pub fn run(dirs: &Dirs, check: bool) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    if check {
        // A login shell's own output may not have ended its line.
        println!("\n{}", serde_json::to_string(&runtime.block_on(answer(dirs)))?);
        return Ok(());
    }
    let mut link = std::fs::File::from(take_stdout()?);
    log_to_stderr();
    link.write_all(greeting().as_bytes())?;
    // Through the standard handle, whose buffer is the one the runtime's stdin reads on from.
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let spec = PeerStdio::decode(line.trim())?;
    let served = runtime.block_on(serve(dirs, &spec, link));
    if let Err(e) = &served {
        match e.downcast_ref::<Refusal>() {
            Some(refusal) => eprintln!("{REFUSED}{refusal}"),
            None => eprintln!("kampr: {e:#}"),
        }
    }
    // The blocking read of stdin cannot be cancelled, and dropping the runtime would wait on it.
    std::process::exit(i32::from(served.is_err()))
}

async fn answer(dirs: &Dirs) -> Answer {
    let user = service::username();
    Answer {
        kampr: BUILD.into(),
        refused: standing::refusal(&dirs.config()).await,
        lingers: service::ends_at_logout(&user).map(|ends| !ends),
        user,
    }
}

async fn serve(dirs: &Dirs, spec: &PeerStdio, link: std::fs::File) -> Result<()> {
    let own = dirs.config();
    if let Some(why) = standing::refusal(&own).await {
        return refuse(&why);
    }
    let (config_dir, state_dir) = beside(dirs);
    let _alone = match Alone::take(&state_dir, spec).await? {
        Ok(alone) => alone,
        Err(why) => return refuse(&why),
    };
    let (config, state) = settle(
        inherited(dirs, &spec.node_name),
        &config_dir,
        Some(&state_dir),
        spec,
    )?;
    let node = Node::start(config, &state).await?;
    let writer = tokio::fs::File::from_std(link);
    tokio::select! {
        served = serve_parent(node, &spec.hub_key, tokio::io::stdin(), writer) => served,
        why = standing::appears(&own, LOOK) => refuse(&why),
    }
}

fn refuse(why: &str) -> Result<()> {
    eprintln!("{REFUSED}{why}");
    std::process::exit(1)
}

/// Where this machine's own node keeps its state, which it may not have.
fn own_state(dirs: &Dirs) -> PathBuf {
    match Config::load(&dirs.config()) {
        Ok(own) => own.resolve_state_dir(dirs.state_override()),
        Err(_) => dirs.state(),
    }
}

fn beside(dirs: &Dirs) -> (PathBuf, PathBuf) {
    (dirs.config().join("hosted"), own_state(dirs).join("hosted"))
}

/// This machine's own settings, read afresh each time, less everything about being reached and
/// about reaching others: the hub is what does both.
fn inherited(dirs: &Dirs, name: &str) -> Config {
    let fresh = Config::bootstrap(name);
    let mut config = match Config::load(&dirs.config()) {
        Ok(own) => Config {
            server: fresh.server,
            mesh: fresh.mesh,
            ssh: fresh.ssh,
            ..own
        },
        Err(_) => fresh,
    };
    config.push.enabled = false;
    config.update.check = false;
    // The hooks in a Claude that started outside a kampr session dial the machine's own node.
    config.hooks.socket = hooks::socket(&config, &own_state(dirs)).display().to_string();
    // Every reconnect starts a node, and a program lost since the last one may be what ended it.
    if config.native.resume.trim() == "auto" {
        config.native.resume = "ask".into();
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(config: &std::path::Path) -> Dirs {
        Dirs {
            config_dir: Some(config.to_path_buf()),
            state_dir: None,
        }
    }

    #[test]
    fn a_hook_dials_where_the_machines_own_node_would_listen() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        let name = |config: &Config| {
            let socket = std::path::Path::new(&config.hooks.socket);
            socket.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(
            name(&inherited(&dirs, "box")),
            hooks::SOCKET,
            "no config of its own"
        );

        let mut own = Config::bootstrap("own");
        own.save(dir.path()).unwrap();
        assert_eq!(name(&inherited(&dirs, "box")), hooks::SOCKET);

        own.state_dir = dir.path().join("state").display().to_string();
        own.save(dir.path()).unwrap();
        let there = hooks::socket(&own, &dir.path().join("state"));
        assert_eq!(inherited(&dirs, "box").hooks.socket, there.display().to_string());
        assert_ne!(name(&inherited(&dirs, "box")), hooks::SOCKET);

        own.hooks.socket = "/run/own/hooks.sock".into();
        own.save(dir.path()).unwrap();
        assert_eq!(inherited(&dirs, "box").hooks.socket, "/run/own/hooks.sock");
    }

    #[test]
    fn a_reconnect_runs_no_lost_program_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut own = Config::bootstrap("own");
        for (set, taken) in [("auto", "ask"), ("ask", "ask"), ("off", "off")] {
            own.native.resume = set.into();
            own.save(dir.path()).unwrap();
            assert_eq!(inherited(&dirs(dir.path()), "box").native.resume, taken);
        }
    }
}
