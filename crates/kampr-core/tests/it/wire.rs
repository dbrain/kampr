use kampr_core::provider::{AgentStatus, PaneInfo};
use kampr_core::wire::{Cursor, Encoder, HerdDelta, PaneEntry, ServerMsg};
use kampr_term::{Cell, CellAttrs, Color, RowDiff};
use serde_json::json;

fn cell(ch: char, fg: Color) -> Cell {
    Cell {
        ch,
        fg,
        ..Cell::default()
    }
}

fn marked(ch: char, marks: &str) -> Cell {
    Cell {
        ch,
        marks: Some(std::sync::Arc::new(marks.to_string())),
        ..Cell::default()
    }
}

fn row(n: u32, cells: Vec<Cell>) -> RowDiff {
    RowDiff { row: n, cells }
}

#[test]
fn identical_neighbours_collapse_into_one_run() {
    let mut enc = Encoder::new();
    let cells: Vec<Cell> = "hello".chars().map(|c| cell(c, Color::Default)).collect();
    let rows = enc.rows(&[row(0, cells)]);
    assert_eq!(rows[0].runs.len(), 1);
    assert_eq!(rows[0].runs[0].x, "hello");
    assert_eq!(rows[0].runs[0].s, 0, "the default pen is always style 0");
}

#[test]
fn a_style_change_starts_a_new_run() {
    let mut enc = Encoder::new();
    let mut cells: Vec<Cell> = "ab".chars().map(|c| cell(c, Color::Default)).collect();
    cells.push(cell('c', Color::Indexed(196)));
    cells.push(cell('d', Color::Indexed(196)));
    let rows = enc.rows(&[row(3, cells)]);
    assert_eq!(rows[0].row, 3);
    let runs = &rows[0].runs;
    assert_eq!(runs.len(), 2);
    assert_eq!((runs[0].s, runs[0].x.as_str()), (0, "ab"));
    assert_eq!((runs[1].s, runs[1].x.as_str()), (1, "cd"));
}

#[test]
fn styles_are_interned_once_per_connection_and_only_new_ones_are_sent() {
    let mut enc = Encoder::new();
    let red = cell('x', Color::Indexed(1));
    enc.rows(&[row(0, vec![red.clone()])]);
    let first = enc.take_styles().expect("style 1 is new");
    assert_eq!(first.from, 1);
    assert_eq!(first.styles.len(), 1);
    assert_eq!(first.styles[0].fg, Color::Indexed(1));

    enc.rows(&[row(1, vec![red])]);
    assert!(
        enc.take_styles().is_none(),
        "an already-sent style is never re-sent"
    );

    enc.rows(&[row(2, vec![cell('y', Color::Indexed(2))])]);
    let second = enc.take_styles().expect("style 2 is new");
    assert_eq!(second.from, 2);
    assert_eq!(second.styles.len(), 1);
}

#[test]
fn trailing_default_cells_are_dropped() {
    let mut enc = Encoder::new();
    let mut cells: Vec<Cell> = "hi".chars().map(|c| cell(c, Color::Default)).collect();
    cells.extend(std::iter::repeat_n(Cell::default(), 70));
    let rows = enc.rows(&[row(0, cells)]);
    assert_eq!(rows[0].runs.len(), 1);
    assert_eq!(rows[0].runs[0].x, "hi");
}

#[test]
fn a_trailing_run_with_a_background_survives_the_trim() {
    let mut enc = Encoder::new();
    let mut cells = vec![cell('a', Color::Default)];
    cells.extend(std::iter::repeat_n(
        Cell {
            ch: ' ',
            bg: Color::Indexed(4),
            ..Cell::default()
        },
        3,
    ));
    let rows = enc.rows(&[row(0, cells)]);
    assert_eq!(rows[0].runs.len(), 2, "a coloured background is not blank");
    assert_eq!(rows[0].runs[1].x, "   ");
}

#[test]
fn hyperlink_ids_split_runs_and_ride_along() {
    let mut enc = Encoder::new();
    let mut cells: Vec<Cell> = "go".chars().map(|c| cell(c, Color::Default)).collect();
    cells[0].link = Some(0);
    cells[1].link = Some(0);
    cells.push(Cell {
        ch: '!',
        ..Cell::default()
    });
    let rows = enc.rows(&[row(0, cells)]);
    assert_eq!(rows[0].runs.len(), 2);
    assert_eq!(rows[0].runs[0].l, Some(0));
    assert_eq!(rows[0].runs[1].l, None);
}

#[test]
fn attributes_are_part_of_the_style_key() {
    let mut enc = Encoder::new();
    let plain = Cell::default();
    let bold = Cell {
        attrs: CellAttrs {
            bold: true,
            ..CellAttrs::default()
        },
        ..Cell::default()
    };
    enc.rows(&[row(0, vec![plain, bold])]);
    let s = enc.take_styles().unwrap();
    assert_eq!(s.styles.len(), 1);
    assert!(s.styles[0].attrs.bold);
}

#[test]
fn grid_patch_serialises_to_the_documented_shape() {
    let mut enc = Encoder::new();
    let cells: Vec<Cell> = "ok".chars().map(|c| cell(c, Color::Default)).collect();
    let rows = enc.rows(&[row(9, cells)]);
    let msg = ServerMsg::GridPatch {
        pane: "01J/w3:p2".into(),
        rows,
        cursor: Cursor {
            col: 5,
            row: 10,
            visible: true,
        },
        links: Vec::new(),
    };
    let v = serde_json::to_value(&msg).unwrap();
    assert_eq!(v["t"], "grid.patch");
    assert_eq!(v["pane"], "01J/w3:p2");
    assert_eq!(v["rows"][0]["row"], 9);
    assert_eq!(v["rows"][0]["runs"][0]["s"], 0);
    assert_eq!(v["rows"][0]["runs"][0]["x"], "ok");
    assert!(
        v["rows"][0]["runs"][0].get("l").is_none(),
        "absent link id is omitted"
    );
    assert_eq!(v["cursor"]["col"], 5);
    assert!(v.get("links").is_none(), "an unchanged link table is omitted");
}

#[test]
fn styles_message_matches_the_documented_shape() {
    let mut enc = Encoder::new();
    enc.rows(&[row(
        0,
        vec![Cell {
            ch: 'x',
            fg: Color::Rgb(255, 120, 0),
            attrs: CellAttrs {
                bold: true,
                underline: true,
                ..CellAttrs::default()
            },
            ..Cell::default()
        }],
    )]);
    let v = serde_json::to_value(ServerMsg::Styles(enc.take_styles().unwrap())).unwrap();
    assert_eq!(v["t"], "styles");
    assert_eq!(v["from"], 1);
    assert_eq!(v["styles"][0]["fg"]["k"], "r");
    assert_eq!(v["styles"][0]["fg"]["v"], serde_json::json!([255, 120, 0]));
    assert_eq!(v["styles"][0]["bg"]["k"], "d");
    assert_eq!(v["styles"][0]["bold"], true);
    assert!(
        v["styles"][0].get("italic").is_none(),
        "false attributes are omitted"
    );
}

#[test]
fn run_length_encoding_is_far_smaller_than_per_cell_json() {
    let mut enc = Encoder::new();
    let diffs: Vec<RowDiff> = (0..30)
        .map(|r| {
            let cells: Vec<Cell> = (0..74)
                .map(|c| cell(if c % 9 == 0 { 'x' } else { 'a' }, Color::Indexed((c / 9) as u8)))
                .collect();
            row(r, cells)
        })
        .collect();
    let per_cell = serde_json::to_string(&diffs).unwrap().len();
    let rows = enc.rows(&diffs);
    let runs = serde_json::to_string(&rows).unwrap().len();
    assert!(runs * 10 < per_cell, "run encoding {runs} vs per-cell {per_cell}");
}

#[test]
fn an_absolute_ring_index_beyond_sixteen_bits_survives_the_wire() {
    let mut enc = Encoder::new();
    let rows = enc.rows(&[RowDiff {
        row: 200_000,
        cells: vec![cell('x', Color::Default)],
    }]);
    let v = serde_json::to_value(ServerMsg::Scrollback {
        pane: "01J/w3:p2".into(),
        from_top: 200_000,
        rows,
        total_rows: 200_001,
        complete: false,
        capped: true,
        era: 0,
    })
    .unwrap();
    assert_eq!(v["rows"][0]["row"], 200_000);
    assert_eq!(v["capped"], true);
    assert_eq!(v["complete"], false);
}

#[test]
fn a_herd_patch_carries_the_same_shape_as_herd() {
    let pane = PaneEntry::new(
        "01J",
        &PaneInfo {
            pane_id: "w3:p2".into(),
            cols: Some(74),
            rows: 30,
            agent_status: AgentStatus::Blocked,
            ..PaneInfo::default()
        },
        false,
    );
    let v = serde_json::to_value(ServerMsg::HerdPatch {
        added: HerdDelta::default(),
        changed: HerdDelta::panes(vec![pane]),
        removed_ids: vec!["01J/w3:p9".into()],
    })
    .unwrap();
    assert_eq!(v["t"], "herd.patch");
    assert!(
        v.get("added").is_none(),
        "an empty delta is omitted, not sent as []"
    );
    assert_eq!(v["changed"]["panes"][0]["id"], "01J/w3:p2");
    assert_eq!(v["changed"]["panes"][0]["agent_status"], "blocked");
    assert_eq!(v["removed_ids"][0], "01J/w3:p9");
}

/// Two people can type into one pane with no sign of each other. `watchers` is how a client says
/// so — and it is absent for nobody and for one, so the common case costs nothing on the wire and
/// a client can read "absent" as "just me".
#[test]
fn a_shared_pane_carries_a_watcher_count_and_a_solitary_one_does_not() {
    let info = PaneInfo {
        pane_id: "w3:p2".into(),
        rows: 30,
        ..PaneInfo::default()
    };
    let entry =
        |watchers| serde_json::to_value(PaneEntry::new("01J", &info, false).with_watchers(watchers)).unwrap();
    assert!(entry(0).get("watchers").is_none(), "{}", entry(0));
    assert!(entry(1).get("watchers").is_none(), "{}", entry(1));
    assert_eq!(entry(2)["watchers"], 2);
    assert_eq!(entry(7)["watchers"], 7);
}

/// A pane at its prompt has no job to name, and on a machine that sources ble.sh no pane ever
/// does (probe #297). So absent has to be *absent*: a client that reads `cmd` decides whether to
/// draw a section from whether the key is there, and `null` or `""` would draw an empty one on
/// every pane of the operator's own machine.
#[test]
fn a_pane_with_no_foreground_job_omits_the_field_rather_than_sending_an_empty_one() {
    let info = PaneInfo {
        pane_id: "w3:p2".into(),
        rows: 30,
        ..PaneInfo::default()
    };
    let quiet = serde_json::to_value(PaneEntry::new("01J", &info, false)).unwrap();
    assert!(quiet.get("cmd").is_none(), "{quiet}");
    assert!(quiet.get("argv").is_none(), "{quiet}");

    let busy = serde_json::to_value(PaneEntry::new(
        "01J",
        &PaneInfo {
            cmd: Some("cargo".into()),
            argv: Some("cargo test".into()),
            ..info
        },
        false,
    ))
    .unwrap();
    assert_eq!(busy["cmd"], "cargo");
    assert_eq!(busy["argv"], "cargo test");
}

/// A native session's facts ride only on a native pane, so a herdr pane's record is the one every
/// installed client already reads, byte for byte.
#[test]
fn a_native_pane_says_so_and_a_herdr_pane_carries_none_of_it() {
    use kampr_core::provider::{NativeExit, NativePane};
    let herdr = PaneInfo {
        pane_id: "w3:p2".into(),
        rows: 30,
        ..PaneInfo::default()
    };
    let plain = serde_json::to_value(PaneEntry::new("01J", &herdr, false)).unwrap();
    for field in [
        "provider",
        "session_id",
        "on_desk",
        "detached",
        "size_holder",
        "exited",
        "container",
    ] {
        assert!(plain.get(field).is_none(), "{field}: {plain}");
    }
    for (desk, exited, want) in [
        (
            None,
            None,
            json!({ "provider": "native", "session_id": "01k", "detached": true, "size_holder": "spawn" }),
        ),
        (
            Some("w1:p3"),
            Some(NativeExit {
                code: None,
                signal: Some(1),
            }),
            json!({ "provider": "native", "session_id": "01k", "on_desk": "w1:p3", "detached": false,
                    "size_holder": "spawn", "exited": { "signal": 1 } }),
        ),
    ] {
        let native = PaneInfo {
            pane_id: "n:01k".into(),
            native: Some(NativePane {
                session_id: "01k".into(),
                on_desk: desk.map(str::to_string),
                detached: desk.is_none(),
                size_holder: Some("spawn".into()),
                exited,
                program: None,
                unread: false,
                container: None,
            }),
            ..herdr.clone()
        };
        let entry = serde_json::to_value(PaneEntry::new("01J", &native, false)).unwrap();
        for (field, value) in want.as_object().unwrap() {
            assert_eq!(&entry[field], value, "{field}: {entry}");
        }
        assert_eq!(entry.get("on_desk").is_some(), desk.is_some(), "{entry}");
        assert_eq!(entry.get("exited").is_some(), exited.is_some(), "{entry}");
        assert!(entry.get("container").is_none(), "{entry}");
    }
    let shell = PaneInfo {
        pane_id: "n:01s".into(),
        native: Some(NativePane {
            session_id: "01s".into(),
            container: Some("kobbler-postgres-test-1".into()),
            ..NativePane::default()
        }),
        ..herdr
    };
    let entry = serde_json::to_value(PaneEntry::new("01J", &shell, false)).unwrap();
    assert_eq!(entry["container"], "kobbler-postgres-test-1", "{entry}");
}

/// Probe #223: a cell is a grapheme, so `x` alone can no longer say what is on the screen. The
/// marks ride in `m`, positionally, which leaves `x` one code point per cell — the row's width is
/// still `sum(codepoints(x) * w)` and a client that has never heard of `m` renders what it renders
/// today rather than a row shifted by every accent in it.
#[test]
fn a_run_carries_the_marks_its_cells_are_wearing() {
    let mut enc = kampr_core::wire::Encoder::new();
    let cells = vec![
        cell('r', Color::Default),
        marked('e', "\u{301}"),
        cell('s', Color::Default),
        marked('e', "\u{301}"),
    ];
    let rows = enc.rows(&[row(0, cells)]);
    let runs = &rows[0].runs;
    assert_eq!(runs.len(), 1, "a marked cell does not break the run");
    assert_eq!(runs[0].x, "rese", "x stays one code point per cell");
    assert_eq!(runs[0].m, ["", "\u{301}", "", "\u{301}"]);
    let v = serde_json::to_value(&runs[0]).unwrap();
    assert_eq!(v["m"], serde_json::json!(["", "\u{301}", "", "\u{301}"]));
}

#[test]
fn an_unmarked_run_omits_the_marks_field_entirely() {
    let mut enc = kampr_core::wire::Encoder::new();
    let rows = enc.rows(&[row(0, "hello".chars().map(|c| cell(c, Color::Default)).collect())]);
    let v = serde_json::to_value(&rows[0].runs[0]).unwrap();
    assert_eq!(
        v.get("m"),
        None,
        "the common cell wears nothing and costs nothing"
    );
}

#[test]
fn the_marks_list_stops_at_the_last_marked_cell() {
    let mut enc = kampr_core::wire::Encoder::new();
    let cells = vec![
        marked('e', "\u{301}"),
        cell('f', Color::Default),
        cell('g', Color::Default),
    ];
    let rows = enc.rows(&[row(0, cells)]);
    assert_eq!(rows[0].runs[0].m, ["\u{301}"], "trailing bare cells are implied");
}

/// The whole row of a wide cluster: the lead carries the marks, the tail carries nothing, and the
/// run says two columns per character so the columns still count.
#[test]
fn a_wide_cluster_declares_two_columns_and_carries_its_joiners() {
    let mut term = kampr_term::Emulator::new(20, 1);
    term.feed("ZZ\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}XY".as_bytes());
    let mut enc = kampr_core::wire::Encoder::new();
    let rows = enc.rows(&[row(0, term.grid().row(0).to_vec())]);
    let runs = &rows[0].runs;
    assert_eq!(runs[0].x, "ZZ");
    assert_eq!(runs[1].x, "\u{1F468}");
    assert_eq!(runs[1].w, 2);
    assert_eq!(runs[1].m, ["\u{200D}\u{1F469}\u{200D}\u{1F467}"]);
    assert_eq!(runs[2].x, "XY");
    let span: usize = runs.iter().map(|r| r.x.chars().count() * r.w as usize).sum();
    assert_eq!(
        span, 6,
        "the family still spends exactly the two columns herdr gave it"
    );
}

/// Style ids are stable for the life of a connection, so the table can never be evicted from —
/// which made it an unbounded per-connection allocation. A 24-bit gradient (`lolcat` on a stream,
/// an animated progress renderer) produces a new `(fg, bg, attrs)` triple per cell per frame, so
/// a long-lived socket watching one grew by thousands of pens a frame with no ceiling.
#[test]
fn a_true_colour_animation_cannot_grow_the_style_table_for_ever() {
    let mut enc = Encoder::new();
    let mut sent = 1usize;
    let mut named = Vec::new();
    for i in 0..40_000u32 {
        let fg = Color::Rgb((i >> 16) as u8, (i >> 8) as u8, i as u8);
        let runs = enc.rows(&[row(0, vec![cell('x', fg)])]);
        named.push(runs[0].runs[0].s);
        if let Some(styles) = enc.take_styles() {
            assert_eq!(styles.from as usize, sent);
            sent += styles.styles.len();
        }
    }
    assert!(sent <= 4096, "the table reached {sent} pens");
    assert!(
        named.iter().all(|id| (*id as usize) < sent),
        "a run named a pen the client was never told about"
    );
}

/// Past the ceiling a cell is drawn with the nearest pen the client already has, so a gradient
/// degrades in colour rather than in correctness. Falling back to the default pen for everything
/// would blank a whole animated pane.
#[test]
fn a_pen_past_the_ceiling_is_drawn_with_the_nearest_one_already_sent() {
    let mut enc = Encoder::new();
    for i in 0..40_000u32 {
        enc.rows(&[row(
            0,
            vec![cell('x', Color::Rgb((i >> 16) as u8, (i >> 8) as u8, i as u8))],
        )]);
    }
    let mut styles = vec![kampr_core::wire::Style::default()];
    while let Some(s) = enc.take_styles() {
        styles.extend(s.styles);
    }
    let runs = enc.rows(&[row(0, vec![cell('x', Color::Rgb(9, 9, 9))])]);
    let drawn = styles[runs[0].runs[0].s as usize].fg;
    assert!(
        matches!(drawn, Color::Rgb(r, g, b) if r < 64 && g < 64 && b < 64),
        "a near-black pen was drawn as {drawn:?}"
    );
}
