//! docs/32: a picture drawn with kitty's graphics protocol reaches the cells and the store.

use base64::Engine;
use kampr_core::placeholder::{self, Slot};
use kampr_native::{Change, Screen};
use kampr_term::{Color, Emulator};

fn png(width: u32, height: u32) -> String {
    let mut out = Vec::new();
    image::RgbImage::new(width, height)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out)
}

/// What Claude Code 2.1.353 wrote for an attached picture, with a smaller PNG.
fn claude_draws(image: u32) -> Vec<u8> {
    let b64 = png(64, 40);
    let (a, b) = b64.split_at(b64.len() / 2);
    let mut out =
        format!("\x1b_Ga=T,U=1,q=2,f=100,i={image},c=17,r=8,p=1,m=1;{a}\x1b\\\x1b_Gm=0,q=2;{b}\x1b\\");
    out.push_str(&format!(
        "\x1b_Ga=p,U=1,q=2,i={image},c=17,r=8,p=1\x1b\\\x1b[3;5H"
    ));
    let ((r, g, b), _) = placeholder::ink(image);
    out.push_str(&format!("\x1b[38;2;{r};{g};{b}m"));
    for row in 0..8u16 {
        for col in 0..17u16 {
            out.push(placeholder::BASE);
            out.push_str(&placeholder::marks(image, row, col).unwrap());
        }
        out.push_str("\r\n\x1b[4C");
    }
    out.push_str("\x1b[0m");
    out.into_bytes()
}

/// The slots the wire's emulator reads off the frame a client would be sent.
fn slots(screen: &Screen) -> Vec<(u16, u16, Slot)> {
    let (cols, rows) = screen.size();
    let mut term = Emulator::new(cols, rows);
    term.feed(&screen.frame_full());
    let mut found = Vec::new();
    for y in 0..rows {
        let mut left = None;
        for (x, cell) in term.grid().row(y).iter().enumerate() {
            let fg = match cell.fg {
                Color::Rgb(r, g, b) => placeholder::rgb_id(r, g, b),
                Color::Indexed(i) => u32::from(i),
                Color::Default => 0,
            };
            let marks = cell.marks.as_deref().map_or("", |m| m.as_str());
            left = placeholder::read(cell.ch, marks, fg, left);
            if let Some(slot) = left {
                found.push((y, x as u16, slot));
            }
        }
    }
    found
}

fn stored(changes: &[Change]) -> Vec<(u32, (u16, u16))> {
    changes
        .iter()
        .filter_map(|c| match c {
            Change::Stored { image, cells, .. } => Some((*image, *cells)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_picture_claude_code_draws_is_kept_and_its_cells_reach_the_wire() {
    for chunk in [usize::MAX, 4096, 977, 1] {
        let mut screen = Screen::new(80, 24, 0);
        let bytes = claude_draws(7_763_368);
        let mut changes = Vec::new();
        for piece in bytes.chunks(chunk.min(bytes.len())) {
            let fed = screen.feed(piece);
            assert!(fed.replies.is_empty(), "q=2 asks for no answer");
            changes.extend(fed.graphics);
        }
        assert_eq!(
            stored(&changes),
            vec![(7_763_368, (17, 8))],
            "fed {chunk} at a time"
        );
        let slots = slots(&screen);
        assert_eq!(slots.len(), 17 * 8, "fed {chunk} at a time");
        assert_eq!(
            slots[0],
            (
                2,
                4,
                Slot {
                    image: 7_763_368,
                    row: 0,
                    col: 0
                }
            )
        );
        assert_eq!(
            slots[17 * 8 - 1],
            (
                9,
                20,
                Slot {
                    image: 7_763_368,
                    row: 7,
                    col: 16
                }
            )
        );
    }
}

/// Row, column.
type At = (u16, u16);

#[test]
fn a_direct_placement_becomes_placeholder_cells_at_the_cursor() {
    let cases: [(&str, At, At); 3] = [
        ("a=T,f=100,i=9,c=3,r=2", (2, 5), (3, 8)),
        ("a=T,f=100,i=9,c=3,r=2,C=1", (2, 5), (2, 5)),
        ("a=T,f=100,i=9,c=3,r=2", (23, 5), (23, 8)),
    ];
    for (keys, (row, col), cursor) in cases {
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(format!("\x1b[{};{}H\x1b[31m", row + 1, col + 1).as_bytes());
        let fed = screen.feed(format!("\x1b_G{keys};{}\x1b\\", png(8, 8)).as_bytes());
        assert_eq!(stored(&fed.graphics), vec![(9, (3, 2))], "{keys}");
        let (derived, _) = ids(&fed.graphics);
        assert_eq!(derived.len(), 1, "{keys}");
        let (image, from, crop, cells) = derived[0];
        assert_eq!((from, crop, cells), (9, None, (3, 2)), "{keys}");
        let slots = slots(&screen);
        let top = if row == 23 { 22 } else { row };
        let want: Vec<_> = (0..2)
            .flat_map(|r| {
                (0..3).map(move |c| {
                    (
                        top + r,
                        col + c,
                        Slot {
                            image,
                            row: r,
                            col: c,
                        },
                    )
                })
            })
            .collect();
        assert_eq!(slots, want, "{keys}");
        screen.feed(b"x");
        let (cols, rows) = screen.size();
        let mut term = Emulator::new(cols, rows);
        term.feed(&screen.frame_full());
        let x = term.grid().cell(cursor.1, cursor.0).unwrap();
        assert_eq!(
            (x.ch, x.fg),
            ('x', Color::Indexed(1)),
            "{keys}: the pen is the program's again"
        );
    }
}

/// A derived picture: its id, the one it shows, the crop, the box.
type Derived = (u32, u32, Option<[u32; 4]>, (u16, u16));

fn ids(changes: &[Change]) -> (Vec<Derived>, Vec<u32>) {
    let mut derived = Vec::new();
    let mut freed = Vec::new();
    for change in changes {
        match change {
            Change::Derived {
                image,
                from,
                crop,
                cells,
            } => derived.push((*image, *from, *crop, *cells)),
            Change::Freed(image) => freed.push(*image),
            _ => {}
        }
    }
    (derived, freed)
}

/// kitty keeps one picture and draws it at each place it is put, cropped or at another size, and a
/// lowercase delete takes the placements away but keeps the picture to put again.
#[test]
fn each_direct_placement_is_its_own_picture_and_a_lowercase_delete_keeps_the_one_sent() {
    let mut screen = Screen::new(40, 12, 0);
    screen.feed(format!("\x1b_Ga=t,f=100,i=9;{}\x1b\\", png(32, 32)).as_bytes());
    let mut placed = Vec::new();
    for (at, keys, crop, cells) in [
        ("1;1", "c=4,r=2", None, (4, 2)),
        ("5;1", "c=2,r=1", None, (2, 1)),
        ("8;1", "x=8,y=0,w=32,h=32", Some([8, 0, 32, 32]), (2, 1)),
    ] {
        let fed = screen.feed(format!("\x1b[{at}H\x1b_Ga=p,i=9,{keys}\x1b\\").as_bytes());
        let (derived, freed) = ids(&fed.graphics);
        assert_eq!(derived.len(), 1, "{keys}: {:?}", fed.graphics);
        let (image, from, got_crop, got_cells) = derived[0];
        assert_eq!((from, got_crop, got_cells), (9, crop, cells), "{keys}");
        assert!(
            freed.is_empty() && image != 9 && !placed.contains(&image),
            "{keys}"
        );
        placed.push(image);
    }
    let shown: Vec<u32> = slots(&screen).iter().map(|s| s.2.image).collect();
    assert_eq!(shown.len(), 4 * 2 + 2 + 2);
    assert!(placed.iter().all(|p| shown.contains(p)), "{shown:?}");

    let hidden = screen.feed(b"\x1b_Ga=d,d=i,i=9\x1b\\");
    let (_, mut freed) = ids(&hidden.graphics);
    freed.sort_unstable();
    placed.sort_unstable();
    assert_eq!(freed, placed, "the placements go, the picture stays");
    assert!(slots(&screen).is_empty(), "and nothing is left on the screen");

    let again = screen.feed(b"\x1b[1;1H\x1b_Ga=p,i=9,c=1,r=1\x1b\\");
    let (derived, _) = ids(&again.graphics);
    assert_eq!(derived.len(), 1, "{:?}", String::from_utf8_lossy(&again.replies));
    let gone = screen.feed(b"\x1b_Ga=d,d=I,i=9\x1b\\");
    let (_, mut freed) = ids(&gone.graphics);
    freed.sort_unstable();
    let mut want = vec![9, derived[0].0];
    want.sort_unstable();
    assert_eq!(freed, want);
}

#[test]
fn a_picture_is_never_found_as_text() {
    let mut screen = Screen::new(30, 24, 100);
    screen.feed(b"left");
    screen.feed(&claude_draws(5));
    screen.feed(b"\x1b[3;1Hbefore\x1b[3;24Hafter");
    screen.feed(&b"\r\n".repeat(40));
    let rows = screen.read_rows(0, screen.history_rows()).expect("history");
    assert!(
        rows.iter()
            .any(|r| r.starts_with("before") && r.ends_with("after")),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|r| !r.contains(kampr_core::placeholder::BASE)),
        "{rows:?}"
    );
    assert_eq!(screen.find("\u{10EEEE}", false, None).total, 0);
}

#[test]
fn the_pictures_a_session_keeps_survive_its_checkpoint() {
    let mut screen = Screen::new(80, 24, 0);
    screen.feed(&claude_draws(5));
    let saved = screen.checkpoint().expect("a checkpoint");
    let mut back = Screen::from_checkpoint(&saved, 0).expect("it loads");
    let fed = back.feed(b"\x1b_Ga=p,U=1,i=5,c=4,r=2\x1b\\\x1b_Ga=d,d=I,i=5\x1b\\");
    assert_eq!(
        fed.graphics,
        vec![
            Change::Boxed {
                image: 5,
                cells: (4, 2)
            },
            Change::Freed(5)
        ]
    );
}

#[test]
fn no_checkpoint_is_taken_halfway_through_a_chunked_picture() {
    let mut screen = Screen::new(80, 24, 0);
    screen.feed(format!("\x1b_Ga=T,U=1,f=100,i=1,m=1;{}\x1b\\", &png(4, 4)[..8]).as_bytes());
    assert!(screen.checkpoint().is_none());
}
