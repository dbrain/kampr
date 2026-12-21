//! docs/32: a program's kitty placeholder cells, drawn only as this client's own terminal can.

use super::images::{KITTY, Node, PANE, Reply, SIXEL, bitmap, png};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use image::{DynamicImage, GenericImageView, RgbaImage};
use kampr_core::placeholder::attachment_id;
use kampr_core::placeholder::{BASE, Slot, ink, marks, rgb_id};
use kampr_term::{Cell, CellAttrs, Color};
use kampr_tui::graphics::{Graphics, Seen, crop, scan};
use kampr_tui::image::{Caps, Images};
use kampr_tui::render::fit::Pan;
use kampr_tui::render::grid::Grid;
use kampr_tui::theme::PHOSPHOR;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use ratatui::widgets::Widget;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CLAUDE: u32 = 7_763_368;
const OTHER: &str = "01JNODE/w3:p9";

fn text(s: &str) -> Vec<Cell> {
    s.chars()
        .map(|ch| Cell {
            ch,
            fg: Color::Default,
            bg: Color::Default,
            attrs: CellAttrs::default(),
            link: None,
            marks: None,
        })
        .collect()
}

fn placeholder(image: u32, row: u16, col: Option<u16>) -> Cell {
    let ((r, g, b), _) = ink(image);
    let all = marks(image, row, col.unwrap_or(0)).expect("in the table");
    let kept: String = match col {
        Some(_) => all,
        None => all.chars().take(1).chain(all.chars().skip(2)).collect(),
    };
    Cell {
        ch: BASE,
        fg: Color::Rgb(r, g, b),
        marks: Some(Arc::new(kept)),
        ..text("x").remove(0)
    }
}

/// Claude Code's box: every cell carries both marks. `explicit: false` drops the column mark
/// from all but each row's first cell, which kitty reads as the left cell's column plus one.
fn boxed(image: u32, at: u16, cols: u16, rows: u16, explicit: bool) -> Vec<Vec<Cell>> {
    (0..rows)
        .map(|row| {
            let mut line = text(&" ".repeat(at as usize));
            line.extend((0..cols).map(|col| placeholder(image, row, (explicit || col == 0).then_some(col))));
            line.extend(text("  tail"));
            line
        })
        .collect()
}

fn seen(found: &[Seen]) -> Vec<(u16, u16, u16, u16)> {
    found
        .iter()
        .map(|s| (s.at.x, s.at.y, s.slot.row, s.slot.col))
        .collect()
}

#[test]
fn placeholder_cells_are_found_where_they_are_drawn_however_the_pane_is_panned() {
    let explicit = boxed(CLAUDE, 2, 17, 8, true);
    let implicit = boxed(CLAUDE, 2, 17, 8, false);
    let area = Rect::new(10, 5, 30, 4);
    let cases = [
        ("unpanned", &explicit, Pan::default(), (12, 5, 0, 0), 17 * 4),
        (
            "panned past the box's start",
            &explicit,
            Pan { col: 5, row: 0 },
            (10, 5, 0, 3),
            14 * 4,
        ),
        (
            "implicit columns continue from cells panned off",
            &implicit,
            Pan { col: 5, row: 0 },
            (10, 5, 0, 3),
            14 * 4,
        ),
        (
            "scrolled down three rows",
            &explicit,
            Pan { col: 0, row: 3 },
            (12, 5, 3, 0),
            17 * 4,
        ),
    ];
    for (name, rows, pan, first, count) in cases {
        let found = scan(rows, pan, area);
        assert_eq!(found.len(), count, "{name}");
        assert_eq!(seen(&found)[0], first, "{name}");
        assert!(found.iter().all(|s| s.slot.image == CLAUDE), "{name}");
        assert!(
            found.iter().all(|s| area.contains(s.at)),
            "{name}: only what is on screen"
        );
    }
    let implicit_slots: Vec<Slot> = scan(&implicit, Pan::default(), area)
        .iter()
        .map(|s| s.slot)
        .collect();
    let explicit_slots: Vec<Slot> = scan(&explicit, Pan::default(), area)
        .iter()
        .map(|s| s.slot)
        .collect();
    assert_eq!(implicit_slots, explicit_slots, "kitty's continuation rule");
}

fn draw_grid(rows: &[Vec<Cell>], area: Rect) -> Buffer {
    let mut buf = Buffer::empty(area);
    Grid {
        base: 0,
        selected: None,
        rows,
        pan: Pan::default(),
        theme: &PHOSPHOR,
    }
    .render(area, &mut buf);
    buf
}

fn glyphs(buf: &Buffer) -> usize {
    buf.content().iter().filter(|c| c.symbol().contains(BASE)).count()
}

#[test]
fn the_grid_never_prints_the_private_use_glyph() {
    let indexed = vec![vec![Cell {
        fg: Color::Indexed(7),
        ..placeholder(7, 0, Some(0))
    }]];
    for (name, rows) in [
        ("rgb ids with both marks", boxed(CLAUDE, 1, 3, 2, true)),
        ("implicit columns", boxed(CLAUDE, 1, 3, 2, false)),
        ("an indexed id", indexed),
    ] {
        let buf = draw_grid(&rows, Rect::new(0, 0, 12, 2));
        assert_eq!(glyphs(&buf), 0, "{name}");
        assert_eq!(
            buf[(1, 0)].symbol(),
            " ",
            "{name}: blank until a picture is there"
        );
    }
}

fn halves(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |x, _| match x < width / 2 {
        true => image::Rgba([255, 0, 0, 255]),
        false => image::Rgba([0, 0, 255, 255]),
    }))
}

#[test]
fn a_cell_shows_the_part_of_the_fitted_and_centred_picture_under_it() {
    // 400x300 into 4x2 cells of 10x20 px: a 40x40 box, the picture 40x30 at y 5..35.
    let source = halves(400, 300);
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let clear = [0, 0, 0, 0];
    let cases = [
        (
            "top row, left cell",
            Rect::new(0, 0, 1, 1),
            (10, 20),
            [(0, 0, clear), (5, 10, red)],
        ),
        (
            "top row, right cell",
            Rect::new(3, 0, 1, 1),
            (10, 20),
            [(9, 4, clear), (9, 5, blue)],
        ),
        (
            "bottom row, all",
            Rect::new(0, 1, 4, 1),
            (40, 20),
            [(0, 14, red), (39, 15, clear)],
        ),
    ];
    for (name, region, size, pixels) in cases {
        let part = crop(&source, (4, 2), (10, 20), region);
        assert_eq!(part.dimensions(), size, "{name}");
        for (x, y, want) in pixels {
            assert_eq!(part.get_pixel(x, y).0, want, "{name} at {x},{y}");
        }
    }
}

fn png_node_route(path: &str) -> Reply {
    match path.ends_with(&attachment_id(CLAUDE)) {
        true => Reply::ok("image/png", png(&bitmap(34, 16, [9, 9, 9, 255]))).with_cells(17, 8),
        false => Reply::refused(404, "no such attachment"),
    }
}

struct Frame {
    buf: Buffer,
    out: Vec<u8>,
}

fn frame(graphics: &mut Graphics, images: &mut Images, pane: &str, rows: &[Vec<Cell>], pan: Pan) -> Frame {
    let screen = Rect::new(0, 0, 40, 20);
    let mut buf = Buffer::empty(screen);
    let area = Rect::new(0, 0, 30, 10);
    Grid {
        base: 0,
        selected: None,
        rows,
        pan,
        theme: &PHOSPHOR,
    }
    .render(area, &mut buf);
    graphics.begin();
    graphics.draw(&mut buf, images, pane, rows, pan, area);
    let mut out = Vec::new();
    graphics.flush(&mut out).expect("a vec takes bytes");
    Frame { buf, out }
}

/// Frames until `ready` says the picture has landed, collecting every byte written meanwhile.
async fn until(
    graphics: &mut Graphics,
    images: &mut Images,
    pane: &str,
    rows: &[Vec<Cell>],
    pan: Pan,
    ready: impl Fn(&Frame) -> bool,
) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut written = Vec::new();
    loop {
        let mut drawn = frame(graphics, images, pane, rows, pan);
        assert!(
            glyphs(&drawn.buf) == 0 || ready(&drawn),
            "the glyph is never printed before its picture is there"
        );
        written.extend_from_slice(&drawn.out);
        if ready(&drawn) || Instant::now() > deadline {
            drawn.out = written;
            return drawn;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn local(buf: &Buffer, x: u16, y: u16) -> Option<u32> {
    match buf[(x, y)].fg {
        ratatui::style::Color::Rgb(r, g, b) if buf[(x, y)].symbol().starts_with(BASE) => {
            Some(rgb_id(r, g, b))
        }
        _ => None,
    }
}

fn kitty_images(node: &Node) -> Images {
    node.images(KITTY, Some("ghostty 1.3.1"))
}

#[test]
fn a_graphic_id_is_the_journals_img_form() {
    let decoded = URL_SAFE_NO_PAD
        .decode(attachment_id(CLAUDE))
        .expect("base64url, no padding");
    assert_eq!(String::from_utf8(decoded).expect("utf8"), "img\u{1f}7763368");
}

#[tokio::test]
async fn a_kitty_terminal_is_sent_the_picture_once_under_an_id_of_its_own() {
    let node = Node::start(png_node_route).await;
    let mut images = kitty_images(&node);
    let mut graphics = Graphics::default();
    let rows = boxed(CLAUDE, 2, 17, 8, true);
    let landed = until(&mut graphics, &mut images, PANE, &rows, Pan::default(), |f| {
        local(&f.buf, 2, 0).is_some()
    })
    .await;

    assert_eq!(
        node.asked(),
        vec![format!("/api/attachment/{PANE}/{}", attachment_id(CLAUDE))]
    );
    let id = local(&landed.buf, 2, 0).expect("the cells name the picture");
    assert!(id < 1 << 24, "no third mark to carry");
    for row in 0..8u16 {
        for col in 0..17u16 {
            let cell = &landed.buf[(2 + col, row)];
            let want = format!("{BASE}{}", marks(id, row, col).expect("in the table"));
            assert_eq!(
                cell.symbol(),
                want,
                "every cell says its own row and column, whatever the pan"
            );
            assert_eq!(local(&landed.buf, 2 + col, row), Some(id));
        }
    }
    let written = String::from_utf8(landed.out).expect("kitty's escape is ascii");
    let head = format!("\x1b_Ga=T,U=1,f=100,q=2,i={id},c=17,r=8,");
    assert_eq!(
        written.matches(&head).count(),
        1,
        "{}",
        &written[..80.min(written.len())]
    );
    let payload: String = written
        .split("\x1b\\")
        .filter_map(|chunk| chunk.split_once(';').map(|(_, data)| data))
        .collect();
    assert_eq!(
        STANDARD.decode(payload).expect("base64"),
        png(&bitmap(34, 16, [9, 9, 9, 255])),
        "the PNG goes to the terminal as it came"
    );

    let again = frame(&mut graphics, &mut images, PANE, &rows, Pan::default());
    assert!(again.out.is_empty(), "a picture already sent is not sent again");
    assert_eq!(local(&again.buf, 2, 0), Some(id));

    let other = until(&mut graphics, &mut images, OTHER, &rows, Pan::default(), |f| {
        local(&f.buf, 2, 0).is_some()
    })
    .await;
    let theirs = local(&other.buf, 2, 0).expect("the other pane's copy");
    assert_ne!(theirs, id, "two panes' pictures never share this terminal's id");

    graphics.reset(PANE, &mut images);
    let mut freed = Vec::new();
    graphics.flush(&mut freed).expect("a vec takes bytes");
    assert!(freed.is_empty(), "a reset repaints the cells, not the pictures");
    let back = frame(&mut graphics, &mut images, PANE, &rows, Pan::default());
    assert!(
        back.out.is_empty(),
        "a picture this terminal holds is not sent again for a reset"
    );
    assert_eq!(local(&back.buf, 2, 0), Some(id));
    assert_eq!(
        node.asked().len(),
        2,
        "from what this client holds, not fetched again"
    );

    graphics.release();
    let mut gone = Vec::new();
    graphics.flush(&mut gone).expect("a vec takes bytes");
    let gone = String::from_utf8(gone).expect("ascii");
    for freed in [id, theirs] {
        assert!(
            gone.contains(&format!("\x1b_Ga=d,d=I,i={freed},q=2\x1b\\")),
            "{gone:?}"
        );
    }
}

#[tokio::test]
async fn a_picture_that_is_gone_is_not_asked_for_again_until_the_next_reset() {
    let node = Node::start(|_| Reply::refused(404, "no such attachment")).await;
    let mut images = kitty_images(&node);
    let mut graphics = Graphics::default();
    let rows = boxed(CLAUDE, 2, 17, 8, true);
    for _ in 0..10 {
        let drawn = frame(&mut graphics, &mut images, PANE, &rows, Pan::default());
        assert_eq!(glyphs(&drawn.buf), 0);
        assert!(drawn.out.is_empty());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(node.asked().len(), 1);
    graphics.reset(PANE, &mut images);
    frame(&mut graphics, &mut images, PANE, &rows, Pan::default());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(node.asked().len(), 2, "a reset is when it may be back");
}

#[tokio::test]
async fn a_terminal_that_draws_no_pictures_shows_blank_cells_and_asks_for_nothing() {
    let node = Node::start(png_node_route).await;
    let mut images = node.images(Caps::default(), Some("xterm(390)"));
    let mut graphics = Graphics::default();
    let rows = boxed(CLAUDE, 2, 17, 8, true);
    for _ in 0..5 {
        let drawn = frame(&mut graphics, &mut images, PANE, &rows, Pan::default());
        assert_eq!(glyphs(&drawn.buf), 0);
        assert_eq!(drawn.buf[(2, 0)].symbol(), " ");
        assert!(drawn.out.is_empty());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        node.asked().is_empty(),
        "nothing to draw it with, so nothing to fetch"
    );
}

#[tokio::test]
async fn an_inline_terminal_draws_the_visible_part_of_each_box_over_cells_it_skips() {
    let cases: [(&str, Caps, Option<&str>, &str); 2] = [
        ("sixel", SIXEL, Some("Konsole 26.04.3"), "\"1;1;40;40"),
        (
            "iterm2",
            Caps::default(),
            Some("WezTerm 20240203"),
            "width=4;height=2;",
        ),
    ];
    for (name, caps, host, sized) in cases {
        let node = Node::start(|_| {
            Reply::ok("image/png", png(&bitmap(40, 80, [17, 200, 90, 255]))).with_cells(4, 4)
        })
        .await;
        let mut images = node.images(caps, host);
        let mut graphics = Graphics::default();
        let rows = boxed(CLAUDE, 1, 4, 4, true);
        let scrolled = Pan { col: 0, row: 2 };
        let skipped = |f: &Frame| f.buf[(1, 0)].diff_option == CellDiffOption::Skip;
        let drawn = until(&mut graphics, &mut images, PANE, &rows, scrolled, skipped).await;
        assert!(skipped(&drawn), "{name}: never drawn");
        assert!(!graphics.end(), "{name}: nothing went stale");
        for y in 0..2 {
            for x in 1..5 {
                assert_eq!(
                    drawn.buf[(x, y)].diff_option,
                    CellDiffOption::Skip,
                    "{name} at {x},{y}"
                );
            }
        }
        assert_eq!(
            drawn.buf[(1, 2)].diff_option,
            CellDiffOption::None,
            "{name}: the box ends where the pane does"
        );
        let written = String::from_utf8_lossy(&drawn.out).to_string();
        assert!(
            written.starts_with("\x1b7\x1b[1;2H"),
            "{name}: placed at the box's first visible cell"
        );
        assert!(
            written.contains(sized),
            "{name}: only the two visible rows: {}",
            &written[..80.min(written.len())]
        );

        let steady = frame(&mut graphics, &mut images, PANE, &rows, scrolled);
        assert!(
            steady.out.is_empty(),
            "{name}: pixels still there are not sent again"
        );
        assert!(!graphics.end());

        frame(&mut graphics, &mut images, PANE, &rows, Pan { col: 0, row: 1 });
        assert!(
            graphics.end(),
            "{name}: a box that moved leaves pixels only a wipe takes down"
        );
        graphics.clear();
        let redrawn = frame(&mut graphics, &mut images, PANE, &rows, Pan { col: 0, row: 1 });
        assert!(!redrawn.out.is_empty(), "{name}: drawn again after the wipe");
        assert!(!graphics.end());
    }
}
