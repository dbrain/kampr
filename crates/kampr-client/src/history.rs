use serde::Deserialize;

/// One session in a node's archive (docs/30 §1), as `history.list` answers with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    pub id: String,
    pub node_id: String,
    pub session: String,
    pub kind: String,
    pub label: Option<String>,
    pub command: Option<String>,
    pub cwd: Option<String>,
    pub cohort: Option<String>,
    pub grant: Option<String>,
    pub agent_label: Option<String>,
    pub tags: Vec<String>,
    pub started_unix: i64,
    pub ended_unix: i64,
    pub exit: Option<kampr_core::wire::ExitEntry>,
    pub bytes: u64,
}

/// One hit of `history.search` (docs/30 §3), `search.convos` or `search.files` (§5). `pane` is
/// global, and empty for a file; `ended` says it has left the herd.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SearchHit {
    pub pane: String,
    pub line: String,
    pub ended: bool,
    pub title: String,
    pub turn: Option<String>,
    pub role: Option<String>,
    pub agent: Option<String>,
    pub cwd: Option<String>,
    pub path: Option<String>,
    pub row: Option<u32>,
    pub at: Option<u64>,
}

/// Whether a pane id is a conversation no pane is on, which has no terminal and is in no herd.
pub fn is_past(pane: &str) -> bool {
    pane.split_once('/')
        .is_some_and(|(_, local)| local.starts_with("past:"))
}

#[cfg(test)]
mod tests {
    use crate::Managed;

    #[test]
    fn a_search_answer_keeps_its_hits_and_why_it_stopped() {
        let ack: Managed = serde_json::from_value(serde_json::json!({
            "t": "managed", "op": "history.search", "ok": true,
            "hits": [{ "pane": "n/n:01JA", "line": "cargo test", "ended": true, "title": "build" }],
            "total": 3, "scanned_bytes": 4096, "stopped": "bytes"
        }))
        .expect("a managed");
        let hits = ack.hits.expect("hits");
        assert_eq!(
            (
                hits[0].pane.as_str(),
                hits[0].line.as_str(),
                hits[0].ended,
                hits[0].title.as_str()
            ),
            ("n/n:01JA", "cargo test", true, "build")
        );
        assert_eq!(
            (ack.total, ack.scanned_bytes, ack.stopped.as_deref()),
            (Some(3), Some(4096), Some("bytes"))
        );
    }
}
