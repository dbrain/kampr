//! What an agent asking to reach the herd is offered (docs/28), said the same on the node's card and
//! in the form `kampr mcp` puts in the agent's own terminal.

/// Each key is a `kampr_auth::grants::Mode`; Deny is offered beside them.
pub const MODES: [(&str, &str, &str); 4] = [
    (
        "ask_new",
        "Ask for new places",
        "Asks the first time it runs in a folder on a machine",
    ),
    (
        "ask_each",
        "Ask every time",
        "Asks before every command and every keystroke",
    ),
    ("yolo", "Allow everything", "Never asks"),
    ("read_only", "Look only", "Sees the herd and changes nothing"),
];

pub const REACH: &str = "It will run commands, read their output, copy files and type into terminals on every machine in \
                         the herd, as anyone with this machine's Kampr can. Revoke it from Devices at any time.";

fn named(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

pub fn question(agent: Option<&str>, cwd: Option<&str>, host: Option<&str>) -> String {
    let agent = named(agent).unwrap_or("An agent");
    match (named(cwd), named(host)) {
        (Some(cwd), Some(host)) => format!("{agent} in {cwd} on {host} wants to reach your herd"),
        (Some(cwd), None) => format!("{agent} in {cwd} wants to reach your herd"),
        _ => format!("{agent} wants to reach your herd"),
    }
}
