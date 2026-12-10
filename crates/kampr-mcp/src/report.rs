use crate::run::Run;
use kampr_core::question::Shape;
use kampr_core::wire::{NodeEntry, PaneEntry};
use std::time::{SystemTime, UNIX_EPOCH};

/// One machine on one line: whether it answers, where it is, and what it listens on.
pub fn node(n: &NodeEntry) -> String {
    let reach = if n.is_reachable() {
        "reachable"
    } else {
        "unreachable"
    };
    let here = if n.kind == "local" {
        ", this herd's own machine"
    } else {
        ""
    };
    let mut line = format!("{} ({reach}{here})", n.name);
    if !n.tags.is_empty() {
        line += &format!("; tagged {}", n.tags.join(", "));
    }
    if let Some(addrs) = &n.addrs {
        line += &match addrs.is_empty() {
            true => "; no addresses".into(),
            false => format!("; addresses {}", addrs.join(", ")),
        };
    }
    if let Some(ports) = &n.ports {
        let listed: Vec<String> = ports
            .iter()
            .map(|p| {
                let about: Vec<&str> = p
                    .command
                    .as_deref()
                    .into_iter()
                    .chain((p.web == Some(false)).then_some("not HTTP"))
                    .collect();
                match about.is_empty() {
                    true => p.port.to_string(),
                    false => format!("{} ({})", p.port, about.join(", ")),
                }
            })
            .collect();
        line += &match listed.is_empty() {
            true => "; listening on nothing".into(),
            false => format!("; listening on {}", listed.join(", ")),
        };
    }
    line
}

/// One session as an agent reads it: where, what, how it stands, and what it last printed.
pub fn session(node: &str, run: &Run, lines: &[String]) -> String {
    let mut out = format!(
        "session {}\nnode {node}\n$ {}\n{}\n",
        run.id(),
        run.command(),
        state(run)
    );
    if !lines.is_empty() {
        out.push_str(&format!("--- last {} lines ---\n", lines.len()));
        out.push_str(&lines.join("\n"));
        out.push('\n');
    }
    out
}

/// A command typed into one of the agent's shells. `finished` says the shell has drawn its next
/// prompt, which reported the command's exit status; otherwise the shell's own state stands.
pub fn typed(node: &str, run: &Run, command: &str, finished: bool, lines: &[String]) -> String {
    let status = match (finished, run) {
        (true, Run::Live(pane)) => {
            let code = pane.fleet.as_ref().and_then(|f| f.shell?.exit_code);
            let how = code.map_or_else(
                || "ended, and the shell did not say how".into(),
                |c| format!("exited {c}"),
            );
            format!(
                "state: {how}; the shell is at its prompt again, ready for the next command with in: {}",
                run.id()
            )
        }
        _ => state(run),
    };
    let mut out = format!("session {}\nnode {node}\n$ {command}\n{status}\n", run.id());
    let lines = &lines[lines.len().saturating_sub(LINES_SHOWN)..];
    if !lines.is_empty() {
        out.push_str(&format!("--- last {} lines ---\n", lines.len()));
        out.push_str(&lines.join("\n"));
        out.push('\n');
    }
    out
}

/// As many of a typed command's lines as a one-off's report carries.
const LINES_SHOWN: usize = 40;

pub fn state(run: &Run) -> String {
    match run {
        Run::Live(pane) => live(pane),
        Run::Ended(entry) => {
            let how = match entry.exit.as_ref().map(|e| (e.code, e.signal)) {
                Some((_, Some(signal))) => format!("killed by signal {signal}"),
                Some((Some(code), None)) => format!("exited {code}"),
                _ => "ended, and nothing recorded how".into(),
            };
            format!(
                "state: {how}; ended {} and left the herd, and its output stays readable with kampr_output and kampr_grep",
                ago(entry.ended_unix)
            )
        }
    }
}

fn live(pane: &PaneEntry) -> String {
    let Some(fleet) = &pane.fleet else {
        return "state: not a session an agent started".into();
    };
    match fleet.state.as_str() {
        "exited" => match (fleet.exit_code, fleet.signal) {
            (_, Some(signal)) => format!("state: killed by signal {signal}"),
            (Some(code), None) => format!("state: exited {code}"),
            (None, None) => "state: ended, and nothing recorded how".into(),
        },
        "idle" => match fleet.shell.and_then(|s| s.exit_code) {
            Some(code) => format!("state: a shell at its prompt; its last command exited {code}"),
            None => "state: a shell at its prompt".into(),
        },
        "waiting" => match &fleet.question {
            Some(q) if q.shape == Shape::Secret => format!(
                "state: waiting for a password at {:?}. Only a person may type it: ask the operator to answer it in Kampr.",
                q.prompt
            ),
            Some(q) => {
                let guessed = if q.inferred {
                    " (read off the screen: this command changed user, so the kernel could not say)"
                } else {
                    ""
                };
                format!("state: waiting for an answer at {:?}{guessed}", q.prompt)
            }
            None => "state: waiting for an answer".into(),
        },
        "quiet" => format!(
            "state: running, silent for {}s, and nothing says it is waiting",
            fleet.quiet_seconds.unwrap_or_default()
        ),
        _ => "state: running".into(),
    }
}

fn ago(unix: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let secs = (now - unix).max(0);
    match secs {
        0..60 => format!("{secs}s ago"),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::node;
    use kampr_core::wire::NodeEntry;
    use serde_json::json;

    fn entry(fields: serde_json::Value) -> NodeEntry {
        let mut base = json!({ "id": "01J", "name": "shed", "kind": "peer", "online": true });
        for (k, v) in fields.as_object().into_iter().flatten() {
            base[k] = v.clone();
        }
        serde_json::from_value(base).expect("a node")
    }

    #[test]
    fn a_machine_is_one_line_with_its_addresses_and_what_listens_on_it() {
        for (fields, want) in [
            (json!({}), "shed (reachable)"),
            (
                json!({ "kind": "local", "addrs": [], "ports": [] }),
                "shed (reachable, this herd's own machine); no addresses; listening on nothing",
            ),
            (
                json!({
                    "addrs": ["192.168.1.6", "fd00::6"],
                    "ports": [
                        { "port": 22 },
                        { "port": 5173, "pid": 4242, "command": "node" },
                    ],
                }),
                "shed (reachable); addresses 192.168.1.6, fd00::6; listening on 22, 5173 (node)",
            ),
            (
                json!({
                    "tags": ["work", "gpu"],
                    "ports": [
                        { "port": 5432, "command": "postgres", "web": false },
                        { "port": 6379, "web": false },
                        { "port": 5173, "command": "node", "web": true },
                    ],
                }),
                "shed (reachable); tagged work, gpu; listening on 5432 (postgres, not HTTP), 6379 (not HTTP), 5173 (node)",
            ),
        ] {
            assert_eq!(node(&entry(fields.clone())), want, "{fields}");
        }
    }
}
