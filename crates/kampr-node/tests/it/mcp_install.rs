//! docs/28 phase 3: `mcp.install` adds `kampr mcp` to Claude on a node, as the person would at
//! that machine. Claude is a script here that records how it was called.

use crate::paste_mesh::Fixture;
use serde_json::{Value, json};
use std::path::Path;

const CLAUDE: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$(dirname "$0")/args"
if [ -f "$(dirname "$0")/exists" ]; then
  echo "MCP server kampr already exists in user config" >&2
  exit 1
fi
if [ -f "$(dirname "$0")/broken" ]; then
  echo "settings.json is not valid JSON" >&2
  exit 1
fi
"#;

fn fake_claude(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude");
    std::fs::write(&path, CLAUDE).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

async fn install(f: &mut Fixture, node: &str) -> Value {
    f.client
        .send(json!({ "t": "manage", "op": "mcp.install", "node": node, "rid": 7 }))
        .await;
    f.client.reply("managed").await
}

#[tokio::test(flavor = "multi_thread")]
async fn installing_runs_claude_mcp_add_on_the_node_and_an_existing_entry_is_fine() {
    let dir = tempfile::tempdir().unwrap();
    let claude = fake_claude(dir.path());
    // **The peer, never the hub.** The tweak reaches only the peer, and the hub's Claude is this
    // machine's real one: an install addressed to the hub writes the developer's own config.
    let mut f = Fixture::start_tweaked(|config| config.claude.binary = claude).await;
    let peer = f.herd.peer_id().to_string();

    let ack = install(&mut f, &peer).await;
    assert_eq!(
        (&ack["ok"], &ack["installed"]),
        (&json!(true), &json!(true)),
        "{ack}"
    );
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(
        args[..6],
        ["mcp", "add", "--scope", "user", "kampr", "--"],
        "{args:?}"
    );
    assert_eq!(args[7], "mcp", "{args:?}");
    assert!(Path::new(args[6]).is_absolute(), "{args:?}");

    std::fs::write(dir.path().join("exists"), "").unwrap();
    let ack = install(&mut f, &peer).await;
    assert_eq!(
        (&ack["ok"], &ack["installed"]),
        (&json!(true), &json!(false)),
        "{ack}"
    );

    std::fs::remove_file(dir.path().join("exists")).unwrap();
    std::fs::write(dir.path().join("broken"), "").unwrap();
    let ack = install(&mut f, &peer).await;
    assert_eq!(ack["ok"], false, "{ack}");
    assert!(
        ack["message"].as_str().unwrap().contains("not valid JSON"),
        "{ack}"
    );
}
