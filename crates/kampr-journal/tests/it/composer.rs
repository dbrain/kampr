//! The line the operator has half-typed at the desk, read off screens captured from real
//! harnesses.
//!
//! Every fixture under `tests/fixtures/composer` is a verbatim grid of a live `claude` 2.1.250,
//! `codex` 0.149.1 or `agy` 1.1.22 in a headless herdr, folded from that pane's own
//! `terminal session observe` stream so the caret on its first line is the caret herdr reported
//! — not one a test chose. `research/probe/composer-line.py` is what captured them.

use crate::common;

use kampr_journal::{
    AgyAdapter, Caret, ClaudeAdapter, CodexAdapter, Composed, ComposerFeed, EDIT_KEYS, EditKeys, Frame,
    GONE_AFTER, JournalAdapter, OmpAdapter, TranscriptRoot,
};

/// A fixture's caret header and its grid. The caret has to travel with the screen: it is the only
/// thing that separates an empty composer from one painting a placeholder.
fn capture(name: &str) -> (String, Caret) {
    let path = common::fixtures().join("composer").join(format!("{name}.txt"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let (head, body) = text.split_once('\n').expect("caret header");
    let mut parts = head.split_whitespace();
    assert_eq!(parts.next(), Some("caret"), "{name}: no caret header");
    let col = parts.next().expect("caret col").parse().expect("caret col");
    let row = parts.next().expect("caret row").parse().expect("caret row");
    (body.to_string(), Caret { col, row })
}

/// The pane each capture was taken in: the rule Claude and agy draw is the pane's width, and Codex
/// shared Claude's pane. What is right of the caret was measured faint only where a harness paints
/// a placeholder into an empty box (#565), which is what the `-empty` captures are of.
fn frame(name: &str) -> Frame {
    Frame {
        cols: if name.starts_with("agy") { 94 } else { 93 },
        faint_after_caret: name.ends_with("-empty"),
    }
}

fn composed(adapter: &dyn JournalAdapter, name: &str) -> Option<Composed> {
    let (body, caret) = capture(name);
    let rows: Vec<&str> = body.lines().collect();
    adapter.composer()?(&rows, caret, frame(name))
}

fn read(adapter: &dyn JournalAdapter, name: &str) -> Option<String> {
    composed(adapter, name).map(|c| c.text)
}

fn claude() -> ClaudeAdapter {
    ClaudeAdapter::new(TranscriptRoot::new(common::claude_root()).expect("root"))
}

fn codex() -> CodexAdapter {
    CodexAdapter::new(TranscriptRoot::new(common::codex_root()).expect("root"))
}

fn agy() -> AgyAdapter {
    AgyAdapter::new(TranscriptRoot::new(common::agy_root()).expect("root"))
}

/// The root is only a containment check here — a composer read touches no transcript — so the
/// fixture directory stands in for one.
fn omp() -> OmpAdapter {
    OmpAdapter::new(TranscriptRoot::new(common::fixtures()).expect("root"))
}

const TYPED: &str = "push the branch when the tests go green";

#[test]
fn what_the_operator_has_typed_at_the_desk_is_read_off_every_harness_probed() {
    assert_eq!(read(&claude(), "claude-typed").as_deref(), Some(TYPED));
    assert_eq!(read(&codex(), "codex-typed").as_deref(), Some(TYPED));
    assert_eq!(read(&agy(), "agy-typed").as_deref(), Some(TYPED));
    assert_eq!(read(&omp(), "omp-typed").as_deref(), Some(TYPED));
}

/// Claude paints `Try "refactor <filepath>"` into an empty composer and Codex paints `Ask Codex to
/// do anything`, in the same cells the operator's own words would occupy — so a reader that took
/// the text after the marker would publish the harness's hint as the operator's sentence, and the
/// strip would claim a line nobody typed. The caret is the only thing that separates them.
#[test]
fn a_harnesss_own_placeholder_is_not_the_operators_line() {
    assert_eq!(read(&claude(), "claude-empty").as_deref(), Some(""));
    assert_eq!(read(&codex(), "codex-empty").as_deref(), Some(""));
    assert_eq!(read(&agy(), "agy-empty").as_deref(), Some(""));
    // omp paints no placeholder at all, and the caret says the same thing about it.
    assert_eq!(read(&omp(), "omp-empty"), None);
}

/// A line longer than the box wraps onto rows indented by two, and the whole of it is the
/// operator's sentence. Reading only the marked row would hand back a third of what is there and
/// then offer to clear the rest.
#[test]
fn a_line_too_long_for_the_box_is_read_whole_and_not_just_its_first_row() {
    for (name, text) in [
        ("claude-wrapped", read(&claude(), "claude-wrapped")),
        ("codex-wrapped", read(&codex(), "codex-wrapped")),
        ("agy-wrapped", read(&agy(), "agy-wrapped")),
        ("omp-wrapped", read(&omp(), "omp-wrapped")),
    ] {
        let text = text.unwrap_or_else(|| panic!("{name}: nothing read"));
        assert!(text.starts_with(TYPED), "{name}: {text:?}");
        assert!(
            text.len() > TYPED.len() + 40,
            "{name}: only the first row came back: {text:?}"
        );
        assert!(
            !text.contains('\n'),
            "{name}: a wrapped row is not a new line: {text:?}"
        );
        assert!(
            name.starts_with("omp") || text.contains("release notes should say"),
            "{name}: the space a row broke at was lost: {text:?}"
        );
    }
}

/// Claude 2.1.311 draws a blank line in its box as an empty row between the two rules (#622). A
/// read that ended there lost the caret below it and published a message of two paragraphs as no
/// box at all.
#[test]
fn a_blank_line_inside_claudes_box_is_part_of_the_line() {
    let line = composed(&claude(), "claude-paragraphs").expect("nothing read");
    let text = format!("{TYPED}\n\nthen tag it");
    assert_eq!(line.text, text);
    assert_eq!(line.caret, text.chars().count());
}

/// `ctrl+a` puts the caret back at the input column with the operator's text still on the line.
/// A placeholder is drawn faint and the operator's words are not (#565), so the line is read
/// with the caret at its front — a reply box that took it for empty would type in front of it.
/// omp paints no placeholder and keeps its own reader, which still says nothing here.
#[test]
fn a_caret_sent_home_is_the_line_with_the_caret_at_its_front() {
    for (adapter, name) in [
        (&codex() as &dyn JournalAdapter, "codex-caret-at-home"),
        (&agy(), "agy-caret-at-home"),
    ] {
        let line = composed(adapter, name).unwrap_or_else(|| panic!("{name}: nothing read"));
        assert!(line.text.starts_with(TYPED), "{name}: {line:?}");
        assert_eq!(line.caret, 0, "{name}");
    }
    assert_eq!(read(&omp(), "omp-caret-at-home"), None);
}

/// The keys a reply box types with are the node's, like the clearing key: measured per harness
/// (#564), and absent where nobody has measured them — omp's box is read and never typed into.
/// Claude and Codex draw a pasted picture as one `[Image #n]` the keys step over whole (#620), and
/// take a paste typed at the node's pace (#666).
#[test]
fn a_harness_carries_the_keys_measured_to_edit_its_box_and_omp_carries_none() {
    let images = EditKeys {
        images: true,
        paced: true,
        ..EDIT_KEYS
    };
    assert_eq!(composed(&claude(), "claude-typed").unwrap().keys, Some(images));
    assert_eq!(composed(&codex(), "codex-typed").unwrap().keys, Some(images));
    assert_eq!(composed(&agy(), "agy-typed").unwrap().keys, Some(EDIT_KEYS));
    assert_eq!(
        composed(&agy(), "agy-typed")
            .unwrap()
            .keys
            .map(|k| (k.images, k.paced)),
        Some((false, false))
    );
    assert_eq!(composed(&omp(), "omp-typed").unwrap().keys, None);
}

/// The clearing keystroke is a per-harness measurement, and the three disagree: one `ctrl+u` takes
/// the whole of Codex's and agy's buffer but only one *visual row* of Claude's, and `ctrl+c` takes
/// the whole of Claude's and Codex's while agy answers it by arming an exit. A single key for all
/// three would delete part of somebody's sentence on one harness and quit the agent on another.
#[test]
fn each_harness_carries_the_keystroke_measured_to_clear_its_own_composer() {
    assert_eq!(composed(&claude(), "claude-typed").unwrap().clear, Some("\u{3}"));
    assert_eq!(composed(&codex(), "codex-typed").unwrap().clear, Some("\u{15}"));
    assert_eq!(composed(&agy(), "agy-typed").unwrap().clear, Some("\u{15}"));
}

/// **A menu is opened by the same marker the composer is**, and its second option is indented
/// exactly like a wrapped continuation: Codex asks whether to trust a directory as `› 1. Yes,
/// continue` over `  2. No, quit`, so a walk that gathered rows without asking where the caret was
/// would publish the harness's own dialog as a sentence the operator had typed — and then offer to
/// clear it. The caret is nowhere near either row, and that is the whole of the answer.
#[test]
fn a_menu_the_harness_is_asking_about_is_never_read_as_the_operators_line() {
    assert_eq!(read(&codex(), "codex-trust-menu"), None);
    assert_eq!(read(&agy(), "agy-trust-menu"), None);
}

/// A pane whose screen has nothing that opens a composer — a shell, a pager, a harness nobody has
/// probed — says nothing rather than offering the last line it happened to find.
#[test]
fn a_screen_with_no_composer_on_it_reports_nothing() {
    let rows = [
        "$ ls -la",
        "total 4",
        "drwxr-xr-x 2 dbrain dbrain 4096 Aug 29 00:00 .",
    ];
    let caret = Caret { col: 8, row: 0 };
    let frame = Frame {
        cols: 95,
        faint_after_caret: false,
    };
    assert!(claude().composer().unwrap()(&rows, caret, frame).is_none());
    assert!(codex().composer().unwrap()(&rows, caret, frame).is_none());
    assert!(agy().composer().unwrap()(&rows, caret, frame).is_none());
}

/// The same rule `FacetFeed` follows: a conversation is polled several times a second and a desk
/// line moves when somebody types, so an unchanged composer is not a frame. The first look at an
/// empty one is silence too, and may be a frame being drawn.
#[test]
fn an_unchanged_composer_is_not_a_frame_and_an_empty_one_opens_in_silence() {
    let mut feed = ComposerFeed::default();
    assert_eq!(feed.moved(None), None);
    assert_eq!(feed.moved(Some(said(TYPED))), Some(Some(said(TYPED))));
    assert_eq!(feed.moved(Some(said(TYPED))), None);
    assert_eq!(
        feed.moved(Some(said("push the branch"))),
        Some(Some(said("push the branch")))
    );
    let gone: Vec<_> = (0..GONE_AFTER).map(|_| feed.moved(None)).collect();
    assert_eq!(gone.last(), Some(&Some(None)));
    assert_eq!(feed.moved(None), None);
}

/// **A box missing from one reading is a redraw, not a box that has gone** (#552: Claude's caret
/// is off its composer for the frame it repaints in). Published, it told the reply box the pane
/// had no line, and the next Send typed the whole message again on top of the copy the mirror
/// had already typed.
#[test]
fn a_composer_missing_from_a_reading_or_two_is_not_published_as_gone() {
    let mut feed = ComposerFeed::default();
    assert_eq!(feed.moved(Some(said(TYPED))), Some(Some(said(TYPED))));
    for _ in 1..GONE_AFTER {
        assert_eq!(feed.moved(None), None);
    }
    assert_eq!(feed.moved(Some(said(TYPED))), None);
    for _ in 1..GONE_AFTER {
        assert_eq!(feed.moved(None), None);
    }
    assert_eq!(feed.moved(None), Some(None));
}

/// A client may hold a line from before it was away.
#[test]
fn a_composer_missing_from_the_first_reading_on_is_published_as_gone_once() {
    let mut feed = ComposerFeed::default();
    for _ in 1..GONE_AFTER {
        assert_eq!(feed.moved(None), None);
    }
    assert_eq!(feed.moved(None), Some(None));
    assert_eq!(feed.moved(None), None);
}

/// A pane whose agent is quit and a different one started in its place can be left holding the
/// same half-sentence — and the key that empties the box is not the same key. `ctrl+u` clears
/// Codex's whole buffer and only one visual row of Claude's, and `ctrl+c` clears Claude's and arms
/// an **exit** on agy, so a client left holding the previous harness's key would either mangle the
/// line or quit the session. The words being unchanged is not the composer being unchanged.
#[test]
fn the_same_words_under_a_different_harness_is_a_different_key_and_is_published() {
    let mut feed = ComposerFeed::default();
    assert_eq!(feed.moved(Some(said(TYPED))), Some(Some(said(TYPED))));
    let elsewhere = Composed {
        clear: Some("\u{15}"),
        ..said(TYPED)
    };
    assert_eq!(feed.moved(Some(elsewhere.clone())), Some(Some(elsewhere)));
}

fn said(text: &str) -> Composed {
    Composed {
        text: text.to_string(),
        caret: text.chars().count(),
        clear: Some("\u{3}"),
        keys: Some(EDIT_KEYS),
    }
}

/// Whether the harness is reading its keys yet, which is not the same question as what the box
/// holds: an empty composer and one the operator has typed into are both a harness that will take
/// a reply, and a `claude` that has painted its banner and not yet its box is one that will not.
/// Measured on 2.1.268 (`research/probe/submit-while-booting.py`): a reply sent before the box was
/// drawn was held or lost every time, and one sent the frame after it submitted every time.
#[test]
fn a_harness_is_listening_once_its_composer_is_drawn_with_the_caret_in_it() {
    let listening = claude().listening().expect("claude's box is measured");
    for name in ["claude-empty", "claude-typed"] {
        let (body, caret) = capture(name);
        let rows: Vec<&str> = body.lines().collect();
        assert!(
            listening(&rows, caret),
            "{name}: a drawn composer read as a harness still booting"
        );
    }

    let launching = ["$ claude", ""];
    assert!(
        !listening(&launching, Caret { col: 0, row: 1 }),
        "a shell line is not a composer"
    );

    let banner = [
        " \u{2590}\u{259b}\u{2588}\u{2588}\u{2588}\u{259c}\u{258c}   Claude Code v2.1.268",
        "\u{259d}\u{259c}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{259b}\u{2598}  Haiku 4.5",
        "",
    ];
    assert!(
        !listening(&banner, Caret { col: 0, row: 2 }),
        "a banner with no box under it is still booting"
    );

    let (body, caret) = capture("claude-empty");
    let rows: Vec<&str> = body.lines().collect();
    let elsewhere = Caret {
        col: 0,
        row: caret.row.saturating_sub(5),
    };
    assert!(
        !listening(&rows, elsewhere),
        "a box the caret is not in is not the one taking keys"
    );
}

/// A harness nobody has measured booting is not guessed at: no reader, so nothing is held for it.
#[test]
fn only_a_harness_measured_booting_says_whether_it_is_listening() {
    assert!(codex().listening().is_none());
    assert!(agy().listening().is_none());
    assert!(omp().listening().is_none());
}

/// **Every row break Claude draws, read back as the key that made it** (#662). Each line of the
/// fixture is a real composer after a run of keys: prose and words no row can hold (a path, a
/// URL, an identifier, a run of one letter) at 60, 77, 95 and 121 columns, and two sentences
/// captured after every key. A row filled to its last column, the row under one, and a word cut
/// across rows are the breaks a rule about widths read as a space or a newline nobody typed.
#[test]
fn every_row_break_in_claudes_box_reads_back_as_what_was_typed() {
    let path = common::fixtures()
        .join("composer")
        .join("claude-typed-rows.jsonl");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut wrong = Vec::new();
    for line in text.lines() {
        let shot: serde_json::Value = serde_json::from_str(line).expect("a capture");
        let rows: Vec<&str> = shot["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row.as_str().expect("a row"))
            .collect();
        let at = |i: usize| shot["caret"][i].as_u64().expect("caret") as u16;
        let frame = Frame {
            cols: shot["cols"].as_u64().expect("cols") as u16,
            faint_after_caret: false,
        };
        let typed = shot["typed"].as_str().expect("typed");
        let read = claude().composer().expect("a reader")(
            &rows,
            Caret {
                col: at(0),
                row: at(1),
            },
            frame,
        );
        let got = read.map(|c| (c.text, c.caret));
        if got != Some((typed.to_string(), typed.chars().count())) {
            wrong.push(format!("{} columns: typed {typed:?}, read {got:?}", frame.cols));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} misread:\n{}",
        wrong.len(),
        text.lines().count(),
        wrong.join("\n")
    );
}

/// **A box taller than the harness lets it grow scrolls inside itself** (#666): Claude and Codex
/// keep the caret's end in view and draw the start of the message off the top, Claude with no mark
/// of it and Codex with a `↑` at the end of a row, which is the box's scroll mark and none of the
/// operator's words. The reading is the end of the message, word for word; with the start of a
/// paragraph out of sight, a newline is not always told from a wrap. Captured at the node's pace by
/// `research/probe/mirror/clipped-box.py`.
#[test]
fn a_box_scrolled_past_its_top_reads_as_the_last_words_of_its_message() {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let typed = words(
        &std::fs::read_to_string(common::fixtures().join("composer").join("clipped-typed.txt")).unwrap(),
    );
    for (adapter, name) in [
        (&claude() as &dyn JournalAdapter, "claude-clipped"),
        (&codex(), "codex-clipped"),
    ] {
        let text = words(&read(adapter, name).unwrap_or_else(|| panic!("{name}: no reading")));
        assert!(
            text.len() > 1000 && text.len() < typed.len(),
            "{name}: read {} of {}",
            text.len(),
            typed.len()
        );
        let tail = (0..=text.len())
            .find(|&i| text.is_char_boundary(i) && typed.ends_with(&text[i..]))
            .unwrap();
        assert_eq!(
            tail,
            0,
            "{name}: before the last {} words read: {:?}",
            text.len() - tail,
            &text[tail.saturating_sub(60)..tail]
        );
    }
}
