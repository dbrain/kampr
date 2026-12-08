use kampr_core::question::Shape;
use kampr_core::wire::PaneEntry;

/// One session as an agent reads it: where, what, how it stands, and what it last printed.
pub fn session(node: &str, pane: &PaneEntry, lines: &[String]) -> String {
    let command = pane.fleet.as_ref().map_or("", |f| f.command.as_str());
    let mut out = format!("session {}\nnode {node}\n$ {command}\n{}\n", pane.id, state(pane));
    if !lines.is_empty() {
        out.push_str(&format!("--- last {} lines ---\n", lines.len()));
        out.push_str(&lines.join("\n"));
        out.push('\n');
    }
    out
}

pub fn state(pane: &PaneEntry) -> String {
    let Some(fleet) = &pane.fleet else {
        return "state: not a session an agent started".into();
    };
    match fleet.state.as_str() {
        "exited" => match (fleet.exit_code, fleet.signal) {
            (_, Some(signal)) => format!("state: killed by signal {signal}"),
            (Some(code), None) => format!("state: exited {code}"),
            (None, None) => "state: ended, and nothing recorded how".into(),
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
