use crate::common::*;
use kampr_journal::carried::{Carried, Cut, MESSAGE_BYTES, batches, piece};
use kampr_journal::{Block, CodeRole, Role, Turn};
use serde_json::json;

fn turn(id: &str, block: Block) -> Turn {
    let mut turn = Turn::new(id, Role::Assistant, None);
    turn.blocks.push(block);
    turn
}

fn patch(text: &str) -> Turn {
    turn(
        "t",
        Block::Diff {
            path: Some("/x/l.json".into()),
            text: text.into(),
        },
    )
}

fn sent(turn: Turn) -> String {
    match Carried::from(turn).turn.blocks.remove(0) {
        Block::Diff { text, .. } | Block::Md { text, .. } | Block::Code { text, .. } => text,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_patch_within_bounds_goes_as_it_is() {
    for text in ["@@ -1 +1 @@\n-a\n+b\n", "@@ -1 +1 @@\n-a\n+b", ""] {
        assert_eq!(sent(patch(text)), text);
    }
}

#[test]
fn a_line_too_long_to_read_is_cut_and_keeps_both_sides_of_the_change() {
    let long = "é".repeat(250_000);
    let text = sent(patch(&format!("@@ -1 +1 @@\n-{long}\n+{long}\n")));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{}", text.len());
    for (line, sign) in lines[1..].iter().zip(['-', '+']) {
        assert!(
            line.starts_with(sign) && line.ends_with("… 498 KB more"),
            "{line}"
        );
    }
    assert!(text.len() < 8 * 1024, "{}", text.len());
}

#[test]
fn a_patch_of_too_many_lines_says_how_many_it_left_out() {
    let body: String = (0..10_000).map(|n| format!("+line {n}\n")).collect();
    let text = sent(patch(&format!("@@ -0,0 +1,10000 @@\n{body}")));
    let shown = text.lines().filter(|l| l.starts_with('+')).count();
    let said = format!("\\ {} more lines not shown", 10_000 - shown);
    assert_eq!(text.lines().last(), Some(said.as_str()));
    assert!(text.len() < 40 * 1024, "{}", text.len());
}

#[test]
fn enormous_words_are_cut_whoever_said_them() {
    let text = "w".repeat(3_000_000);
    let code = Block::Code {
        lang: None,
        text: text.clone(),
        role: Some(CodeRole::Plan),
    };
    for block in [Block::md(text), code] {
        let cut = sent(turn("t", block));
        assert!(
            cut.len() < 300 * 1024 && cut.ends_with(" KB more"),
            "{}",
            cut.len()
        );
    }
}

#[test]
fn revisions_too_many_for_one_message_are_sent_in_order_in_several() {
    let turns: Vec<Turn> = (0..20)
        .map(|n| turn(&n.to_string(), Block::md("w".repeat(200_000))))
        .collect();
    let messages = batches(turns.clone());
    assert!(messages.len() > 1);
    for message in &messages {
        assert!(serde_json::to_string(message).unwrap().len() < 2 * MESSAGE_BYTES);
    }
    assert_eq!(messages.concat(), turns);
    assert_eq!(batches(Vec::new()), [Vec::new()]);
}

#[test]
fn a_page_of_long_turns_is_shorter_and_the_rest_is_a_page_back() {
    let records: Vec<_> = (0..30)
        .map(|n| {
            json!({
                "type": "assistant", "uuid": format!("a{n}"), "timestamp": "2026-08-20T02:56:29.000Z",
                "message": { "role": "assistant", "content": [ { "type": "text", "text": "w".repeat(200_000) } ] }
            })
        })
        .collect();
    let mut scratch = scratch_claude_body("page-heavy", &lines(&records));
    scratch.turns();
    let mut before = None;
    let mut seen = Vec::new();
    loop {
        let page = scratch.journal.page_before(before.as_deref(), 40);
        assert!(serde_json::to_string(&page).unwrap().len() < 2 * MESSAGE_BYTES);
        seen.splice(0..0, page.turns.iter().map(|t| t.id.clone()));
        before = page.cursor;
        if !page.more {
            break;
        }
    }
    assert_eq!(seen, (0..30).map(|n| format!("a{n}")).collect::<Vec<_>>());
    assert_eq!(scratch.journal.turns().len(), 30);
}

fn pulled(turn: &Turn, block: usize) -> String {
    let mut text = String::new();
    let mut at = Some(0);
    while let Some(from) = at {
        let part = piece(turn, block, from).expect("the block is there");
        assert!(part.text.len() <= 128 * 1024);
        assert_eq!(from, text.len());
        text.push_str(&part.text);
        at = part.next;
    }
    text
}

#[test]
fn what_was_cut_is_named_with_what_it_was_and_comes_back_whole_in_parts() {
    let long = "é".repeat(250_000);
    let whole = format!("@@ -1 +1 @@\n-{long}\n+{long}\n");
    let mut turn = turn("t", Block::md("short"));
    turn.blocks.push(Block::Diff {
        path: None,
        text: whole.clone(),
    });
    turn.blocks.push(Block::md(long.clone()));
    let sent = Carried::from(turn.clone());
    let patch = Cut {
        block: 1,
        bytes: whole.len(),
        shown: None,
        added: Some(1),
        removed: Some(1),
    };
    let words = Cut {
        block: 2,
        bytes: long.len(),
        shown: Some(256 * 1024),
        added: None,
        removed: None,
    };
    assert_eq!(sent.cut, [patch, words]);
    assert_eq!(pulled(&turn, 1), whole);
    assert_eq!(pulled(&turn, 2), long);
}

#[test]
fn a_part_that_is_not_there_is_none() {
    let turn = turn("t", Block::md("é"));
    for (block, at) in [(1, 0), (0, 1), (0, 9)] {
        assert_eq!(piece(&turn, block, at), None, "{block} {at}");
    }
}
