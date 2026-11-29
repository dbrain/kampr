//! The actions a muffit pane offers: the daemon's `commands.list` (wire 3.8) where it has one,
//! else the verbs every 3.x daemon takes.

use kampr_core::conversation::{Action, ArgSpec, Suggestion};
use serde_json::{Value, json};

/// Verbs the pane drives some other way: controls, answers, steers and the catalog itself.
const NOT_ACTIONS: &[&str] = &[
    "models.list",
    "model.swap",
    "thinking.set",
    "mode.set",
    "permissions.set",
    "permission.answer",
    "question.answer",
    "question.withdraw",
    "queue.unqueue",
    "commands.list",
];

/// The verbs a 3.3 daemon takes as actions, under the ids panes have always been sent.
const FALLBACK: &[&str] = &[
    "compact",
    "cost",
    "revert",
    "changesets",
    "rewind",
    "btw",
    "context",
];

/// An action id's verb: the fallback's short ids name their verbs, a catalog id is its verb.
pub fn verb_of(id: &str) -> &str {
    match id {
        "compact" => "context.compact",
        other => other,
    }
}

fn id_of(verb: &str) -> &str {
    match verb {
        "context.compact" => "compact",
        other => other,
    }
}

fn arg(name: &str, label: &str, required: bool) -> ArgSpec {
    ArgSpec {
        name: name.into(),
        label: label.into(),
        required,
        options: Vec::new(),
    }
}

/// The arguments `handle_control` in muffit's `ws.rs` reads for a verb; the catalog names none.
fn args_of(verb: &str) -> Vec<ArgSpec> {
    match verb {
        "rewind" => vec![arg("changeset", "Changeset number, from /changesets", true)],
        "fork" => vec![
            arg("changeset", "Changeset", false),
            arg("to_seq", "Message", false),
        ],
        "btw" => vec![arg("question", "Question", true)],
        "context" => vec![arg("strategy", "Strategy", false)],
        "rename" => vec![arg("title", "Title", true)],
        "job.stop" => vec![arg("id", "Job", true)],
        "model.add" => vec![
            arg("name", "Name", true),
            arg("kind", "Kind", true),
            arg("model", "Model", true),
            arg("base_url", "Base URL", false),
            arg("api_key", "API key", false),
        ],
        "mcp.add" | "mcp.remove" | "mcp.enable" | "mcp.disable" | "mcp.approve" => {
            vec![arg("name", "Server", true)]
        }
        _ => Vec::new(),
    }
}

fn detail_of(verb: &str, summary: Option<&str>) -> Option<String> {
    let said = match verb {
        "context.compact" => "Summarise the conversation so far to free up context",
        "cost" => "Show this session's tokens and cost",
        "revert" => "Put back every file this session changed; /rewind goes back by turn",
        "changesets" => "List the turns that changed files, numbered for /rewind",
        "rewind" => "Undo a changeset and every one after it, files and conversation",
        "btw" => "Ask an aside that stays out of the history",
        "context" => "Show or switch the context strategy",
        _ => return summary.map(sentence),
    };
    Some(said.into())
}

fn sentence(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn action(verb: &str, summary: Option<&str>) -> Action {
    let id = id_of(verb);
    Action {
        id: id.into(),
        label: format!("/{id}"),
        detail: detail_of(verb, summary),
        args: args_of(verb),
        group: None,
        confirm: match verb {
            "rewind" => Some("That changeset and all after it are undone, files and conversation. The undone file changes are kept as a patch.".into()),
            "revert" => Some("Every file this session changed goes back to how it was.".into()),
            _ => None,
        },
    }
}

/// What the daemon is sent for an action: it reads numbers where a field and a typed line give text,
/// and keeps a rewind's undone changes only when asked to. A rewind to nowhere lists where it could go.
pub fn request(id: &str, mut args: Value) -> (&str, Value) {
    let verb = verb_of(id);
    for name in ["changeset", "to_seq"] {
        if let Some(n) = args[name].as_str().and_then(|s| s.trim().parse::<u64>().ok()) {
            args[name] = n.into();
        }
    }
    if verb != "rewind" {
        return (verb, args);
    }
    if args.get("changeset").is_none() && args.get("to_seq").is_none() {
        return ("changesets", json!({}));
    }
    args["backup"] = true.into();
    (verb, args)
}

pub fn fallback() -> Vec<Action> {
    FALLBACK.iter().map(|id| action(verb_of(id), None)).collect()
}

/// The actions of a `commands.list` payload, `None` when it lists nothing readable.
pub fn from_catalog(payload: &Value) -> Option<Vec<Action>> {
    let actions: Vec<Action> = payload["commands"]
        .as_array()?
        .iter()
        .filter_map(|c| Some((c["verb"].as_str()?, c["summary"].as_str())))
        .filter(|(verb, _)| !NOT_ACTIONS.contains(verb))
        .map(|(verb, summary)| action(verb, summary))
        .collect();
    (!actions.is_empty()).then_some(actions)
}

pub fn suggestions(actions: &[Action], query: &str) -> Vec<Suggestion> {
    actions
        .iter()
        .filter(|a| a.id.starts_with(query))
        .map(|a| Suggestion {
            id: a.id.clone(),
            label: a.label.clone(),
            detail: a.detail.clone(),
        })
        .collect()
}

/// A composer line that is one of the actions, as `/<id> <words>`: its id and arguments, the
/// words going to its first argument.
pub fn slash(actions: &[Action], text: &str) -> Option<(String, Value)> {
    let line = text.trim().strip_prefix('/')?;
    let (id, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let action = actions.iter().find(|a| a.id == id)?;
    let rest = rest.trim();
    // Nothing typed is confirmed, so as in muffit's own terminal a typed rewind only shows what it
    // would do until it ends in `yes`.
    let (rest, sure) = match (action.id.as_str(), rest.strip_suffix("yes")) {
        ("rewind", Some(target)) => (target.trim(), true),
        _ => (rest, action.id != "rewind"),
    };
    let args = match action.args.first() {
        Some(first) if !rest.is_empty() && !sure => json!({ first.name.clone(): rest, "dry_run": true }),
        Some(first) if !rest.is_empty() => json!({ first.name.clone(): rest }),
        _ => json!({}),
    };
    Some((action.id.clone(), args))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A row's name was the whole summary, so nothing on it said what to type; and muffit's revert
    // puts back the session's every change, not the last.
    #[test]
    fn an_action_is_named_as_it_is_typed_and_says_what_it_does() {
        let listed = from_catalog(&json!({ "commands": [
            { "verb": "revert", "summary": "revert the working tree to a checkpoint" },
            { "verb": "fork", "summary": "fork the conversation into a new session" },
            { "verb": "context.compact" },
            { "verb": "novel" }
        ] }))
        .unwrap();
        let said: Vec<_> = listed
            .iter()
            .map(|a| (a.label.as_str(), a.detail.as_deref(), a.confirm.is_some()))
            .collect();
        assert_eq!(
            said,
            [
                (
                    "/revert",
                    Some("Put back every file this session changed; /rewind goes back by turn"),
                    true
                ),
                ("/fork", Some("Fork the conversation into a new session"), false),
                (
                    "/compact",
                    Some("Summarise the conversation so far to free up context"),
                    false
                ),
                ("/novel", None, false),
            ]
        );
        let suggested = suggestions(&listed, "re");
        assert_eq!(
            (suggested[0].label.as_str(), suggested[0].detail.as_deref()),
            (
                "/revert",
                Some("Put back every file this session changed; /rewind goes back by turn")
            )
        );
    }

    // The daemon reads a changeset as a number and was sent the field's text, so every rewind from
    // here was refused; and it keeps the undone changes only when told to.
    #[test]
    fn a_rewind_is_sent_as_the_daemon_reads_it() {
        for (id, args, verb, sent) in [
            (
                "rewind",
                json!({ "changeset": " 2 " }),
                "rewind",
                json!({ "changeset": 2, "backup": true }),
            ),
            ("rewind", json!({}), "changesets", json!({})),
            ("fork", json!({ "to_seq": "7" }), "fork", json!({ "to_seq": 7 })),
            (
                "rename",
                json!({ "title": "2" }),
                "rename",
                json!({ "title": "2" }),
            ),
            ("compact", json!({}), "context.compact", json!({})),
        ] {
            assert_eq!(request(id, args), (verb, sent), "{id}");
        }
    }

    #[test]
    fn a_typed_rewind_is_a_look_until_it_says_yes() {
        let actions = fallback();
        for (line, args) in [
            ("/rewind", json!({})),
            ("/rewind 2", json!({ "changeset": "2", "dry_run": true })),
            ("/rewind 2 yes", json!({ "changeset": "2" })),
        ] {
            assert_eq!(slash(&actions, line), Some(("rewind".into(), args)), "{line}");
        }
    }

    #[test]
    fn a_slash_line_names_an_action_and_fills_its_first_argument() {
        let actions = from_catalog(&json!({ "commands": [
            { "verb": "rename", "summary": "rename the session" },
            { "verb": "context.compact", "summary": "compact" },
            { "verb": "model.swap", "summary": "switch" }
        ] }))
        .unwrap();
        assert_eq!(
            actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["rename", "compact"]
        );
        assert_eq!(
            slash(&actions, "/rename a title"),
            Some(("rename".into(), json!({ "title": "a title" })))
        );
        assert_eq!(slash(&actions, "/compact"), Some(("compact".into(), json!({}))));
        assert_eq!(slash(&actions, "/model.swap x"), None);
        assert_eq!(slash(&actions, "rename it"), None);
    }
}
