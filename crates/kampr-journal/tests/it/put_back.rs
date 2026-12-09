//! A prompt Claude put back in its box is withdrawn only when it is the newest turn and the box
//! reads its words (#700).

use crate::common::*;
use serde_json::json;

fn rec(uuid: &str, parent: &str, kind: &str, text: &str) -> serde_json::Value {
    json!({
        "type": kind,
        "uuid": uuid,
        "parentUuid": parent,
        "timestamp": "2026-12-09T08:51:58.045Z",
        "message": { "role": kind, "content": text },
    })
}

#[test]
fn only_the_unanswered_prompt_the_box_reads_back_is_withdrawn() {
    for (tag, after, words, withdrawn) in [
        ("pb-same", None, "any gaps? anything else", true),
        ("pb-wrapped", None, "any gaps?\n anything  else", true),
        ("pb-other", None, "any gaps?", false),
        ("pb-empty", None, "", false),
        ("pb-answered", Some("an answer"), "any gaps? anything else", false),
    ] {
        let id = format!("{tag}-p");
        let mut records = vec![
            rec(&format!("{tag}-1"), "root", "user", "hello"),
            rec(&format!("{tag}-2"), &format!("{tag}-1"), "assistant", "hi"),
            rec(&id, &format!("{tag}-2"), "user", "any gaps? anything else"),
        ];
        records.extend(after.map(|text| rec(&format!("{tag}-a"), &id, "assistant", text)));
        let mut scratch = scratch_claude(tag, &records);
        scratch.turns();
        assert_eq!(scratch.journal.put_back(words), withdrawn, "{tag}");
        let turns = scratch.turns();
        assert_eq!(
            turns.iter().any(|t| t.id == id && t.blocks.is_empty()),
            withdrawn,
            "{tag}: {turns:?}"
        );
    }
}
