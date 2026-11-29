//! What a command's result says: the daemon answers some verbs with a structure rather than words.

use serde_json::Value;

pub fn said(verb: &str, payload: &Value) -> Option<String> {
    let words = || {
        payload
            .as_str()
            .or_else(|| payload["text"].as_str())
            .map(str::to_string)
    };
    match verb {
        "changesets" => payload["changesets"].as_array().map(|sets| changesets(sets)),
        "rewind" if payload.is_object() => rewind(payload),
        "revert" if payload.is_object() => revert(payload),
        "cost" if payload.is_object() => cost(payload),
        _ => None,
    }
    .or_else(words)
}

fn changesets(sets: &[Value]) -> String {
    if sets.is_empty() {
        return "no turn of this session has changed a file".into();
    }
    sets.iter()
        .enumerate()
        .map(|(i, set)| {
            let files: Vec<&str> = list(&set["files"])
                .iter()
                .filter_map(|f| f["path"].as_str().map(name))
                .collect();
            let ask = set["ask"].as_str().unwrap_or_default().trim();
            let ask = ask.lines().next().unwrap_or_default();
            format!("#{} {ask} ({})", i + 1, files.join(", "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn rewind(payload: &Value) -> Option<String> {
    let refused = list(&payload["refused"]);
    if !refused.is_empty() {
        return Some(format!(
            "not rewound, changed outside the session: {}",
            pairs(refused)
        ));
    }
    let restored = payload["restored"].as_array()?;
    let files = names(restored);
    let conversation = payload["conversation"] == true;
    let mut out = match payload["dry_run"] == true {
        true => format!("would restore {files}"),
        false => format!("restored {files}"),
    };
    if conversation {
        out.push_str(" and the conversation before it");
    }
    if let Some(patch) = payload["backup"].as_str() {
        out.push_str(&format!("; the undone changes are in {patch}"));
    }
    Some(out)
}

fn revert(payload: &Value) -> Option<String> {
    let reverted = payload["reverted"].as_array()?;
    let refused = list(&payload["refused"]);
    if reverted.is_empty() && refused.is_empty() {
        return Some("nothing to revert".into());
    }
    let mut out = format!("reverted {}", names(reverted));
    if !refused.is_empty() {
        out.push_str(&format!("; refused: {}", pairs(refused)));
    }
    Some(out)
}

fn cost(payload: &Value) -> Option<String> {
    let tokens = |key: &str| payload[key].as_u64();
    let (read, wrote) = (tokens("prompt_tokens")?, tokens("completion_tokens")?);
    let calls = tokens("model_calls").unwrap_or_default();
    Some(format!("{read} tokens in, {wrote} out, {calls} requests"))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn names(paths: &[Value]) -> String {
    let files: Vec<&str> = paths.iter().filter_map(Value::as_str).map(name).collect();
    match files.len() {
        0 => "no files".into(),
        n => format!("{n} file{}: {}", if n == 1 { "" } else { "s" }, files.join(", ")),
    }
}

fn pairs(refused: &[Value]) -> String {
    refused
        .iter()
        .map(|r| match (r[0].as_str(), r[1].as_str()) {
            (Some(path), Some(why)) => format!("{} ({why})", name(path)),
            _ => r.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Each of these answered "done", so there was no number to give /rewind.
    #[test]
    fn a_structured_result_is_said_in_words() {
        for (verb, payload, words) in [
            (
                "changesets",
                json!({ "changesets": [{ "ask": "fix it\nplease", "files": [{ "path": "/p/a.rs", "kind": "added" }] }] }),
                "#1 fix it (a.rs)",
            ),
            (
                "changesets",
                json!({ "changesets": [] }),
                "no turn of this session has changed a file",
            ),
            (
                "rewind",
                json!({ "restored": ["/p/a.rs"], "refused": [], "conversation": true, "backup": "/b/x.patch" }),
                "restored 1 file: a.rs and the conversation before it; the undone changes are in /b/x.patch",
            ),
            (
                "rewind",
                json!({ "restored": ["/p/a.rs", "/p/b.rs"], "refused": [], "dry_run": true }),
                "would restore 2 files: a.rs, b.rs",
            ),
            (
                "rewind",
                json!({ "restored": [], "refused": [["/p/a.rs", "edited"]] }),
                "not rewound, changed outside the session: a.rs (edited)",
            ),
            ("rewind", json!("rewind needs one"), "rewind needs one"),
            (
                "revert",
                json!({ "reverted": [], "refused": [] }),
                "nothing to revert",
            ),
            (
                "revert",
                json!({ "reverted": ["/p/a.rs"], "refused": [["/p/b.rs", "edited"]] }),
                "reverted 1 file: a.rs; refused: b.rs (edited)",
            ),
            (
                "cost",
                json!({ "prompt_tokens": 12, "completion_tokens": 3, "model_calls": 2 }),
                "12 tokens in, 3 out, 2 requests",
            ),
            ("context", json!({ "text": "half full" }), "half full"),
        ] {
            assert_eq!(said(verb, &payload).as_deref(), Some(words), "{verb} {payload}");
        }
        assert_eq!(said("clear", &json!({})), None);
    }
}
