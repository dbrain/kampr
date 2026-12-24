use super::*;
use crate::hooks::unserved;
use serde_json::{Value, json};

struct Case {
    source: &'static str,
    ask: Option<PaneAsk>,
    text: &'static str,
    keys: &'static [&'static str],
}

fn hook(event: Value) -> Option<PaneAsk> {
    let hooks = unserved();
    hooks.asking("01J/w1:p1", &event);
    of_pending(&hooks.question("01J/w1:p1")?, true)
}

fn tool(name: &str, input: Value) -> Option<PaneAsk> {
    hook(json!({ "tool_name": name, "tool_use_id": "t1", "tool_input": input }))
}

fn grant() -> Option<PaneAsk> {
    let hooks = unserved();
    hooks.granting(
        "01J/w1:p1",
        &json!({ "agent": "Claude", "cwd": "/srv", "host": "dev" }),
    );
    of_pending(&hooks.question("01J/w1:p1")?, true)
}

fn muffit(permission: Option<Value>, question: Option<Value>) -> Option<PaneAsk> {
    let permission = permission.map(|p| serde_json::from_value(p).unwrap());
    let question = question.map(|q| serde_json::from_value(q).unwrap());
    let ask = kampr_muffit::asks_of(permission.as_ref(), question.as_ref()).remove(0);
    of_pending(&pending(ask), true)
}

fn headless(tool: &str, input: Value) -> Option<PaneAsk> {
    let line = json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":tool,"input":input,"permission_suggestions":[{"type":"setMode"}]}});
    let Asked { ask, alone } = kampr_claude::asked_by(&line.to_string())?;
    of_pending(&pending(ask), alone)
}

fn fruit(multi: bool) -> Value {
    json!({ "question": "Which fruit?", "header": "Fruit", "multiSelect": multi,
            "options": [{ "label": "Apple" }, { "label": "Pear" }] })
}

/// What each source's question says on a notification, and what it can be pressed with there.
// The hooks fixture builds a herdr client, which wants a runtime.
#[tokio::test]
async fn every_source_says_what_it_asks_and_offers_only_what_can_be_answered_unseen() {
    let cases = [
        Case {
            source: "a hook's permission leads with the command, not the model's account of it",
            ask: tool(
                "Bash",
                json!({ "command": "rm -rf build", "description": "List files" }),
            ),
            text: "Bash: rm -rf build\nList files",
            keys: &["1", "3"],
        },
        Case {
            source: "a hook's permission the model said nothing of",
            ask: tool("Edit", json!({ "file_path": "/srv/a.rs", "new_string": "x" })),
            text: "Edit: /srv/a.rs",
            keys: &["1", "3"],
        },
        Case {
            source: "a tool with no input",
            ask: tool("mcp__db__reset", json!({})),
            text: "Allow mcp__db__reset?",
            keys: &["1", "3"],
        },
        Case {
            source: "a subagent's permission names it",
            ask: hook(
                json!({ "tool_name": "Bash", "tool_use_id": "t1", "agent_type": "Explore",
                              "tool_input": { "command": "ls" } }),
            ),
            text: "Bash · Explore subagent: ls",
            keys: &["1", "3"],
        },
        Case {
            source: "a hook's question",
            ask: tool("AskUserQuestion", json!({ "questions": [fruit(false)] })),
            text: "Fruit: Which fruit?",
            keys: &["1", "2", "3"],
        },
        Case {
            source: "a question of several answers",
            ask: tool("AskUserQuestion", json!({ "questions": [fruit(true)] })),
            text: "Fruit: Which fruit?",
            keys: &[],
        },
        Case {
            source: "a hook's plan",
            ask: tool("ExitPlanMode", json!({ "plan": "1. Split the router" })),
            text: "Approve Claude's plan?\n1. Split the router",
            keys: &[],
        },
        Case {
            source: "an agent asking for access is not let in unseen",
            ask: grant().map(|ask| PaneAsk {
                text: String::new(),
                ..ask
            }),
            text: "",
            keys: &[],
        },
        Case {
            source: "a headless Claude's permission",
            ask: headless("Bash", json!({ "command": "git push" })),
            text: "Bash: git push",
            keys: &["1", "3"],
        },
        Case {
            source: "a headless Claude's question",
            ask: headless("AskUserQuestion", json!({ "questions": [fruit(false)] })),
            text: "Fruit: Which fruit?",
            keys: &["1", "2", "3"],
        },
        Case {
            source: "a headless Claude's first question of two",
            ask: headless(
                "AskUserQuestion",
                json!({ "questions": [fruit(false), fruit(false)] }),
            ),
            text: "Fruit: Which fruit?",
            keys: &[],
        },
        Case {
            source: "a headless Claude's plan",
            ask: headless("ExitPlanMode", json!({ "plan": "1. Split" })),
            text: "approve this plan?\n1. Split",
            keys: &[],
        },
        Case {
            source: "muffit's permission",
            ask: muffit(
                Some(json!({ "id": 1, "tool": "bash", "action": "run `cargo test`" })),
                None,
            ),
            text: "bash: run `cargo test`",
            keys: &["1", "3"],
        },
        Case {
            source: "muffit's question",
            ask: muffit(
                None,
                Some(
                    json!({ "id": 3, "text": "Which approach?", "options": ["Refactor"], "free_text": true }),
                ),
            ),
            text: "Which approach?",
            keys: &["1", "2"],
        },
    ];
    for Case {
        source,
        ask,
        text,
        keys,
    } in cases
    {
        let ask = ask.unwrap_or_else(|| panic!("{source}: no question"));
        assert_eq!(ask.text, text, "{source}");
        assert_eq!(
            ask.options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>(),
            keys,
            "{source}"
        );
    }
}

#[tokio::test]
async fn a_question_too_long_to_say_whole_is_not_answered_unseen() {
    let long = "é".repeat(TEXT_BYTES);
    let ask = tool("Bash", json!({ "command": long })).unwrap();
    assert!(ask.text.ends_with('…') && ask.text.len() <= TEXT_BYTES + '…'.len_utf8());
    assert!(ask.options.is_empty());
}
