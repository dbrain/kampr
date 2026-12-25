//! W8 — the conversation an agent pane opens on, and the prompt that answers a blocked one.
//!
//! The node here is scripted rather than real: every rule these tests hold down is a rule
//! `04-wire-protocol.md` states, and none of them is a rule herdr knows about.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use futures_util::{SinkExt, StreamExt};
use kampr_client::{Client, Event, Policy, Role, Session, Via};
use kampr_core::Backoff;
use kampr_tui::app::{App, Options, View};
use kampr_tui::convo::{Convo, More, Pressed};
use kampr_tui::image::Images;
use kampr_tui::mouse::Click;
use kampr_tui::theme::PHOSPHOR;
use press::Press as _;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

#[path = "conversation/answers.rs"]
mod answers;
#[path = "conversation/declared.rs"]
mod declared;
#[path = "conversation/drafts.rs"]
mod drafts;
#[path = "conversation/headless.rs"]
mod headless;
#[path = "conversation/hints.rs"]
mod hints;
#[path = "conversation/pictures.rs"]
mod pictures;
#[path = "conversation/popups.rs"]
mod popups;
#[path = "support/press.rs"]
mod press;
#[path = "conversation/programs.rs"]
mod programs;
#[path = "conversation/reading.rs"]
mod reading;
#[path = "conversation/workers.rs"]
mod workers;

const BEAT: Duration = Duration::from_secs(2);
/// Long enough for a frame the client wrote to reach the scripted node over a loopback socket,
/// and the window a "nothing was sent" assertion waits out.
const SETTLE: Duration = Duration::from_millis(250);

// ---- the frames a node sends -----------------------------------------------------------------

fn turn(id: &str, role: &str, at: Option<&str>, blocks: Value) -> Value {
    let mut turn = json!({ "id": id, "role": role, "blocks": blocks });
    if let Some(at) = at {
        turn["at"] = json!(at);
    }
    turn
}

fn md(text: &str) -> Value {
    json!([{ "b": "md", "text": text }])
}

fn page(pane: &str, fresh: bool, cursor: Option<&str>, more: bool, turns: Value) -> Event {
    Event::Convo(
        serde_json::from_value(json!({
            "pane": pane, "fresh": fresh, "cursor": cursor, "more": more, "turns": turns
        }))
        .expect("a convo page"),
    )
}

fn revision(pane: &str, turns: Value) -> Event {
    Event::ConvoTurn {
        pane: pane.to_string(),
        turns: serde_json::from_value(turns).expect("turns"),
        sub: None,
    }
}

fn desk(pane: &str, text: Option<&str>) -> Event {
    Event::ConvoComposer {
        pane: pane.to_string(),
        text: text.map(str::to_string),
        clear: Some("\u{3}".into()),
    }
}

fn facets(pane: &str, queued: Value) -> Event {
    Event::ConvoFacets {
        pane: pane.to_string(),
        facets: serde_json::from_value(json!({ "queued": queued })).expect("facets"),
    }
}

fn pending(pane: &str, question: Option<&str>, options: Value) -> Event {
    Event::Pending(
        serde_json::from_value(json!({
            "pane": pane, "question": question, "options": options, "source": "screen"
        }))
        .expect("a pending"),
    )
}

// ---- drawing ---------------------------------------------------------------------------------

const PANE: &str = "01JNODE/w1:p1";

fn drawn(convo: &mut Convo, width: u16, height: u16) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
    let area = buf.area;
    let mut images = Images::default();
    convo.render(&mut buf, area, PANE, &PHOSPHOR, &mut images, Role::Full);
    buf
}

fn rows(buf: &Buffer) -> Vec<String> {
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect()
}

fn screen(convo: &mut Convo, width: u16, height: u16) -> String {
    rows(&drawn(convo, width, height)).join("\n")
}

/// What a click on the row that says `needle` does.
fn press(convo: &mut Convo, needle: &str) -> Pressed {
    let mut buf = Buffer::empty(Rect::new(0, 0, 100, 40));
    let area = buf.area;
    let marks = convo.render(
        &mut buf,
        area,
        PANE,
        &PHOSPHOR,
        &mut Images::default(),
        Role::Full,
    );
    let y = row_of(&rows(&buf).join("\n"), needle) as u16;
    let x = rows(&buf)[y as usize]
        .find(needle)
        .map(|at| rows(&buf)[y as usize][..at].chars().count() as u16)
        .expect("the column");
    let (spot, _) = marks
        .spots
        .iter()
        .find(|(_, rect)| rect.contains((x, y).into()))
        .unwrap_or_else(|| panic!("{needle:?} opens nothing"));
    convo.press(PANE, spot)
}

fn row_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} is not on the screen:\n{text}"))
}

fn ink(buf: &Buffer, needle: &str) -> Color {
    let painted = rows(buf);
    let y = painted
        .iter()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} is not on the screen"));
    let x = painted[y].find(needle).expect("the column") as u16;
    buf[(x, y as u16)].fg
}

// ---- the merge ---------------------------------------------------------------------------

fn three_turns() -> Convo {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        Some("t_a"),
        false,
        json!([
            turn("t_a", "assistant", None, md("alpha")),
            turn("t_b", "assistant", None, md("bravo")),
            turn("t_c", "assistant", None, md("charlie")),
        ]),
    ));
    convo
}

#[test]
fn a_merging_page_puts_a_turn_it_does_not_hold_where_the_page_puts_it() {
    let mut convo = three_turns();
    // The page and the client share `t_b` and `t_c`; `t_x` sits between them and belongs there.
    // Prepending was the older rule and it puts the missing turn above `alpha`, at the top of a
    // view that is scrolled to the bottom, where it is never seen.
    convo.absorb(&page(
        PANE,
        false,
        Some("t_b"),
        true,
        json!([
            turn("t_b", "assistant", None, md("bravo")),
            turn("t_x", "assistant", None, md("xray")),
            turn("t_c", "assistant", None, md("charlie")),
        ]),
    ));

    let screen = screen(&mut convo, 60, 30);
    let (alpha, bravo, xray, charlie) = (
        row_of(&screen, "alpha"),
        row_of(&screen, "bravo"),
        row_of(&screen, "xray"),
        row_of(&screen, "charlie"),
    );
    assert!(
        alpha < bravo && bravo < xray && xray < charlie,
        "the page's own order is where the new turn goes:\n{screen}"
    );
}

#[test]
fn a_page_whose_new_turns_follow_the_last_shared_id_lands_them_there() {
    let mut convo = three_turns();
    convo.absorb(&page(
        PANE,
        false,
        Some("t_b"),
        true,
        json!([
            turn("t_b", "assistant", None, md("bravo")),
            turn("t_c", "assistant", None, md("charlie")),
            turn("t_y", "assistant", None, md("yankee")),
        ]),
    ));

    let screen = screen(&mut convo, 60, 30);
    assert!(
        row_of(&screen, "charlie") < row_of(&screen, "yankee"),
        "after the last id the two have in common, not above the first:\n{screen}"
    );
    assert!(row_of(&screen, "alpha") < row_of(&screen, "yankee"), "{screen}");
}

#[test]
fn a_page_that_shares_nothing_is_prepended_whole() {
    let mut convo = three_turns();
    // The one case where position really is a guess, and the only one the older rule was right
    // about: an older slice of the same transcript, which is what `convo.load` answers with.
    convo.absorb(&page(
        PANE,
        false,
        Some("t_q"),
        false,
        json!([turn("t_q", "assistant", None, md("quebec"))]),
    ));

    let screen = screen(&mut convo, 60, 30);
    assert!(
        row_of(&screen, "quebec") < row_of(&screen, "alpha"),
        "an older page goes above what is already held:\n{screen}"
    );
}

#[test]
fn a_fresh_page_drops_every_turn_held_for_the_pane_before_it_applies() {
    let mut convo = three_turns();
    convo.absorb(&page(
        PANE,
        true,
        Some("t_z"),
        false,
        json!([turn("t_z", "assistant", None, md("zulu"))]),
    ));

    let screen = screen(&mut convo, 60, 30);
    assert!(screen.contains("zulu"), "{screen}");
    for gone in ["alpha", "bravo", "charlie"] {
        assert!(
            !screen.contains(gone),
            "`fresh` replaces rather than merges, and {gone} is another transcript:\n{screen}"
        );
    }
}

#[test]
fn a_turn_with_no_blocks_is_withdrawn_rather_than_drawn_as_a_blank_card() {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "live",
            "assistant",
            None,
            md("the parser is a state machine")
        )]),
    ));
    assert!(convo.has(PANE));

    convo.absorb(&revision(
        PANE,
        json!([turn("live", "assistant", None, json!([]))]),
    ));

    let screen = screen(&mut convo, 60, 20);
    assert!(!screen.contains("state machine"), "{screen}");
    assert!(
        !screen.contains("agent"),
        "a withdrawn turn leaves no card behind, not even its header:\n{screen}"
    );
    assert!(!convo.has(PANE), "and the pane has nothing to show");
}

#[test]
fn a_tool_turn_revised_by_id_is_replaced_rather_than_appended() {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t_9",
            "assistant",
            None,
            json!([{ "b": "tool", "name": "Bash", "summary": "probe key grammar", "state": "running" }])
        )]),
    ));
    convo.absorb(&revision(
        PANE,
        json!([turn(
            "t_9",
            "assistant",
            None,
            json!([{ "b": "tool", "name": "Bash", "summary": "probe key grammar", "lines": 48, "state": "done" }])
        )]),
    ));

    let screen = screen(&mut convo, 70, 20);
    assert_eq!(
        screen.matches("Ran probe key grammar").count(),
        1,
        "a tool that renders twice is the whole reason this is a revision:\n{screen}"
    );
    assert!(!screen.contains("running"), "{screen}");
    assert!(screen.contains("48 lines"), "{screen}");
}

/// A card and its two `code` blocks. The command and the result are different things and the
/// client that could not tell them apart drew the result as a second command.
fn card(command: &str, output: Value, lines: Option<u32>) -> Value {
    let mut blocks = vec![
        json!({ "b": "tool", "name": "Bash", "summary": "probe key grammar", "state": "done" }),
        json!({ "b": "code", "lang": "bash", "text": command }),
    ];
    if let Some(lines) = lines {
        blocks[0]["lines"] = json!(lines);
    }
    blocks.push(output);
    json!(blocks)
}

fn one_turn(blocks: Value) -> Convo {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, blocks)]),
    ));
    convo
}

/// The `lines` on the card counts the *result*, and until the wire named the result there was no
/// way to tell which of the two blocks under it the number was about.
#[test]
fn a_result_is_headed_as_output_and_its_command_is_not() {
    let mut convo = one_turn(card(
        "herdr pane list",
        json!({ "b": "code", "text": "w3:p2\nw3:p3\nw3:p4", "role": "output" }),
        Some(3),
    ));

    press(&mut convo, "probe key grammar");
    let screen = screen(&mut convo, 60, 24);
    assert!(screen.contains("w3:p2"), "the result is drawn at all:\n{screen}");
    let head = screen
        .lines()
        .nth(row_of(&screen, "w3:p2") - 1)
        .expect("a rule above the result");
    assert!(
        head.trim_start().starts_with("output "),
        "the result opens under its own name:\n{screen}"
    );
    let command = screen
        .lines()
        .nth(row_of(&screen, "herdr pane list") - 1)
        .expect("a rule above the command");
    assert!(
        command.trim_start().starts_with("bash "),
        "and the command keeps the one it had:\n{screen}"
    );
    assert!(
        !screen.contains("showing the first"),
        "nothing was held back:\n{screen}"
    );
}

/// The node clips a result to the head of it and leaves the card counting all of it. A client
/// that says nothing here is claiming a `seq 400` printed four lines.
#[test]
fn a_result_the_node_cut_says_how_much_of_it_is_on_screen() {
    let mut convo = one_turn(card(
        "seq 400",
        json!({ "b": "code", "text": "row 0\nrow 1\nrow 2", "role": "output" }),
        Some(400),
    ));

    press(&mut convo, "probe key grammar");
    let screen = screen(&mut convo, 60, 24);
    assert!(screen.contains("showing the first 3 of 400 lines"), "{screen}");
}

/// A plan is what the agent said, so it is read as prose and its card says how it was answered.
#[test]
fn a_presented_plan_is_prose_under_a_card_that_says_how_it_was_answered() {
    for (state, says) in [
        ("running", "Plan · running"),
        ("done", "Plan · approved"),
        ("error", "Plan · changes asked for"),
    ] {
        let mut convo = one_turn(json!([
            { "b": "tool", "name": "ExitPlanMode", "state": state },
            { "b": "code", "lang": "markdown", "text": "# Split it\n\n1. Move the **router**", "role": "plan" },
        ]));
        let screen = screen(&mut convo, 60, 24);
        assert!(screen.contains(says), "{state}:\n{screen}");
        assert!(
            screen.contains("Split it") && !screen.contains("# Split"),
            "{state}:\n{screen}"
        );
        assert!(screen.contains("Move the router"), "{state}:\n{screen}");
        assert!(!screen.contains("markdown"), "{state}: drawn as code:\n{screen}");
    }
}

/// Additive, both ways. A block with no `role` is the shape every installed node still sends, and
/// a `role` this build has never heard of is one a later node may send — neither may cost the
/// reader the block.
#[test]
fn a_code_block_with_no_role_or_an_unknown_one_is_drawn_as_it_always_was() {
    for role in [None, Some("stderr")] {
        let mut block = json!({ "b": "code", "lang": "bash", "text": "echo hi" });
        if let Some(role) = role {
            block["role"] = json!(role);
        }
        let mut convo = one_turn(json!([block]));

        let screen = screen(&mut convo, 60, 24);
        assert!(screen.contains("echo hi"), "{role:?}:\n{screen}");
        let head = screen
            .lines()
            .nth(row_of(&screen, "echo hi") - 1)
            .expect("a rule above the block");
        assert!(
            head.trim_start().starts_with("bash "),
            "{role:?} is not a result:\n{screen}"
        );
    }
}

#[test]
fn a_resumed_session_keeps_the_nodes_order_however_its_stamps_read() {
    let mut convo = Convo::new();
    // The repo's own fixture has a final record stamped three weeks before the ones above it.
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn(
                "t_1",
                "assistant",
                Some("2026-08-20T13:00:00Z"),
                md("newest stamp")
            ),
            turn(
                "t_2",
                "assistant",
                Some("2026-08-01T09:00:00Z"),
                md("middle stamp")
            ),
            turn(
                "t_3",
                "assistant",
                Some("2026-07-15T08:00:00Z"),
                md("oldest stamp")
            ),
        ]),
    ));

    let screen = screen(&mut convo, 60, 30);
    assert!(
        row_of(&screen, "newest stamp") < row_of(&screen, "middle stamp")
            && row_of(&screen, "middle stamp") < row_of(&screen, "oldest stamp"),
        "sorting on `at` shuffles a resumed session:\n{screen}"
    );
}

// ---- the blocks --------------------------------------------------------------------------

#[test]
fn a_markdown_table_arrives_as_a_table() {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t_1",
            "assistant",
            None,
            md("| Key | Sends |\n| --- | --- |\n| ctrl+b | prefix |\n")
        )]),
    ));

    let screen = screen(&mut convo, 60, 20);
    // The node passes markdown through verbatim precisely so that this is still possible here.
    assert!(screen.contains('┼'), "a table has a frame:\n{screen}");
    assert!(screen.contains("│ Key"), "{screen}");
    assert!(screen.contains("│ ctrl+b"), "{screen}");
    assert!(
        !screen.contains("| Key |"),
        "the pipes are the source, not the rendering:\n{screen}"
    );
}

#[test]
fn a_diff_with_no_unified_headers_is_still_a_diff() {
    let mut convo = Convo::new();
    // `agy` sends the unified diff its edit tool puts in the tool result: hunk headers and all,
    // but no `---`/`+++`. The `+`/`-` prefixes are the only classifier there is.
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t_1",
            "assistant",
            None,
            json!([{ "b": "diff", "path": "src/lib.rs",
                     "text": "@@ -1,3 +1,4 @@\n context\n-gone\n+added\n+more\n" }])
        )]),
    ));

    let buf = drawn(&mut convo, 60, 20);
    let screen = rows(&buf).join("\n");
    assert!(screen.contains("+2 −1"), "counted off the prefixes:\n{screen}");
    assert!(screen.contains("@@ -1,3 +1,4 @@"), "{screen}");
    assert_eq!(ink(&buf, "+ added"), PHOSPHOR.done, "an addition reads as one");
    assert_eq!(ink(&buf, "- gone"), PHOSPHOR.blocked, "and a removal as one");

    let light = kampr_tui::theme::theme("warm-light").expect("a theme");
    let mut buf = Buffer::empty(buf.area);
    let area = buf.area;
    convo.render(&mut buf, area, PANE, &light, &mut Images::default(), Role::Full);
    assert_eq!(ink(&buf, "+ added"), light.done, "a new theme lays it out again");
}

#[test]
fn a_live_turn_is_marked_rather_than_drawn_as_a_recorded_one() {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn("t_1", "assistant", Some("2026-08-20T13:00:00Z"), md("recorded")),
            turn(
                "live",
                "assistant",
                None,
                md("the parser is a state machine over")
            ),
        ]),
    ));

    let screen = screen(&mut convo, 60, 20);
    assert!(
        screen.contains("still writing"),
        "the wording may still change:\n{screen}"
    );
    assert_eq!(
        screen.matches("still writing").count(),
        1,
        "and only the live turn wears it:\n{screen}"
    );
}

// ---- the compaction summary ----------------------------------------------------------------

const SUMMARY: &str = "This session is being continued from a previous conversation that ran out \
                       of context.\nThe width inference was the subject.\nThe rect is not the PTY.";

fn summary_turn(id: &str) -> Value {
    let mut turn = turn(id, "user", None, md(SUMMARY));
    turn["kind"] = json!("compact");
    turn
}

fn compacted() -> Convo {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn("t_1", "user", None, md("carry on where you left off")),
            summary_turn("t_2"),
            turn("t_3", "assistant", None, md("Picking it back up.")),
        ]),
    ));
    convo
}

// The harness files its own summary under a **user** record (#259), so the transcript said the
// operator wrote three paragraphs they never typed. It is still theirs to read — it is drawn shut,
// under its own name, and it opens.
#[test]
fn a_compaction_summary_is_drawn_shut_and_under_its_own_name_rather_than_the_operators() {
    let mut convo = compacted();
    let screen = screen(&mut convo, 60, 24);

    assert!(screen.contains("compacted"), "the summary is named:\n{screen}");
    assert!(
        !screen.contains("ran out of context"),
        "and it is shut, not spelled out:\n{screen}"
    );
    assert_eq!(
        screen.matches("  you").count(),
        1,
        "the one thing the operator actually typed is the only turn in their voice:\n{screen}"
    );
    assert!(
        screen.contains("carry on where you left off") && screen.contains("Picking it back up."),
        "and the turns either side of it are untouched:\n{screen}"
    );
}

#[test]
fn a_summary_opens_where_it_is_pressed_and_shuts_again() {
    let mut convo = compacted();
    press(&mut convo, "compacted");
    let opened = screen(&mut convo, 60, 24);
    assert!(opened.contains("ran out of context"), "{opened}");
    press(&mut convo, "compacted");
    let shut = screen(&mut convo, 60, 24);
    assert!(!shut.contains("ran out of context"), "{shut}");
}

// ---- paging ------------------------------------------------------------------------------

#[test]
fn a_cursor_that_is_absent_is_not_the_same_as_more_being_false() {
    let asked = |cursor: Option<&str>, more: bool| {
        let mut convo = Convo::new();
        convo.absorb(&page(
            PANE,
            true,
            cursor,
            more,
            json!([turn("t_1", "assistant", None, md("only turn"))]),
        ));
        let before = convo.load_more(PANE);
        (before, screen(&mut convo, 60, 12))
    };

    let (before, screen) = asked(Some("t_1"), true);
    assert_eq!(before, Some(More::Pane("t_1".into())));
    assert!(screen.contains("pgup for earlier turns"), "{screen}");

    // `more` says there is history and no cursor names it: there is nothing this client can ask
    // for, and it must not offer a `convo.load` it cannot send.
    let (before, screen) = asked(None, true);
    assert_eq!(before, None);
    assert!(screen.contains("not pageable"), "{screen}");

    let (before, screen) = asked(Some("t_1"), false);
    assert_eq!(before, None);
    assert!(screen.contains("the start of this transcript"), "{screen}");
}

#[test]
fn paging_past_the_top_of_what_is_held_hands_the_key_back_for_a_convo_load() {
    let mut convo = Convo::new();
    let turns: Vec<Value> = (0..12)
        .map(|n| turn(&format!("t_{n}"), "assistant", None, md(&format!("line {n}"))))
        .collect();
    convo.absorb(&page(PANE, true, Some("t_0"), true, json!(turns)));
    let _ = screen(&mut convo, 60, 8);

    let pgup = KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE);
    let mut handed_back = false;
    for _ in 0..20 {
        if !convo.key(PANE, pgup) {
            handed_back = true;
            break;
        }
    }
    assert!(
        handed_back,
        "the top of what is held is where the node takes over"
    );
    assert_eq!(
        convo.load_more(PANE),
        Some(More::Pane("t_0".into())),
        "and the cursor is what it is asked with"
    );
    assert!(!convo.key("01JNODE/w1:p9", pgup), "a pane with nothing held");
}

/// What a reader scrolled back to is what stays put: text arriving below must not slide it.
#[test]
fn a_transcript_scrolled_back_does_not_move_when_the_agent_says_more() {
    let turns = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|n| turn(&format!("t_{n}"), "user", None, md(&format!("line {n}"))))
            .collect()
    };
    for (rows, up) in [(8, 9), (8, usize::MAX)] {
        let mut convo = Convo::new();
        convo.absorb(&page(PANE, true, Some("t_0"), false, json!(turns(20))));
        let _ = screen(&mut convo, 60, rows);
        convo.wheel(PANE, true, up);
        let before = screen(&mut convo, 60, rows);
        convo.absorb(&revision(PANE, json!(turns(23))));
        assert_eq!(screen(&mut convo, 60, rows), before, "{up} back");

        convo.wheel(PANE, false, usize::MAX);
        let _ = screen(&mut convo, 60, rows);
        convo.absorb(&revision(PANE, json!(turns(24))));
        assert!(
            screen(&mut convo, 60, rows).contains("line 23"),
            "at the end it follows"
        );
    }
}

#[test]
fn the_wheel_at_the_top_of_what_is_held_asks_for_the_page_before_it_once() {
    let mut convo = Convo::new();
    let line = |n: usize| turn(&format!("t_{n}"), "assistant", None, md(&format!("line {n}")));
    convo.absorb(&page(
        PANE,
        true,
        Some("t_5"),
        true,
        json!((5..25).map(line).collect::<Vec<_>>()),
    ));
    let _ = screen(&mut convo, 60, 8);
    convo.wheel(PANE, true, 3);
    assert_eq!(
        convo.wheel_past(PANE),
        None,
        "short of the top there is more held"
    );
    convo.wheel(PANE, true, usize::MAX);
    assert_eq!(convo.wheel_past(PANE), Some(More::Pane("t_5".into())));
    assert_eq!(
        convo.wheel_past(PANE),
        None,
        "asked once, however many notches follow"
    );
    convo.absorb(&page(
        PANE,
        false,
        Some("t_2"),
        true,
        json!((2..5).map(line).collect::<Vec<_>>()),
    ));
    let _ = screen(&mut convo, 60, 8);
    convo.wheel(PANE, true, usize::MAX);
    assert_eq!(convo.wheel_past(PANE), Some(More::Pane("t_2".into())));
}

#[test]
fn a_transcript_scrolled_back_keeps_its_place_when_earlier_turns_land_above_it() {
    let line = |n: usize| turn(&format!("t_{n}"), "user", None, md(&format!("line {n}")));
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        Some("t_5"),
        true,
        json!((5..25).map(line).collect::<Vec<_>>()),
    ));
    let _ = screen(&mut convo, 60, 8);
    convo.wheel(PANE, true, 12);
    let before = screen(&mut convo, 60, 8);
    convo.absorb(&page(
        PANE,
        false,
        Some("t_0"),
        false,
        json!((0..5).map(line).collect::<Vec<_>>()),
    ));
    assert_eq!(screen(&mut convo, 60, 8), before);
}

#[test]
fn an_attachment_whose_bytes_are_not_here_shows_the_marker_the_wire_already_carries() {
    let mut convo = Convo::new();
    // The `text` beside an `att` is what a client that has never heard of the field renders, so
    // it is what goes on the screen until the bytes land — and a `404` is expected rather than
    // an error state, because an id names a record in a transcript.
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t_1",
            "assistant",
            None,
            json!([{ "b": "md", "text": "[image · png]",
                     "att": { "id": "att_1", "kind": "image", "mime": "image/png", "bytes": 52831 } }])
        )]),
    ));

    let screen = screen(&mut convo, 60, 14);
    assert!(screen.contains("[image · png]"), "{screen}");
}

// ---- the prompt --------------------------------------------------------------------------

#[test]
fn only_a_key_the_prompt_offered_is_ever_answered() {
    let mut convo = Convo::new();
    convo.absorb(&pending(
        PANE,
        Some("Do you want to make this edit?"),
        json!([{ "key": "1", "label": "Yes" }, { "key": "2", "label": "Yes, and don't ask again" }]),
    ));

    assert_eq!(convo.answer(PANE, '1').as_deref(), Some("1"));
    assert_eq!(convo.answer(PANE, '2').as_deref(), Some("2"));
    assert_eq!(convo.answer(PANE, '3'), None, "3 was not offered");
    // The node decides whether a submit key follows, per harness: claude takes the bare digit,
    // codex needs an Enter (#43). A client that synthesises one is answering for the node.
    assert_eq!(convo.answer(PANE, '\r'), None, "an Enter is never synthesised");
    assert_eq!(convo.answer(PANE, '\n'), None);
    assert_eq!(
        convo.answer("01JNODE/w1:p9", '1'),
        None,
        "and not for another pane"
    );
}

#[test]
fn a_null_question_takes_the_strip_down() {
    let mut convo = Convo::new();
    convo.absorb(&pending(
        PANE,
        Some("Do you want to make this edit?"),
        json!([{ "key": "1", "label": "Yes" }]),
    ));
    let up = screen(&mut convo, 60, 12);
    assert!(up.contains("Do you want to make this edit?"), "{up}");
    assert!(up.contains(" 1 ") && up.contains("Yes"), "{up}");

    // There is no resolved event: the same message with a null question is the clearing.
    convo.absorb(&pending(PANE, None, json!([])));

    let down = screen(&mut convo, 60, 12);
    assert!(!down.contains("Do you want to make this edit?"), "{down}");
    assert!(convo.pending(PANE).is_none());
    assert_eq!(convo.answer(PANE, '1'), None);
}

// ---- the scripted node ---------------------------------------------------------------------

struct Conn {
    to_client: mpsc::UnboundedSender<Message>,
    from_client: mpsc::UnboundedReceiver<Value>,
}

impl Conn {
    fn send(&self, frame: Value) {
        self.to_client
            .send(Message::text(frame.to_string()))
            .expect("the scripted node still has a client");
    }

    fn greet(&self, panes: Value) {
        self.greet_as(panes, "full");
    }

    fn greet_as(&self, panes: Value, role: &str) {
        self.greet_with(panes, role, true);
    }

    fn greet_with(&self, panes: Value, role: &str, convo_find: bool) {
        self.send(json!({
            "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "comingclean",
            "build": "0.1.29", "role": role,
            "caps": { "push": false, "scrollback": true, "conversation": true, "manage": true,
                      "convo.find": convo_find }
        }));
        self.send(json!({
            "t": "herd",
            "nodes": [{ "id": "01JNODE", "name": "comingclean", "kind": "local", "online": true }],
            "panes": panes
        }));
        self.send(json!({ "t": "prefs", "panes": {} }));
    }

    /// The node closing the socket, which is one of the two ways a connection ends and the one a
    /// test can drive.
    fn close(&self) {
        self.to_client
            .send(Message::Close(None))
            .expect("the scripted node still has a client");
    }

    /// Everything the client wrote in the window a loopback socket needs, so "nothing was sent"
    /// is an assertion about frames rather than about timing.
    async fn heard(&mut self) -> Vec<Value> {
        let mut frames = Vec::new();
        let deadline = tokio::time::Instant::now() + SETTLE;
        while let Ok(Some(frame)) = tokio::time::timeout_at(deadline, self.from_client.recv()).await {
            frames.push(frame);
        }
        frames
    }

    async fn sent(&mut self, t: &str) -> Value {
        for _ in 0..64 {
            let frame = tokio::time::timeout(BEAT, self.from_client.recv())
                .await
                .unwrap_or_else(|_| panic!("the client never sent a {t}"))
                .expect("the client hung up");
            if frame.get("t").and_then(Value::as_str) == Some(t) {
                return frame;
            }
        }
        panic!("the client never sent a {t}");
    }
}

struct Fake {
    origin: String,
    conns: mpsc::UnboundedReceiver<Conn>,
}

impl Fake {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let origin = format!("http://{}", listener.local_addr().expect("an address"));
        let (conns, incoming) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let conns = conns.clone();
                tokio::spawn(async move {
                    let accepted = tokio_tungstenite::accept_hdr_async(
                        stream,
                        #[allow(clippy::result_large_err)]
                        |request: &Request, mut response: Response| {
                            if let Some(protocol) = request.headers().get("sec-websocket-protocol") {
                                response
                                    .headers_mut()
                                    .insert("sec-websocket-protocol", protocol.clone());
                            }
                            Ok(response)
                        },
                    )
                    .await;
                    let Ok(socket) = accepted else { return };
                    let (mut sink, mut source) = socket.split();
                    let (to_client, mut outbox) = mpsc::unbounded_channel::<Message>();
                    let (inbox, from_client) = mpsc::unbounded_channel::<Value>();
                    if conns
                        .send(Conn {
                            to_client,
                            from_client,
                        })
                        .is_err()
                    {
                        return;
                    }
                    tokio::spawn(async move {
                        while let Some(message) = outbox.recv().await {
                            if sink.send(message).await.is_err() {
                                return;
                            }
                        }
                    });
                    while let Some(Ok(message)) = source.next().await {
                        if let Ok(text) = message.into_text()
                            && let Ok(frame) = serde_json::from_str::<Value>(&text)
                            && inbox.send(frame).is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        Self {
            origin,
            conns: incoming,
        }
    }

    async fn accept(&mut self) -> Conn {
        tokio::time::timeout(BEAT, self.conns.recv())
            .await
            .expect("no client dialled")
            .expect("the listener died")
    }

    fn client(&self) -> Client {
        Client::with_policy(
            Session {
                origin: self.origin.clone(),
                token: "scripted-token".into(),
                gate: None,
                via: Via::Profile {
                    name: "scripted".into(),
                },
            },
            Policy {
                backoff: Backoff {
                    initial: Duration::from_millis(10),
                    max: Duration::from_millis(50),
                },
                connect_timeout: Duration::from_secs(2),
                manage_timeout: Duration::from_millis(500),
                event_capacity: 256,
            },
        )
    }
}

/// Drains the event stream through the shipped router until `want` has been seen.
async fn pump(
    app: &mut App,
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    want: impl Fn(&Event) -> bool,
) {
    for _ in 0..64 {
        let event = tokio::time::timeout(BEAT, events.recv())
            .await
            .expect("no event arrived")
            .expect("the event stream ended");
        let done = want(&event);
        app.absorb(&event);
        if done {
            return;
        }
    }
    panic!("the event never arrived");
}

async fn until<T>(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    want: impl Fn(Event) -> Option<T>,
) -> T {
    for _ in 0..64 {
        let event = tokio::time::timeout(BEAT, events.recv())
            .await
            .expect("no event arrived")
            .expect("the event stream ended");
        if let Some(found) = want(event) {
            return found;
        }
    }
    panic!("the event never arrived");
}

/// `converses` is the adapter half and `has_conversation` the transcript half. A node serving the
/// claude and codex adapters answers the first for any agent pane, including one whose transcript
/// has not been written yet.
fn entry(id: &str, agent: Option<&str>, status: &str, conversation: bool) -> Value {
    json!({
        "id": id, "node_id": "01JNODE",
        "workspace_id": "01JNODE/w1", "tab_id": "01JNODE/w1:t1",
        "workspace": "herdr", "tab": "1", "cwd": "/home/dbrain/dev/kampr",
        "agent": agent, "agent_status": status, "rows": 4, "cols": 12,
        "has_conversation": conversation, "converses": agent.is_some() || conversation
    })
}

fn down(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn painted(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    let buffer = terminal.backend().buffer().clone();
    rows(&buffer).join("\n")
}

fn app(client: &Arc<Client>) -> App {
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.list(kampr_tui::sidebar::Listing::Machines);
    app.refocus();
    app
}

/// **The conversation is a view the operator asks for, not one a pane opens on.** `prefix shift+v`
/// is the whole of it, and every test below that is about the transcript rather than about which
/// view a fresh client picks says so for itself.
fn showing_conversation(client: &Arc<Client>) -> App {
    let mut app = app(client);
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app
}

/// **Every pane opens on its terminal, transcript or no transcript.** This used to open an agent
/// pane on its conversation, which is right for a phone — the terminal is unusable at that size —
/// and wrong for somebody who typed `kampr` into a shell and expected herdr's shape back. The
/// conversation is one keystroke away and the choice sticks per pane, which is where it belongs.
#[tokio::test]
async fn a_pane_opens_on_its_terminal_and_the_conversation_is_one_keystroke_away() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, md("six, and they are"))]),
    ));

    // A transcript has landed and the pane is still showing its terminal.
    let opened = painted(&mut app, 110, 24);
    assert!(
        opened.contains("waiting for the first frame"),
        "an agent pane opens on its terminal like every other pane:\n{opened}"
    );
    assert!(!opened.contains("six, and they are"), "{opened}");

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    let asked = painted(&mut app, 110, 24);
    assert!(
        asked.contains("six, and they are"),
        "and `prefix shift+v` is the whole of getting there:\n{asked}"
    );

    // The choice follows the operator between machines rather than being re-guessed per client.
    let prefs = conn.sent("prefs").await;
    assert_eq!(prefs["pane"], json!(PANE));
    assert_eq!(prefs["prefs"]["view"], json!("conversation"));
}

#[tokio::test]
async fn alt_v_and_the_strips_switch_swap_the_view_both_ways() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    for by_key in [true, false] {
        for (from, to) in [("conversation", View::Conversation), ("terminal", View::Terminal)] {
            let screen = painted(&mut app, 110, 24);
            let strip = screen.lines().next().unwrap_or_default();
            assert!(strip.contains(from), "the strip offers the other view:\n{screen}");
            match by_key {
                true => app.press(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT)),
                false => {
                    let rect = app.layout.swap.expect("the switch");
                    let role = client.state().role;
                    let click = app.mouse.hit(down(rect.x + 1, rect.y), &app.layout, role);
                    app.clicked(click);
                }
            }
            assert_eq!(app.view(PANE), to, "by key: {by_key}");
            assert_eq!(conn.sent("prefs").await["prefs"]["view"], json!(from));
        }
    }
}

/// With nothing to read there, the swap left the terminal on screen and gave its keys to a reply
/// box nobody could see.
#[tokio::test]
async fn a_shell_keeps_its_terminal_its_alt_v_and_its_keys() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, None, "unknown", false)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    painted(&mut app, 110, 24);
    assert!(app.layout.swap.is_none());

    app.press(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT));
    assert_eq!(conn.sent("input").await["text"], json!("\u{1b}v"));

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    assert_eq!(app.view(PANE), View::Terminal);
    assert!(painted(&mut app, 110, 24).contains("no conversation here"));
    app.press(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(conn.sent("input").await["text"], json!("x"));
}

#[tokio::test]
async fn an_agent_that_exits_back_to_its_shell_gives_the_keys_back_to_the_terminal() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "idle", false)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    assert_eq!(app.view(PANE), View::Conversation);
    conn.greet(json!([entry(PANE, None, "unknown", false)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    assert_eq!(app.view(PANE), View::Terminal);
    app.press(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(conn.sent("input").await["text"], json!("x"));
}

#[tokio::test]
async fn a_shell_pane_has_no_conversation_to_open_on() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, None, "unknown", false)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);

    assert!(!app.convo.has(PANE));
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("waiting for the first frame"), "{screen}");
}

#[tokio::test]
async fn a_blocked_agent_is_one_keystroke_from_its_question_and_its_answer() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);

    conn.send(json!({
        "t": "pending", "pane": PANE, "question": "Do you want to make this edit?",
        "options": [{ "key": "1", "label": "Yes" }, { "key": "2", "label": "Yes, and don't ask again" }],
        "source": "screen"
    }));
    let arrived = until(&mut events, |e| match e {
        Event::Pending(p) => Some(Event::Pending(p)),
        _ => None,
    })
    .await;
    app.convo.absorb(&arrived);

    // Answering a blocked agent on another host from the sidebar is the one thing this client can
    // do that a herdr at the desk cannot, so the question is read without opening anything.
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains('⚑'), "the triage list flags it:\n{screen}");
    assert!(
        screen.contains("Do you want to make this"),
        "and the sidebar carries the question itself:\n{screen}"
    );
    assert!(screen.contains(" 1 ") && screen.contains("Yes"), "{screen}");

    app.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));

    let answer = conn.sent("answer").await;
    assert_eq!(answer["pane"], json!(PANE));
    assert_eq!(answer["key"], json!("1"));
}

// ---- what the shell and the transcript must not share ----------------------------------------

fn grid_reset(pane: &str) -> Value {
    json!({
        "t": "grid.reset", "pane": pane, "cols": 12, "rows": 4,
        "rows_data": [{ "s": 0, "row": 0, "runs": [{ "s": 0, "x": "hello" }] }],
        "cursor": { "col": 0, "row": 0, "visible": true }, "links": []
    })
}

#[tokio::test]
async fn a_key_the_conversation_consumed_reaches_neither_the_pty_nor_the_ring() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    conn.send(grid_reset(PANE));
    until(&mut events, |e| matches!(e, Event::Grid { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!(
            (0..40)
                .map(|n| turn(&format!("t_{n}"), "assistant", None, md(&format!("line {n}"))))
                .collect::<Vec<_>>()
        ),
    ));
    let opened = painted(&mut app, 110, 24);
    assert!(opened.contains("line 39"), "on its conversation:\n{opened}");
    let _ = conn.heard().await;

    // The transcript scrolls; the pane's own ring is a different surface and must not move with
    // it, and the agent's PTY must never see the key at all.
    app.press(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    let after = painted(&mut app, 110, 24);
    assert!(!after.contains("back"), "the pane's ring did not move:\n{after}");
    let frames = conn.heard().await;
    assert!(
        !frames.iter().any(|f| f["t"] == json!("input")),
        "an arrow key the conversation took is not typed into the agent: {frames:?}"
    );
}

#[tokio::test]
async fn a_question_does_not_survive_the_socket_that_carried_it() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let mut app = app(&client);
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    // After the greet: there is no pane to switch the view of before one has been named.
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    conn.send(json!({
        "t": "pending", "pane": PANE, "question": "Do you want to make this edit?",
        "options": [{ "key": "1", "label": "Yes" }], "source": "screen"
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Pending(_))).await;
    let asked = painted(&mut app, 110, 24);
    assert!(asked.contains("Do you want to make this"), "{asked}");

    conn.close();
    pump(&mut app, &mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    assert!(
        app.convo.pending(PANE).is_none(),
        "nothing carried across a dropped socket is trustworthy, and a question least of all"
    );

    // `pending` is published on a blocked-state **edge**, so the node's first attempt at a pane
    // that is still blocked carries nothing at all. A client that kept the old question would
    // answer a key into a pane with nothing matching to answer it.
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    let _ = conn.heard().await;

    let again = painted(&mut app, 110, 24);
    assert!(!again.contains("Do you want to make this"), "{again}");
    app.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    let frames = conn.heard().await;
    assert!(
        !frames.iter().any(|f| f["t"] == json!("answer")),
        "a key is answered only against a question this connection offered: {frames:?}"
    );
}

// ---- attachments, and the pixels that outlive a view -----------------------------------------

/// A node that serves one attachment, so an image can actually land and be drawn.
async fn serving(body: Vec<u8>, mime: &'static str) -> Session {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let origin = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte).await {
                        Ok(1) => head.push(byte[0]),
                        _ => return,
                    }
                }
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                out.extend_from_slice(&body);
                let _ = stream.write_all(&out).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Session {
        origin,
        token: "scripted-token".into(),
        gate: None,
        via: Via::Profile {
            name: "scripted".into(),
        },
    }
}

fn png_bytes() -> Vec<u8> {
    let bitmap = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        24,
        24,
        image::Rgba([12, 200, 90, 255]),
    ));
    let mut out = std::io::Cursor::new(Vec::new());
    bitmap.write_to(&mut out, image::ImageFormat::Png).expect("a png");
    out.into_inner()
}

fn kitty(session: &Session) -> Images {
    Images::with(
        session,
        Some("kitty(0.48.2)"),
        kampr_tui::image::Caps {
            kitty_graphics: true,
            sixel: false,
        },
        Some((8, 16)),
    )
}

fn shot(id: &str) -> Value {
    json!([{ "b": "md", "text": "[image · png]",
             "att": { "id": id, "kind": "image", "mime": "image/png", "name": "shot.png" } }])
}

/// Draw until the fetch has landed and the picture is actually on the terminal.
async fn until_drawn(app: &mut App) {
    for _ in 0..200 {
        painted(app, 110, 30);
        if app.images.drawn() > 0 {
            return;
        }
        app.images.collect();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the picture never reached the terminal");
}

const OTHER: &str = "01JNODE/w1:p2";

#[tokio::test]
async fn an_image_does_not_outlive_the_view_that_drew_it() {
    let session = serving(png_bytes(), "image/png").await;
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([
        entry(PANE, Some("claude"), "working", true),
        entry(OTHER, Some("codex"), "idle", true)
    ]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), kitty(&session));
    app.refocus();
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, shot("att_1"))]),
    ));
    until_drawn(&mut app).await;

    // A drawn image is **not in the buffer** — its cells are `Skip`, so ratatui's diff cannot
    // repaint them and the pixels stay on the terminal until something takes them down.
    app.clicked(Click::Focus(OTHER.to_string()));
    assert_eq!(app.images.drawn(), 0, "the escape is taken back");
    assert!(app.wiping(), "and the terminal is wiped before the next frame");
}

#[tokio::test]
async fn swapping_a_pane_to_its_terminal_takes_its_pictures_with_it() {
    let session = serving(png_bytes(), "image/png").await;
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), kitty(&session));
    app.refocus();
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, shot("att_1"))]),
    ));
    until_drawn(&mut app).await;

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    assert_eq!(
        app.images.drawn(),
        0,
        "the conversation is gone and so is its picture"
    );
    assert!(app.wiping());
}

#[tokio::test]
async fn an_attachment_this_terminal_will_not_draw_says_how_big_it_is_and_offers_to_save_it() {
    let saved = std::env::temp_dir().join(format!("kampr-tui-save-{}", std::process::id()));
    std::fs::create_dir_all(&saved).expect("a directory to save into");
    // The one process-wide knob `App::save` reads. Nothing else in this binary looks at it.
    unsafe { std::env::set_var("XDG_DOWNLOAD_DIR", &saved) };

    let session = serving(b"%PDF-1.7\n".to_vec(), "application/octet-stream").await;
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), kitty(&session));
    app.refocus();
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t_1",
            "assistant",
            None,
            json!([{ "b": "md", "text": "[report]",
                 "att": { "id": "att_9", "kind": "file", "mime": "application/pdf",
                          "name": "report.pdf" } }])
        )]),
    ));

    let mut screen = String::new();
    for _ in 0..200 {
        screen = painted(&mut app, 110, 30);
        if screen.contains("click to save") {
            break;
        }
        app.images.collect();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // `kind` is an open string: a client that does not recognise one treats it as a file rather
    // than dropping the block, and the download is the affordance it gets instead of a picture.
    assert!(screen.contains("click to save"), "{screen}");
    assert!(screen.contains("9 B"), "and how much there is of it:\n{screen}");

    let (pane, id, rect) = app.layout.attachments[0].clone();
    assert_eq!((pane.as_str(), id.as_str()), (PANE, "att_9"));
    let click = app
        .mouse
        .hit(down(rect.x + 2, rect.y), &app.layout, kampr_client::Role::Full);
    app.clicked(click);
    let after = painted(&mut app, 110, 30);
    assert!(after.contains("saved"), "{after}");
    assert_eq!(
        std::fs::read(saved.join("report.pdf")).expect("the bytes went to disk"),
        b"%PDF-1.7\n"
    );
    let _ = std::fs::remove_dir_all(&saved);
}

#[tokio::test]
async fn a_path_in_a_tool_call_is_offered_to_a_writer_and_never_to_a_readonly_device() {
    let session = serving(png_bytes(), "image/png").await;
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), kitty(&session));
    app.refocus();
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    let tool = json!([{ "b": "tool", "name": "Read", "state": "done",
                        "summary": "wrote /tmp/hero-mock.png" }]);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, tool)]),
    ));

    let writing = painted(&mut app, 110, 30);
    assert!(
        writing.contains("[/tmp/hero-mock.png]"),
        "a picture a tool call named is offered:\n{writing}"
    );

    // **Only a device that may send input may ask for one** — the node answers a read-only
    // device `403`, so the affordance is absent rather than a fetch that comes back refused.
    conn.send(json!({ "t": "role", "role": "readonly" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Role(_))).await;
    let reading = painted(&mut app, 110, 30);
    assert!(
        !reading.contains("[/tmp/hero-mock.png]"),
        "and it moves with the live role:\n{reading}"
    );
}

/// **What is waiting is the harness's own record, not a guess.** A prompt sent while the agent is
/// working is queued rather than answered, and the transcript gains a `queue-operation` long
/// before it gains a turn — so a conversation that draws only turns shows nothing at all until the
/// agent gets round to it, while the terminal beside it has shown the prompt the whole time.
#[test]
fn a_prompt_the_harness_has_queued_is_drawn_as_waiting_rather_than_not_at_all() {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t1", "assistant", None, md("the answer before it"))]),
    ));
    convo.absorb(&facets(
        PANE,
        json!([{ "text": "and now do the other half", "at": "2026-08-28T21:04:00Z" }]),
    ));

    let screen = screen(&mut convo, 60, 20);
    assert!(
        screen.contains("and now do the other half"),
        "the queued prompt is on the conversation before any record arrives:\n{screen}"
    );
    assert!(
        screen.contains("queued"),
        "and it is named as waiting rather than drawn as a recorded turn:\n{screen}"
    );
    assert!(
        !screen.contains("  you"),
        "the queue is the pane's, so a prompt in it may not be this operator's:\n{screen}"
    );
}

/// The queue is republished whole whenever it moves, so the newest one replaces what is held —
/// a prompt the agent has taken leaves rather than lingering.
#[test]
fn a_prompt_the_agent_has_taken_leaves_the_queue_rather_than_standing_in_it() {
    let mut convo = Convo::new();
    convo.absorb(&page(PANE, true, None, false, json!([])));
    convo.absorb(&facets(PANE, json!([{ "text": "first" }, { "text": "second" }])));
    assert!(screen(&mut convo, 60, 20).contains("first"));

    convo.absorb(&facets(PANE, json!([{ "text": "second" }])));
    let screen = screen(&mut convo, 60, 20);
    assert!(!screen.contains("first"), "{screen}");
    assert!(screen.contains("second"), "{screen}");
}

/// **The pane's own half-typed line, which the terminal client was being sent and dropping.**
///
/// `input` is `pane.send_text` and appends to whatever is already on the line, so a reply sent from
/// here joins onto it. The node measures and publishes that line; a client that ignores the frame
/// leaves the operator to find out by sending.
#[test]
fn what_the_operator_left_at_the_desk_is_shown_before_a_reply_joins_onto_it() {
    let mut convo = Convo::new();
    convo.absorb(&page(PANE, true, None, false, json!([])));
    convo.absorb(&desk(PANE, Some("half a sentence")));

    let shown = screen(&mut convo, 60, 20);
    assert!(
        shown.contains("half a sentence"),
        "the line waiting at the pane is on screen:\n{shown}"
    );

    // Empty is `text: null` rather than an absent frame, and it is what takes the strip down —
    // the same rule `pending` follows, because there is no resolved event for either.
    convo.absorb(&desk(PANE, None));
    let cleared = screen(&mut convo, 60, 20);
    assert!(
        !cleared.contains("half a sentence"),
        "and it comes down when the pane's line is emptied:\n{cleared}"
    );
}

/// **A session that has only just started is the one you most want to talk to**, and for the whole
/// gap between `claude` opening and its first prompt landing there is no transcript on disk. The
/// conversation used to be unreachable for exactly that window — the view fell through to the
/// terminal and said nothing about why — so the adapter half of the question is what the view is
/// offered on, and the empty transcript says so in its own words.
#[tokio::test]
async fn a_fresh_agent_opens_its_conversation_before_a_transcript_exists() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    // An adapter, and nothing written yet.
    conn.greet(json!([entry(PANE, Some("claude"), "working", false)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);

    assert!(!app.convo.has(PANE), "nothing has been written yet");
    let screen = painted(&mut app, 110, 24);
    assert!(
        screen.contains("nothing in this transcript yet"),
        "the conversation opens and says it is empty:\n{screen}"
    );
    assert!(
        !screen.contains("waiting for the first frame"),
        "and it is the conversation, not the terminal it used to fall through to:\n{screen}"
    );
}

/// A shell pane has no adapter, so there is nothing to fall back to and the toggle leaves it where
/// it was rather than drawing an empty transcript over a working terminal.
#[tokio::test]
async fn a_shell_pane_stays_on_its_terminal_however_hard_the_view_is_toggled() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, None, "unknown", false)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);

    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("waiting for the first frame"), "{screen}");
    assert!(!screen.contains("nothing in this transcript yet"), "{screen}");
}

// ---- the reply box ----------------------------------------------------------------------------

/// **Typing at a conversation used to go straight into the agent's PTY, blind.** It worked, and
/// there was no box, no echo and no send affordance to say where the characters had gone — so the
/// operator's reading of it, "there's no clear way on how to enter a message", was exactly right
/// about a surface that was in fact typing every keystroke into the agent as it arrived.
#[tokio::test]
async fn a_reply_is_composed_in_a_box_and_sent_whole_rather_than_typed_into_the_pty_as_it_is_written() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, md("what shall I do?"))]),
    ));
    let opened = painted(&mut app, 110, 24);
    assert!(
        opened.contains("type a reply"),
        "the box is on screen before anything is typed:\n{opened}"
    );
    let _ = conn.heard().await;

    for c in "ship it".chars() {
        app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let typing = painted(&mut app, 110, 24);
    assert!(typing.contains("ship it"), "the draft is echoed:\n{typing}");
    let mid = conn.heard().await;
    assert!(
        !mid.iter().any(|f| f["t"] == json!("input")),
        "not one character reached the agent while it was being written: {mid:?}"
    );

    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let sent: Vec<Value> = conn
        .heard()
        .await
        .into_iter()
        .filter(|f| f["t"] == json!("input"))
        .collect();
    // The text, then the carriage return, as two messages — so a harness that debounces sees the
    // words settle before the newline that submits them.
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0]["text"], json!("ship it"));
    assert_eq!(sent[1]["text"], json!("\r"));
    assert!(
        !painted(&mut app, 110, 24).contains("ship it"),
        "and the box is empty again"
    );
}

/// **A prompt's keys are the prompt's only while the box is empty.** `1` at a blocked agent is the
/// answer to the question on screen; `1` in the middle of a sentence somebody is writing is a
/// character. The old surface could not tell the two apart and always chose the prompt, so a reply
/// beginning with an offered key answered a question instead of being typed.
#[tokio::test]
async fn an_offered_key_answers_a_question_only_until_the_operator_starts_writing() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    conn.send(json!({
        "t": "pending", "pane": PANE, "question": "Do you want to make this edit?",
        "options": [{ "key": "1", "label": "Yes" }, { "key": "2", "label": "No" }],
        "source": "screen"
    }));
    let pending = until(&mut events, |e| match e {
        Event::Pending(p) => Some(Event::Pending(p)),
        _ => None,
    })
    .await;
    app.convo.absorb(&pending);
    painted(&mut app, 110, 24);
    let _ = conn.heard().await;

    // An empty box: the question has the keyboard, which is the one thing this client can do that
    // a herdr at the desk cannot.
    app.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    let answered = conn.heard().await;
    assert!(
        answered
            .iter()
            .any(|f| f["t"] == json!("answer") && f["key"] == json!("1")),
        "an offered key answers the question: {answered:?}"
    );

    // A draft, and now the same key is a character in it and nothing is answered.
    app.press(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    app.press(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
    let _ = conn.heard().await;
    app.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    let typed = conn.heard().await;
    assert!(
        !typed.iter().any(|f| f["t"] == json!("answer")),
        "a key in the middle of a sentence is not an answer: {typed:?}"
    );
    let screen = painted(&mut app, 110, 24);
    assert!(
        screen.contains("no1"),
        "it is a character in the draft:\n{screen}"
    );
}

/// A read-only device cannot type, and the box says so rather than swallowing a reply that will
/// never arrive.
#[tokio::test]
async fn a_read_only_device_is_told_the_box_is_not_for_it() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet_as(json!([entry(PANE, Some("claude"), "working", true)]), "readonly");
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);

    // No box at all: the chrome's own borrowed row is where a read-only device is told, and a
    // reply box drawn under it would only be painted over by it.
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("readonly"), "{screen}");
    assert!(!screen.contains("type a reply"), "{screen}");
    let _ = conn.heard().await;

    for c in "hello".chars() {
        app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let frames = conn.heard().await;
    assert!(
        !frames.iter().any(|f| f["t"] == json!("input")),
        "nothing was written: {frames:?}"
    );
}

/// **The chrome borrows the pane's last row, and the reply box lives on it.** A terminal can lose
/// a row of scrollback to a footer for a moment and nothing is hurt; an input affordance cannot —
/// covered, it is simply not there, which is the same complaint the view started with. So the
/// conversation ends one row short of the screen's bottom and the box sits above the borrowed row.
/// The terminal view is untouched and still reaches the last line, which is the whole point of it.
#[tokio::test]
async fn the_reply_box_is_not_painted_over_by_the_row_the_chrome_borrows() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, md("what shall I do?"))]),
    ));

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    let screen = painted(&mut app, 110, 24);
    let lines: Vec<&str> = screen.lines().collect();
    assert!(
        lines[23].contains("PREFIX"),
        "the chrome has the last row:\n{screen}"
    );
    assert!(
        lines[22].contains("type a reply"),
        "and the box is on the row above it, not underneath it:\n{screen}"
    );
}

// ---- a conversation the pane's agent launched -------------------------------------------------

fn sub(id: &str, kind: &str, title: &str) -> Value {
    json!([{ "b": "sub", "id": id, "kind": kind, "title": title }])
}

/// The page a `convo.sub` is answered with: an ordinary `convo` frame wearing one additive field,
/// and **always `fresh`** — a launched conversation shares no turn id with the pane's own.
fn launched_page(pane: &str, id: &str, turns: Value) -> Event {
    Event::Convo(
        serde_json::from_value(json!({
            "pane": pane, "sub": id, "fresh": true, "cursor": null, "more": false, "turns": turns
        }))
        .expect("a convo page"),
    )
}

fn launched_turn(pane: &str, id: &str, turns: Value) -> Event {
    Event::ConvoTurn {
        pane: pane.to_string(),
        sub: Some(id.to_string()),
        turns: serde_json::from_value(turns).expect("turns"),
    }
}

/// A `sub` block used to fall through to `Unknown` and be dropped, so the CLI showed the tool card
/// that launched a subagent and nothing at all about the conversation it started — which the phone
/// has offered to open since the harness plane landed.
#[test]
fn a_conversation_the_turn_launched_is_a_card_rather_than_a_block_that_is_dropped() {
    let mut convo = one_turn(sub("h1", "explore", "find every call site of pane.size"));
    let screen = screen(&mut convo, 70, 16);
    assert!(screen.contains("explore"), "{screen}");
    assert!(screen.contains("find every call site"), "{screen}");
}

/// The handle is opaque and resolved by handing it back: the client asks by the id the block
/// carried and never builds a path of its own.
#[tokio::test]
async fn opening_a_launched_conversation_asks_the_node_for_it_and_draws_it_in_place_of_the_panes() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn("t_a", "assistant", None, md("I will look for the call sites.")),
            turn(
                "t_b",
                "assistant",
                None,
                sub("h1", "explore", "find every call site")
            ),
        ]),
    ));
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('O'), KeyModifiers::SHIFT));

    let asked = conn.sent("convo.sub").await;
    assert_eq!(asked["pane"], PANE);
    assert_eq!(asked["id"], "h1");

    app.absorb(&launched_page(
        PANE,
        "h1",
        json!([turn("s_1", "assistant", None, md("nine call sites"))]),
    ));
    let screen = painted(&mut app, 80, 20);
    assert!(screen.contains("nine call sites"), "{screen}");
    assert!(
        !screen.contains("I will look for the call sites"),
        "the pane's own conversation is not what is being read:\n{screen}"
    );

    // A subagent's transcript grows while it runs, and what it grows by arrives carrying the same
    // handle. It is **appended**, not merged the way a page is.
    app.absorb(&launched_turn(
        PANE,
        "h1",
        json!([turn("s_2", "assistant", None, md("and two in the tests"))]),
    ));
    let screen = painted(&mut app, 80, 20);
    assert!(
        row_of(&screen, "nine call sites") < row_of(&screen, "and two in the tests"),
        "a turn still being written runs forwards:\n{screen}"
    );

    app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    let screen = painted(&mut app, 80, 20);
    assert!(
        screen.contains("I will look for the call sites"),
        "esc comes back to the pane's own conversation:\n{screen}"
    );
    assert!(!screen.contains("nine call sites"), "{screen}");
}

/// A turn carrying a handle nobody is reading is not the pane's conversation, and appending it
/// there would put a subagent's words in the pane agent's mouth.
#[test]
fn a_turn_for_a_launched_conversation_never_lands_in_the_panes_own() {
    let mut convo = one_turn(md("the pane's own answer"));
    convo.absorb(&launched_turn(
        PANE,
        "h1",
        json!([turn("s_1", "assistant", None, md("a subagent's answer"))]),
    ));
    let screen = screen(&mut convo, 70, 16);
    assert!(screen.contains("the pane's own answer"), "{screen}");
    assert!(!screen.contains("a subagent's answer"), "{screen}");
}

// ---- taking a code block out of the transcript ------------------------------------------------

/// The transcript is not the grid: the mouse is captured, copy mode walks the pane's ring, and a
/// reader who wanted the command an agent just wrote had no way at all to get it out. What comes
/// off the key is the block's **own** text — not the rows that were painted, which are clipped at
/// the pane's width.
#[test]
fn the_newest_code_block_at_or_above_the_fold_is_what_the_copy_key_takes() {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn(
                "t_1",
                "assistant",
                None,
                md("first:\n\n```sh\nherdr pane list --json\n```\n")
            ),
            turn(
                "t_2",
                "assistant",
                None,
                md("filler one\n\nfiller two\n\nfiller three")
            ),
            turn(
                "t_3",
                "assistant",
                None,
                md("then:\n\n```sh\nkampr doctor\n```\n")
            ),
        ]),
    ));

    let _ = screen(&mut convo, 60, 10);
    assert_eq!(convo.code(PANE).as_deref(), Some("kampr doctor"));

    // Scrolled to the top, the newest block is below the fold and the one the reader is looking
    // at is the older one.
    convo.key(PANE, KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    let _ = screen(&mut convo, 60, 10);
    assert_eq!(convo.code(PANE).as_deref(), Some("herdr pane list --json"));
}

#[test]
fn a_transcript_with_no_code_in_it_has_nothing_to_copy() {
    let mut convo = one_turn(md("no fences here"));
    let _ = screen(&mut convo, 60, 10);
    assert_eq!(convo.code(PANE), None);
}

#[tokio::test]
async fn the_copy_key_says_what_it_took_and_never_reaches_the_pane() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t_1",
            "assistant",
            None,
            md("run it:\n\n```sh\ncargo test --workspace\n```\n")
        )]),
    ));
    let _ = painted(&mut app, 80, 20);

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));

    let screen = painted(&mut app, 80, 20);
    assert!(screen.contains("copied"), "{screen}");
    assert!(
        !conn.heard().await.iter().any(|frame| frame["t"] == "input"),
        "a copy is this client's own gesture and nothing goes to the pane"
    );
}

// ---- searching the transcript -----------------------------------------------------------------

fn hit(turn: &str, from_end: u32, text: &str) -> Value {
    json!({ "turn": turn, "role": "assistant", "from_end": from_end, "hits": 1, "text": text })
}

fn found(pane: &str, query: &str, total: u32, matches: Value) -> Event {
    Event::ConvoFound {
        pane: pane.to_string(),
        query: query.to_string(),
        matches: serde_json::from_value(matches).expect("matches"),
        total,
    }
}

fn typed(app: &mut App, word: &str) {
    for c in word.chars() {
        app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
}

async fn searching(fake: &mut Fake, client: &Arc<Client>, node_searches: bool) -> (App, Conn) {
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet_with(
        json!([entry(PANE, Some("claude"), "working", true)]),
        "full",
        node_searches,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(client);
    app.convo.absorb(&page(
        PANE,
        true,
        Some("t_1"),
        true,
        json!([
            turn(
                "t_1",
                "assistant",
                None,
                md("the scrollbar column is the one it keeps back")
            ),
            turn("t_2", "assistant", None, md("filler")),
            turn("t_3", "assistant", None, md("and the width has to be inferred")),
        ]),
    ));
    let _ = painted(&mut app, 90, 20);
    (app, conn)
}

/// A conversation opens on a page of the newest turns and pages backwards only as the reader
/// reaches the top, so a client searching what it holds is searching that page — and cannot know
/// by how much its count is short. The node holds the whole folded transcript.
#[tokio::test]
async fn searching_a_transcript_asks_the_node_rather_than_the_page_the_reader_is_holding() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let (mut app, mut conn) = searching(&mut fake, &client, true).await;

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    typed(&mut app, "scrollbar");
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let asked = conn.sent("convo.find").await;
    assert_eq!(asked["pane"], PANE);
    assert_eq!(asked["query"], "scrollbar");

    app.absorb(&found(
        PANE,
        "scrollbar",
        41,
        json!([
            hit("t_1", 2, "…the scrollbar column is the one it keeps back…"),
            hit("a_98", 40, "…why does the scrollbar keep a column back…"),
        ]),
    ));
    let screen = painted(&mut app, 90, 20);
    assert!(screen.contains("1 of 41"), "{screen}");
    assert!(screen.contains("the scrollbar column"), "{screen}");

    // A turn this client holds is aimed at rather than paged for.
    assert!(
        conn.heard().await.iter().all(|frame| frame["t"] != "convo.load"),
        "the hit is already held"
    );

    app.press(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    let screen = painted(&mut app, 90, 20);
    assert!(screen.contains("2 of 41"), "{screen}");

    // The second hit is forty turns back, which is a page this client does not hold: the walk is
    // the same `convo.load` the reader makes by scrolling.
    let asked = conn.sent("convo.load").await;
    assert_eq!(asked["before"], "t_1");

    app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    let screen = painted(&mut app, 90, 20);
    assert!(!screen.contains("2 of 41"), "esc puts the search away:\n{screen}");
}

/// **A count that covers the page the reader opened on must not read as though it covered the
/// conversation.** A node that never promised the verb is not asked for it.
#[tokio::test]
async fn a_node_that_cannot_search_a_transcript_is_not_asked_and_the_count_says_what_it_covers() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let (mut app, mut conn) = searching(&mut fake, &client, false).await;

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    typed(&mut app, "the");
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let screen = painted(&mut app, 90, 20);
    assert!(screen.contains("so far"), "{screen}");
    assert!(
        conn.heard().await.iter().all(|frame| frame["t"] != "convo.find"),
        "a verb the node never promised is never sent"
    );
}

// ---- the line somebody left at the pane's own keyboard ----------------------------------------

fn desk_without_a_clear(pane: &str, text: &str) -> Event {
    Event::ConvoComposer {
        pane: pane.to_string(),
        text: Some(text.to_string()),
        clear: None,
    }
}

/// `input` is `pane.send_text` and **appends**, so a reply sent from here joins onto whatever is
/// half-typed at the desk and submits as one run-on line. The strip has always said so; this is
/// the way out of it, and the order matters — the words are here before they are gone there.
#[tokio::test]
async fn taking_the_line_left_at_the_desk_moves_the_words_here_before_it_empties_it_there() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn("t_1", "assistant", None, md("what shall I do?"))]),
    ));
    app.absorb(&desk(PANE, Some("push the branch when")));

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));

    let screen = painted(&mut app, 90, 20);
    assert!(
        screen.contains("push the branch when"),
        "the words are in the box here:\n{screen}"
    );
    let sent = conn.sent("input").await;
    assert_eq!(
        sent["text"], "\u{3}",
        "and the pane is emptied with the key the node measured for that harness"
    );
}

/// **A guessed key deletes part of somebody's sentence or quits their agent**: `ctrl+u` takes one
/// visual row of Claude's wrapped line and `ctrl+c` arms an exit on agy. A harness nobody has
/// measured one for is offered nothing at all.
#[tokio::test]
async fn a_harness_with_no_measured_clear_is_not_offered_the_takeover() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "working", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = showing_conversation(&client);
    app.absorb(&desk_without_a_clear(PANE, "push the branch when"));

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));

    assert!(
        conn.heard().await.iter().all(|frame| frame["t"] != "input"),
        "nothing is sent into a pane on a guess"
    );
    let screen = painted(&mut app, 90, 20);
    assert!(screen.contains("nobody has measured"), "{screen}");
}

/// **The node's transcript search is about the pane's conversation**, and there is no verb that
/// searches a launched one. A hit it answered with would name a turn the transcript on screen does
/// not hold and never will, so the reader would be aiming at a walk that cannot end.
#[tokio::test]
async fn a_search_inside_a_launched_conversation_stays_inside_it() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let (mut app, mut conn) = searching(&mut fake, &client, true).await;
    app.convo.absorb(&revision(
        PANE,
        json!([turn(
            "t_4",
            "assistant",
            None,
            sub("h1", "explore", "find the call sites")
        )]),
    ));
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('O'), KeyModifiers::SHIFT));
    let _ = conn.sent("convo.sub").await;
    app.absorb(&launched_page(
        PANE,
        "h1",
        json!([turn(
            "s_1",
            "assistant",
            None,
            md("nine call sites and a scrollbar")
        )]),
    ));
    let _ = painted(&mut app, 90, 20);

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    typed(&mut app, "scrollbar");
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let screen = painted(&mut app, 90, 20);
    assert!(screen.contains("so far"), "{screen}");
    assert!(
        conn.heard().await.iter().all(|frame| frame["t"] != "convo.find"),
        "the node has no verb for this transcript and is not asked about another one"
    );
}

// ---- what the harness has launched and not been told is over ----------------------------------

fn facets_running(pane: &str, running: Value) -> Event {
    Event::ConvoFacets {
        pane: pane.to_string(),
        facets: serde_json::from_value(json!({ "running": running })).expect("facets"),
    }
}

/// **`working` is not this.** A pane reports `working` while anything at all is outstanding, so a
/// shell somebody left running an hour ago makes an idle session look busy — and the status alone
/// cannot tell the two apart. The phone has drawn this since the harness plane landed; the CLI
/// decoded the facet and drew nothing.
#[test]
fn what_the_harness_launched_and_has_not_been_told_is_over_is_on_the_strip() {
    let mut convo = one_turn(md("working on it"));
    convo.absorb(&facets_running(
        PANE,
        json!([
            { "call": "c1", "kind": "agent", "name": "Agent", "title": "find the call sites",
              "since": "2026-08-20T09:00:00Z" },
            { "call": "c2", "kind": "shell", "name": "Bash", "title": "npm test",
              "since": "2026-08-20T09:01:00Z" }
        ]),
    ));
    let shown = screen(&mut convo, 80, 14);
    assert!(shown.contains("2 running"), "{shown}");
    assert!(shown.contains("find the call sites"), "{shown}");
    assert!(shown.contains("npm test"), "{shown}");

    // Republished whole whenever it moves, so an empty list is how the line comes down — there is
    // no ending event for one of these any more than there is for a prompt.
    convo.absorb(&facets_running(PANE, json!([])));
    let after = screen(&mut convo, 80, 14);
    assert!(!after.contains("running"), "{after}");
}

/// `kind` is an open string, so a word this build has never heard of is printed rather than
/// mapped to a default: the node only sends one it measured, and a harness that grows a third
/// kind must read as itself here without a client release.
#[test]
fn a_kind_this_build_has_never_heard_of_is_printed_as_the_word_it_was_given() {
    let mut convo = one_turn(md("working on it"));
    convo.absorb(&facets_running(
        PANE,
        json!([{ "call": "c1", "kind": "notebook", "title": "rerun the cells" }]),
    ));
    let screen = screen(&mut convo, 80, 14);
    assert!(screen.contains("notebook"), "{screen}");
    assert!(screen.contains("rerun the cells"), "{screen}");
}

/// The shape this project has paid for before: an answer that arrives, cannot be read, and is
/// reported as a success. All-or-nothing decoding turned one unreadable hit into `nothing in this
/// transcript` standing beside a total of forty-one.
#[tokio::test]
async fn a_hit_that_will_not_parse_is_dropped_rather_than_taking_the_answer_down_with_it() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let (mut app, conn) = searching(&mut fake, &client, true).await;
    let mut events = client.events();
    conn.send(json!({
        "t": "convo.find", "pane": PANE, "query": "scrollbar", "total": 41,
        "matches": [
            { "turn": "t_1", "role": "assistant", "from_end": 2, "hits": 1 },
            { "turn": "t_1", "role": "assistant", "from_end": 2, "hits": 1,
              "text": "…the scrollbar column is the one it keeps back…" }
        ]
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::ConvoFound { .. })).await;

    let screen = painted(&mut app, 90, 20);
    assert!(screen.contains("1 of 41 (first 1)"), "{screen}");
    assert!(screen.contains("the scrollbar column"), "{screen}");
}

// ---- a question Claude's own hooks asked, and the offer to install them ----------------------

fn hooked(pane: &str, multi: bool, context: Option<&str>, options: Value) -> Event {
    Event::Pending(
        serde_json::from_value(json!({
            "pane": pane, "question": "Allow Bash?", "header": "Bash", "options": options,
            "source": "hook", "multi": multi, "context": context
        }))
        .expect("a pending"),
    )
}

#[test]
fn what_a_hooked_question_would_act_on_is_one_line_clipped_to_the_width() {
    let mut convo = Convo::new();
    let command = format!("cargo nextest run -p kampr-tui {}", "--verbose ".repeat(12));
    convo.absorb(&hooked(
        PANE,
        false,
        Some(&command),
        json!([{ "key": "1", "label": "Yes" }]),
    ));
    let narrow = screen(&mut convo, 40, 12);
    let at = row_of(&narrow, "cargo nextest run");
    let line = narrow.lines().nth(at).expect("the row").trim_end();
    assert!(line.ends_with('…'), "clipped with an ellipsis:\n{narrow}");
    assert!(
        row_of(&narrow, "Allow Bash?") < at && at < row_of(&narrow, " 1 "),
        "between the question and its keys:\n{narrow}"
    );

    convo.absorb(&hooked(
        PANE,
        false,
        Some("rm -rf target\nrm -rf node_modules"),
        json!([{ "key": "1", "label": "Yes" }]),
    ));
    let wide = screen(&mut convo, 80, 12);
    let at = row_of(&wide, "rm -rf target");
    assert!(
        wide.lines()
            .nth(at)
            .is_some_and(|l| l.contains("rm -rf target …") && l.trim_end().ends_with("alt+o reads it all")),
        "a second line is said to exist rather than dropped:\n{wide}"
    );
    assert!(
        !wide.contains("node_modules"),
        "and is never a row of its own:\n{wide}"
    );

    convo.absorb(&hooked(
        PANE,
        false,
        None,
        json!([{ "key": "1", "label": "Yes" }]),
    ));
    let bare = screen(&mut convo, 80, 12);
    assert_eq!(
        row_of(&bare, "Allow Bash?") + 1,
        row_of(&bare, " 1 "),
        "no context, no row:\n{bare}"
    );
}

async fn blocked_on(
    conn: &mut Conn,
    app: &mut App,
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    frame: Value,
) {
    conn.send(frame);
    pump(app, events, |e| matches!(e, Event::Pending(_))).await;
    painted(app, 110, 24);
    let _ = conn.heard().await;
}

fn multi(chosen: bool) -> Value {
    json!({
        "t": "pending", "pane": PANE, "question": "Which suites?", "multi": true, "source": "hook",
        "options": [{ "key": "1", "label": "unit", "chosen": chosen }, { "key": "2", "label": "live" }]
    })
}

fn submits(frames: &[Value]) -> usize {
    frames.iter().filter(|f| f["t"] == json!("answer.submit")).count()
}

#[tokio::test]
async fn a_question_that_takes_several_answers_is_committed_from_here_once_something_is_ticked() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = app(&client);
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));

    blocked_on(&mut conn, &mut app, &mut events, multi(false)).await;
    let screen = painted(&mut app, 110, 24);
    assert!(!screen.contains("submit in the pane"), "{screen}");
    assert!(
        app.layout.chips[0].submit.is_none(),
        "nothing ticked, nothing to commit"
    );
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let frames = conn.heard().await;
    assert_eq!(submits(&frames), 0, "{frames:?}");
    assert!(
        !frames.iter().any(|f| f["t"] == json!("input")),
        "and the Enter is not handed to the dialog either: {frames:?}"
    );

    blocked_on(&mut conn, &mut app, &mut events, multi(true)).await;
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("Submit"), "{screen}");
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let frames = conn.heard().await;
    assert_eq!(
        frames.iter().find(|f| f["t"] == json!("answer.submit")),
        Some(&json!({ "t": "answer.submit", "pane": PANE })),
        "{frames:?}"
    );

    let chip = app.layout.chips[0]
        .submit
        .expect("a submit chip once something is ticked");
    let click = app.mouse.hit(down(chip.x, chip.y), &app.layout, Role::Full);
    app.clicked(click);
    assert_eq!(submits(&conn.heard().await), 1, "the chip commits it too");
    let click = app.mouse.hit(down(chip.x, chip.y), &app.layout, Role::Readonly);
    app.clicked(click);
    assert_eq!(
        submits(&conn.heard().await),
        0,
        "and never for a read-only device"
    );

    app.press(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let frames = conn.heard().await;
    assert_eq!(submits(&frames), 0, "a draft's Enter sends the draft: {frames:?}");
}

fn hooks(state: &str, scope: Option<&str>, ask: bool, project: Option<&str>) -> Value {
    json!({ "t": "claude.hooks", "pane": PANE, "state": state, "scope": scope, "ask": ask, "project": project })
}

fn hooks_event(frame: Value) -> Event {
    Event::ClaudeHooks(serde_json::from_value(frame).expect("claude.hooks"))
}

fn drawn_as(convo: &mut Convo, role: Role) -> String {
    let mut buf = Buffer::empty(Rect::new(0, 0, 120, 12));
    let area = buf.area;
    convo.render(&mut buf, area, PANE, &PHOSPHOR, &mut Images::default(), role);
    rows(&buf).join("\n")
}

type Offered<'a> = (&'a str, Value, Role, bool, Vec<&'a str>, Vec<&'a str>);

#[test]
fn the_offer_to_install_hooks_is_one_strip_line_with_the_choices_its_state_allows() {
    let project = Some("/home/dbrain/dev/kampr");
    let install = [
        "Install for all projects",
        "Install for kampr",
        "Not now",
        "Don't ask again",
    ];
    let cases: Vec<Offered> = vec![
        (
            "absent",
            hooks("absent", None, true, project),
            Role::Full,
            false,
            install.to_vec(),
            vec!["Update"],
        ),
        (
            "absent with no project",
            hooks("absent", None, true, None),
            Role::Full,
            false,
            vec!["Install for all projects", "Not now", "Don't ask again"],
            vec!["Install for kampr", "alt+p"],
        ),
        (
            "stale",
            hooks("stale", Some("project"), true, project),
            Role::Full,
            false,
            vec!["Update", "Not now", "Don't ask again"],
            vec!["Install for"],
        ),
        (
            "current",
            hooks("current", Some("user"), true, project),
            Role::Full,
            false,
            vec![],
            install.to_vec(),
        ),
        (
            "told never",
            hooks("absent", None, false, project),
            Role::Full,
            false,
            vec![],
            install.to_vec(),
        ),
        (
            "read-only",
            hooks("absent", None, true, project),
            Role::Readonly,
            false,
            vec![],
            install.to_vec(),
        ),
        (
            "a question is up",
            hooks("absent", None, true, project),
            Role::Full,
            true,
            vec!["Allow Bash?"],
            install.to_vec(),
        ),
    ];
    for (name, frame, role, asking, shown, hidden) in cases {
        let mut convo = Convo::new();
        convo.absorb(&hooks_event(frame));
        if asking {
            convo.absorb(&hooked(
                PANE,
                false,
                None,
                json!([{ "key": "1", "label": "Yes" }]),
            ));
        }
        let screen = drawn_as(&mut convo, role);
        for want in shown {
            assert!(screen.contains(want), "{name}: {want:?} is missing:\n{screen}");
        }
        for unwanted in hidden {
            assert!(
                !screen.contains(unwanted),
                "{name}: {unwanted:?} is shown:\n{screen}"
            );
        }
        let offers = screen.lines().filter(|l| l.contains("Not now")).count();
        assert!(offers <= 1, "{name}: one line, not {offers}:\n{screen}");
    }
}

#[test]
fn the_hooks_offer_does_not_survive_the_socket_that_carried_it() {
    let mut convo = Convo::new();
    convo.absorb(&hooks_event(hooks("absent", None, true, None)));
    assert!(drawn_as(&mut convo, Role::Full).contains("Not now"));
    convo.absorb(&Event::Disconnected {
        reason: "gone".into(),
    });
    assert!(!drawn_as(&mut convo, Role::Full).contains("Not now"));
}

fn manage_op(mut frame: Value) -> Value {
    frame.as_object_mut().expect("an object").remove("rid");
    frame
}

fn manage_ops(frames: &[Value]) -> Vec<Value> {
    frames
        .iter()
        .filter(|f| f["t"] == json!("manage"))
        .cloned()
        .map(manage_op)
        .collect()
}

async fn offered(
    conn: &mut Conn,
    app: &mut App,
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    frame: Value,
) -> String {
    conn.send(frame);
    pump(app, events, |e| matches!(e, Event::ClaudeHooks(_))).await;
    painted(app, 120, 24)
}

#[tokio::test]
async fn each_hooks_choice_sends_its_own_op_by_key_and_by_click() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = app(&client);
    conn.greet(json!([entry(PANE, Some("claude"), "idle", true)]));
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    let absent = hooks("absent", None, true, Some("/home/dbrain/dev/kampr"));
    let alt = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    let install =
        |mode: &str| json!({ "t": "manage", "op": "claude.hooks.install", "at": PANE, "mode": mode });
    let decline = json!({ "t": "manage", "op": "claude.hooks.decline", "at": PANE });

    let cases = [
        (absent.clone(), 'i', install("user")),
        (absent.clone(), 'p', install("project")),
        (
            hooks("stale", Some("project"), true, None),
            'u',
            install("project"),
        ),
        (hooks("stale", Some("user"), true, None), 'u', install("user")),
        (absent.clone(), 'd', decline.clone()),
    ];
    for (frame, key, want) in cases {
        offered(&mut conn, &mut app, &mut events, frame.clone()).await;
        app.press(alt(key));
        assert_eq!(manage_op(conn.sent("manage").await), want, "alt+{key}");

        let screen = offered(&mut conn, &mut app, &mut events, frame).await;
        let (_, _, chip) = app
            .layout
            .hooks
            .iter()
            .find(|(_, choice, _)| choice.key == key)
            .cloned()
            .unwrap_or_else(|| panic!("no chip for alt+{key}:\n{screen}"));
        let click = app.mouse.hit(down(chip.x, chip.y), &app.layout, Role::Full);
        app.clicked(click);
        assert_eq!(manage_op(conn.sent("manage").await), want, "a click on alt+{key}");
    }

    let screen = offered(&mut conn, &mut app, &mut events, absent.clone()).await;
    assert!(screen.contains("Not now"), "{screen}");
    for c in "ip".chars() {
        app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    assert_eq!(
        app.composer.text(PANE),
        "ip",
        "a bare letter is the box's, offer or none"
    );
    assert!(manage_ops(&conn.heard().await).is_empty());
    app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.press(alt('n'));
    assert!(
        manage_ops(&conn.heard().await).is_empty(),
        "not now is this client's alone"
    );
    let later = painted(&mut app, 120, 24);
    assert!(
        app.layout.hooks.is_empty() && !later.contains("Not now"),
        "{later}"
    );

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    let reopened = painted(&mut app, 120, 24);
    assert!(
        reopened.contains("Not now") && app.layout.hooks.len() == 4,
        "until the conversation is reopened:\n{reopened}"
    );
}

fn asked(id: Option<&str>, multi: bool) -> Value {
    with_id(
        json!({
            "t": "pending", "pane": PANE, "question": "Allow Bash?", "multi": multi, "source": "hook",
            "options": [{ "key": "1", "label": "Yes", "chosen": multi }, { "key": "3", "label": "No" }]
        }),
        id,
    )
}

fn with_id(mut frame: Value, id: Option<&str>) -> Value {
    if let Some(id) = id {
        frame["id"] = json!(id);
    }
    frame
}

/// A press names the question it answers, so the node can refuse one aimed at a question that has
/// since been replaced; a node that sends no id is answered exactly as before.
#[tokio::test]
async fn a_press_names_the_question_it_answers_and_an_old_node_is_sent_no_id() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = app(&client);
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));

    for id in [Some("q7"), None] {
        let answer = with_id(json!({ "t": "answer", "pane": PANE, "key": "1" }), id);
        let submit = with_id(json!({ "t": "answer.submit", "pane": PANE }), id);

        blocked_on(&mut conn, &mut app, &mut events, asked(id, false)).await;
        app.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(conn.sent("answer").await, answer, "a key, id {id:?}");

        let chip = app.layout.chips[0].rects[0];
        let click = app.mouse.hit(down(chip.x, chip.y), &app.layout, Role::Full);
        app.clicked(click);
        assert_eq!(conn.sent("answer").await, answer, "a click, id {id:?}");

        blocked_on(&mut conn, &mut app, &mut events, asked(id, true)).await;
        app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(conn.sent("answer.submit").await, submit, "enter, id {id:?}");

        let chip = app.layout.chips[0].submit.expect("a submit chip");
        let click = app.mouse.hit(down(chip.x, chip.y), &app.layout, Role::Full);
        app.clicked(click);
        assert_eq!(conn.sent("answer.submit").await, submit, "the chip, id {id:?}");
    }
}
