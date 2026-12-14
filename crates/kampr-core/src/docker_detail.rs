//! `docker.detail` asked with a cursor (docs/19): an answer carries only what moved since the
//! cursor, and this is how a client lays it over what it holds.

use serde_json::Value;

pub const LOGS: usize = 200;
pub const EVENTS: usize = 100;

/// `None` for a delta that does not follow from what is held, which a client drops and asks again
/// with the cursor it has: two asks in flight at once would otherwise append the same lines twice.
pub fn merge(held: Option<&Value>, answer: &Value) -> Option<Value> {
    if answer["delta"] != true {
        return Some(answer.clone());
    }
    let held = held.filter(|h| h["cursor"].is_string() && h["cursor"] == answer["since"])?;
    let mut out = answer.clone();
    for key in answer["kept"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        out[key] = held[key].clone();
    }
    for (key, cap) in [("logs", LOGS), ("events", EVENTS)] {
        let mut all: Vec<Value> = held[key].as_array().cloned().unwrap_or_default();
        all.extend(answer[key].as_array().cloned().unwrap_or_default());
        out[key] = Value::Array(all.split_off(all.len().saturating_sub(cap)));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_delta_keeps_what_it_names_appends_the_streams_and_replaces_the_rest() {
        let held = json!({ "cursor": "a", "env": ["A=1"], "logs": [{"line": "1"}], "events": [], "stats": {"pids": 1}, "health": "starting" });
        let answer = json!({ "delta": true, "since": "a", "cursor": "b", "kept": ["env"], "logs": [{"line": "2"}], "stats": {"pids": 2} });
        let merged = merge(Some(&held), &answer).unwrap();
        assert_eq!(merged["env"], json!(["A=1"]));
        assert_eq!(merged["logs"], json!([{"line": "1"}, {"line": "2"}]));
        assert_eq!(merged["stats"]["pids"], 2);
        assert!(
            merged.get("health").is_none(),
            "a field the delta left out is gone, not kept: {merged}"
        );
        assert_eq!(merged["cursor"], "b");
    }

    #[test]
    fn a_delta_from_another_cursor_is_dropped_and_a_whole_answer_replaces() {
        let held = json!({ "cursor": "a", "logs": [{"line": "1"}] });
        assert_eq!(
            merge(
                Some(&held),
                &json!({ "delta": true, "since": "z", "cursor": "b" })
            ),
            None
        );
        assert_eq!(
            merge(None, &json!({ "delta": true, "since": "a", "cursor": "b" })),
            None
        );
        let whole = json!({ "cursor": "c", "logs": [] });
        assert_eq!(merge(Some(&held), &whole), Some(whole));
    }

    #[test]
    fn the_streams_keep_their_newest() {
        let held = json!({ "cursor": "a", "logs": (0..LOGS).map(|n| json!(n)).collect::<Vec<_>>() });
        let merged = merge(
            Some(&held),
            &json!({ "delta": true, "since": "a", "cursor": "b", "logs": [LOGS] }),
        )
        .unwrap();
        let logs = merged["logs"].as_array().unwrap();
        assert_eq!(
            (logs.len(), &logs[0], &logs[LOGS - 1]),
            (LOGS, &json!(1), &json!(LOGS))
        );
    }
}
