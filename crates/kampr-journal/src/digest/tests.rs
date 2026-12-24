use super::*;
use crate::model::Block;

const NOON: i64 = 1_766_491_200;

fn at(minutes: i64) -> Option<String> {
    let stamp = OffsetDateTime::from_unix_timestamp(NOON + minutes * 60).unwrap();
    Some(stamp.format(&Rfc3339).unwrap())
}

fn turn(id: &str, role: Role, minutes: i64, blocks: Vec<Block>) -> Turn {
    Turn {
        blocks,
        ..Turn::new(id, role, at(minutes))
    }
}

fn md(text: &str) -> Block {
    Block::Md {
        text: text.into(),
        att: None,
    }
}

fn diff(path: &str, text: &str) -> Block {
    Block::Diff {
        path: Some(path.into()),
        text: text.into(),
    }
}

fn ask(minutes: i64, text: &str) -> Turn {
    turn(&format!("u{minutes}"), Role::User, minutes, vec![md(text)])
}

fn reply(minutes: i64, text: &str) -> Turn {
    turn(&format!("a{minutes}"), Role::Assistant, minutes, vec![md(text)])
}

fn since(minutes: i64) -> i64 {
    NOON + minutes * 60
}

#[test]
fn a_reply_is_told_by_the_sentence_that_says_what_it_came_to() {
    let long = format!(
        "The tide tables load again. {}",
        "And another thing was tidied up. ".repeat(12)
    );
    for (reply, wanted) in [
        (
            "Both fixes are in and the tests pass.\n\nWant me to push?",
            "Both fixes are in and the tests pass.",
        ),
        (
            "Done.\n\nThe tide tables now load offline.",
            "Done. The tide tables now load offline.",
        ),
        (
            "## Summary\n\nThe **parser** reads `tide.csv` from [the archive](https://example.com/a).",
            "The parser reads tide.csv from the archive.",
        ),
        (
            "Three things changed in this build:\n- The map draws once. It drew twice.\n- Labels wrap.",
            "Three things changed in this build: The map draws once; Labels wrap",
        ),
        (
            "It is twice as quick now. Before and after:\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nFor comparison, the old one took a minute.",
            "It is twice as quick now.",
        ),
        (
            "Version v1.2 is out, e.g. for the harbour build, and main.rs is smaller.",
            "Version v1.2 is out, e.g. for the harbour build, and main.rs is smaller.",
        ),
        (
            "```\nmake\n```\nThe build passes on both machines.",
            "The build passes on both machines.",
        ),
        (
            "**The tide tables load again.**\n\nPR: https://example.com/a/pull/7\n\nShall I merge it?",
            "The tide tables load again.",
        ),
        (
            "PR: https://example.com/a/pull/7\n\nThe harbour map draws once.",
            "The harbour map draws once.",
        ),
        (
            "**What changed**\n\nThe harbour map draws once.",
            "The harbour map draws once.",
        ),
        ("301", "301"),
    ] {
        assert_eq!(lead(reply).as_deref(), Some(wanted), "{reply}");
    }
    let told = lead(&long).unwrap();
    assert!(told.starts_with("The tide tables load again."), "{told}");
    assert!(told.chars().count() <= 260, "{told}");
    assert_eq!(lead("```\nonly code\n```"), None);
}

#[test]
fn a_window_counts_only_what_happened_after_it_opened() {
    let turns = [
        ask(0, "Fix the tide tables"),
        turn("t1", Role::Assistant, 1, vec![diff("/w/early.rs", "+a")]),
        turn(
            "t2",
            Role::Assistant,
            20,
            vec![
                diff("/w/tide.rs", "--- a\n+++ b\n+one\n+two\n-three"),
                diff("/w/tide.rs", "+four"),
                diff("/tmp/claude-1000/s/1/scratchpad/probe.py", "+x"),
            ],
        ),
        reply(
            25,
            "The tide tables are fixed. PR: https://github.com/a/b/pull/12.",
        ),
    ];
    let found = digest(&turns, since(10)).unwrap();
    assert_eq!(found.asked.as_deref(), Some("Fix the tide tables"));
    assert_eq!(found.did.as_deref(), Some("The tide tables are fixed."));
    assert_eq!(
        found.files,
        [Touched {
            path: "/w/tide.rs".into(),
            added: 3,
            removed: 1
        }]
    );
    assert_eq!(
        (found.changed, found.began, found.ended),
        (1, since(20), since(25))
    );
    assert_eq!(found.busy, 15 * 60);
    assert_eq!(
        found.links,
        [Link {
            url: "https://github.com/a/b/pull/12".into(),
            pr: true
        }]
    );
    assert!(found.answered && !found.interrupted);
    assert_eq!(digest(&turns, since(25)), None);
}

#[test]
fn time_nobody_was_waiting_on_it_is_not_time_it_worked() {
    let turns = [
        ask(0, "Fix the tide tables"),
        reply(5, "The tide tables are fixed now."),
        ask(100, "And the harbour map please"),
        reply(110, "The harbour map is fixed as well."),
    ];
    let found = digest(&turns, since(-1)).unwrap();
    assert_eq!((found.asks, found.busy), (2, 15 * 60));
}

#[test]
fn a_nod_is_told_by_what_it_agreed_to() {
    for (nod, asked) in [
        ("yes please", "Should the harbour map cache its tiles?"),
        (
            "ok, go ahead and do it",
            "Should the harbour map cache its tiles?",
        ),
        ("yes but skip the tests", "yes but skip the tests"),
    ] {
        let turns = [
            ask(0, "[Image #1] Should the harbour map cache its tiles?"),
            reply(1, "It could, and it would be quicker."),
            ask(2, nod),
            reply(3, "The harbour map now caches its tiles."),
        ];
        let found = digest(&turns, since(-1)).unwrap();
        assert_eq!(found.asked.as_deref(), Some(asked), "{nod}");
    }
}

#[test]
fn an_ask_nothing_answered_says_so() {
    let stopped = [
        ask(0, "Fix the tide tables"),
        reply(1, "Looking at the tide tables first."),
        turn("s", Role::User, 2, vec![md("[Request interrupted by user]")]),
    ];
    let found = digest(&stopped, since(-1)).unwrap();
    assert!(found.interrupted);
    assert_eq!(found.asks, 1);

    let waiting = [
        reply(1, "The tide tables are fixed now."),
        ask(2, "And the harbour map"),
    ];
    let found = digest(&waiting, since(-1)).unwrap();
    assert_eq!((found.answered, found.did), (false, None));
}
