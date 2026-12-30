use anyhow::Context;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MOST: u64 = 4 << 20;
const DEFAULT: &str = "default";

// Claude reads a silent exit 0 as no decision (#627), so every failure here is one.
pub fn run(socket: &Path) {
    let _ = relay(socket);
}

// What the installed command names when no node put its own socket in the environment.
pub fn named(socket: &Path) -> std::io::Result<PathBuf> {
    match socket.as_os_str() == DEFAULT {
        true => Ok(kampr_keep::runtime()?.join(kampr_node::hooks::SOCKET)),
        false => Ok(socket.to_path_buf()),
    }
}

pub fn fire(socket: &Path, name: &str, fields: &[String]) -> anyhow::Result<()> {
    let mut given = serde_json::Map::new();
    for field in fields {
        let (field, value) = field
            .split_once('=')
            .with_context(|| format!("{field:?} is not a field: write it as name=value"))?;
        given.insert(field.into(), value.into());
    }
    let event = serde_json::json!({ "hook_event_name": "KamprFire", "name": name, "fields": given });
    let reply = kampr_client::hooks::exchange(&named(socket)?, event.to_string().as_bytes())
        .context("no node is answering on this machine")?;
    match String::from_utf8_lossy(&reply).trim() {
        "ok" => Ok(()),
        "" => anyhow::bail!("this machine's node is older than `kampr fire`"),
        why => anyhow::bail!("{why}"),
    }
}

fn relay(socket: &Path) -> std::io::Result<()> {
    let mut event = Vec::new();
    std::io::stdin().take(MOST + 1).read_to_end(&mut event)?;
    if event.len() as u64 > MOST {
        return Ok(());
    }
    let reply = kampr_client::hooks::exchange(&named(socket)?, &event)?;
    if !reply.is_empty() {
        let mut out = std::io::stdout().lock();
        out.write_all(&reply)?;
        out.flush()?;
    }
    Ok(())
}
