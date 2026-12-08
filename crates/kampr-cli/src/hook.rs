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
