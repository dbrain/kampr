//! A plan Claude presents is part of what it said, not a tool call with nothing in it (#704).

use crate::common::*;
use kampr_journal::{Block, CodeRole, ToolState};
use serde_json::{Value, json};

const FILE: &str = "/home/u/.claude/plans/a-plan.md";

fn uses(uuid: &str, blocks: Value) -> Value {
    json!({ "type": "assistant", "uuid": uuid, "message": { "content": blocks } })
}

fn result(uuid: &str, id: &str, text: &str, is_error: bool, extra: Value) -> Value {
    json!({
        "type": "user", "uuid": uuid,
        "message": { "content": [
            { "type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error }
        ] },
        "toolUseResult": extra,
    })
}

fn entered() -> Value {
    json!({ "type": "attachment", "uuid": "at", "attachment": { "type": "plan_mode", "planFilePath": FILE } })
}

fn writes(id: &str, text: &str) -> Value {
    json!({ "type": "tool_use", "id": id, "name": "Write", "input": { "file_path": FILE, "content": text } })
}

fn edits(id: &str, old: &str, new: &str) -> Value {
    json!({ "type": "tool_use", "id": id, "name": "Edit",
        "input": { "file_path": FILE, "old_string": old, "new_string": new } })
}

fn presents(id: &str, plan: Option<&str>) -> Value {
    let input = match plan {
        Some(plan) => json!({ "plan": plan, "planFilePath": FILE }),
        None => json!({}),
    };
    json!({ "type": "tool_use", "id": id, "name": "ExitPlanMode", "input": input })
}

fn rejected(said: &str) -> String {
    format!(
        "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a \
         file edit, the new_string was NOT written to the file). To tell you how to proceed, the user \
         said:\n{said}\n\nNote: The user's next message may contain a correction or preference."
    )
}

/// Every plan presented: its text, its card's state, and what was sent back with it.
fn plans(name: &str, records: &[Value]) -> Vec<(String, ToolState, Option<String>)> {
    let mut scratch = scratch_claude(name, records);
    let turns = scratch.turns();
    let mut out = Vec::new();
    for turn in &turns {
        let mut state = None;
        for block in &turn.blocks {
            match block {
                Block::Tool { state: s, name, .. } => state = (name == "ExitPlanMode").then_some(*s),
                Block::Code {
                    role: Some(CodeRole::Plan),
                    text,
                    lang,
                } => {
                    assert_eq!(lang.as_deref(), Some("markdown"));
                    out.push((text.clone(), state.expect("a card before its plan"), None));
                }
                Block::Code {
                    role: Some(CodeRole::Output),
                    text,
                    ..
                } if state.is_some() => {
                    out.last_mut().expect("a plan before its answer").2 = Some(text.clone());
                }
                _ => {}
            }
        }
    }
    out
}

#[test]
fn a_presented_plan_is_carried_with_the_call() {
    let said = plans(
        "plan-plain",
        &[uses("a1", json!([presents("t1", Some("# Plan"))]))],
    );
    assert_eq!(said, [("# Plan".into(), ToolState::Running, None)]);
}

/// Written and presented in one message, the call's input is empty.
#[test]
fn a_plan_written_in_the_same_message_is_the_one_drawn() {
    let said = plans(
        "plan-same-message",
        &[
            entered(),
            uses("a1", json!([writes("w1", "# New"), presents("t1", None)])),
        ],
    );
    assert_eq!(said, [("# New".into(), ToolState::Running, None)]);
}

/// And on a revision it is the plan before this one.
#[test]
fn a_revision_is_drawn_and_not_the_plan_it_replaced() {
    for (name, second) in [
        ("plan-rewritten", writes("w2", "# Two")),
        ("plan-edited", edits("w2", "One", "Two")),
    ] {
        let said = plans(
            name,
            &[
                entered(),
                uses("a1", json!([writes("w1", "# One"), presents("t1", None)])),
                result("u1", "t1", &rejected("say two"), true, json!("Error")),
                uses("a2", json!([second, presents("t2", Some("# One"))])),
            ],
        );
        assert_eq!(
            said,
            [
                ("# One".into(), ToolState::Error, Some("say two".into())),
                ("# Two".into(), ToolState::Running, None),
            ],
            "{name}"
        );
    }
}

/// A write Claude was refused changed nothing, so the next plan presented is still the one before.
#[test]
fn a_write_that_failed_is_not_the_plan() {
    for (name, second) in [
        ("plan-write-failed", writes("w2", "# Two")),
        ("plan-edit-failed", edits("w2", "One", "Two")),
    ] {
        let said = plans(
            name,
            &[
                entered(),
                uses("a1", json!([writes("w1", "# One")])),
                result("u1", "w1", "File created", false, json!({})),
                uses("a2", json!([second])),
                result("u2", "w2", "File has not been read yet", true, json!("Error")),
                uses("a3", json!([presents("t1", Some("# One"))])),
            ],
        );
        assert_eq!(said, [("# One".into(), ToolState::Running, None)], "{name}");
    }
}

/// Asked to plan by its prompt rather than by a mode: the attachment can precede the call that
/// enters plan mode, and no call that presents ever carries a plan.
#[test]
fn a_plan_mode_claude_entered_itself_draws_each_plan() {
    let enters = json!({ "type": "tool_use", "id": "e1", "name": "EnterPlanMode", "input": {} });
    let said = plans(
        "plan-entered",
        &[
            entered(),
            uses("a0", json!([enters])),
            result(
                "u0",
                "e1",
                "Entered plan mode.",
                false,
                json!({ "message": "Entered plan mode." }),
            ),
            uses("a1", json!([writes("w1", "# One"), presents("t1", None)])),
            result("u1", "w1", "File created", false, json!({})),
            result("u2", "t1", "say two", true, json!("Error: say two")),
            uses("a2", json!([edits("w2", "One", "Two"), presents("t2", None)])),
            result("u3", "w2", "File updated", false, json!({})),
            result(
                "u4",
                "t2",
                "User has approved your plan.",
                false,
                json!({ "plan": "# Two", "filePath": FILE }),
            ),
        ],
    );
    assert_eq!(
        said,
        [
            ("# One".into(), ToolState::Error, Some("say two".into())),
            ("# Two".into(), ToolState::Done, None),
        ]
    );
}

/// The plan file can be edited at the desk while the dialog stands, so what was approved is what
/// the result says it was.
#[test]
fn an_approved_plan_is_the_one_the_result_names() {
    let said = plans(
        "plan-approved",
        &[
            uses("a1", json!([presents("t1", Some("# Draft"))])),
            result(
                "u1",
                "t1",
                "User has approved your plan.\n\n## Approved Plan:\n# Edited",
                false,
                json!({ "plan": "# Edited", "filePath": FILE }),
            ),
        ],
    );
    assert_eq!(said, [("# Edited".into(), ToolState::Done, None)]);
}

#[test]
fn a_rejection_carries_only_the_words_sent_back() {
    for (name, text, want) in [
        (
            "plan-words",
            rejected("use tabs\nand spaces"),
            Some("use tabs\nand spaces"),
        ),
        (
            "plan-hook",
            "Declined from Kampr".to_string(),
            Some("Declined from Kampr"),
        ),
        (
            "plan-esc",
            "The user doesn't want to proceed with this tool use. The tool use was rejected. STOP what \
             you are doing and wait for the user to tell you how to proceed."
                .to_string(),
            None,
        ),
    ] {
        let said = plans(
            name,
            &[
                uses("a1", json!([presents("t1", Some("# Plan"))])),
                result("u1", "t1", &text, true, json!("Error")),
            ],
        );
        assert_eq!(
            said,
            [("# Plan".into(), ToolState::Error, want.map(str::to_string))],
            "{name}"
        );
    }
}

/// A plan nobody can read anywhere is a card and no empty box under it.
#[test]
fn a_plan_that_was_never_written_is_only_a_card() {
    assert!(plans("plan-none", &[uses("a1", json!([presents("t1", None)]))]).is_empty());
}

/// The result still brings the plan where the call had none of it.
#[test]
fn an_approval_brings_a_plan_the_call_did_not_carry() {
    let said = plans(
        "plan-late",
        &[
            uses("a1", json!([presents("t1", None)])),
            result(
                "u1",
                "t1",
                "User has approved your plan.",
                false,
                json!({ "plan": "# Late" }),
            ),
        ],
    );
    assert_eq!(said, [("# Late".into(), ToolState::Done, None)]);
}
