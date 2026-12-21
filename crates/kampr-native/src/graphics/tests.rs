use super::*;
use base64::Engine;

fn png(width: u32, height: u32) -> String {
    let mut out = Vec::new();
    image::RgbImage::new(width, height)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out)
}

fn run(g: &mut Graphics, body: &str) -> Outcome {
    g.command(body.as_bytes())
}

fn stored(outcome: &Outcome) -> Vec<(u32, (u16, u16))> {
    outcome
        .changes
        .iter()
        .filter_map(|c| match c {
            Change::Stored { image, cells, .. } => Some((*image, *cells)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_chunked_transmission_is_kept_once_its_last_chunk_lands() {
    let mut g = Graphics::default();
    let b64 = png(160, 128);
    let (a, b) = b64.split_at(b64.len() / 2);
    let first = run(
        &mut g,
        &format!("a=T,U=1,q=2,f=100,i=7763368,c=17,r=8,p=1,m=1;{a}"),
    );
    assert!(first.changes.is_empty() && !g.idle());
    let last = run(&mut g, &format!("m=0,q=2;{b}"));
    assert_eq!(stored(&last), vec![(7_763_368, (17, 8))]);
    assert_eq!((last.reply, last.place), (None, None));
    assert!(g.idle());
    let again = run(&mut g, "a=p,U=1,q=2,i=7763368,c=17,r=8,p=1");
    assert!(again.changes.is_empty() && again.place.is_none());
    let freed = run(&mut g, "a=d,d=I,i=7763368,q=2");
    assert_eq!(freed.changes, vec![Change::Freed(7_763_368)]);
}

#[test]
fn a_direct_placement_is_placed_and_sized_from_the_picture() {
    let cases = [
        ("a=T,f=100,i=3", (AUTO, (20, 8), false)),
        ("a=T,f=100,i=3,C=1,c=10", (AUTO, (10, 4), true)),
        ("a=T,f=100,r=2", (AUTO - 1, (5, 2), false)),
    ];
    for (keys, (image, cells, stay)) in cases {
        let mut g = Graphics::default();
        let out = run(&mut g, &format!("{keys};{}", png(320, 256)));
        assert_eq!(out.place, Some(Placement { image, cells, stay }), "{keys}");
    }
}

#[test]
fn answers_only_what_kitty_answers() {
    let mut g = Graphics::default();
    let cases = [
        ("i=31,s=1,v=1,a=q,t=d,f=24;AAAA", Some("\x1b_Gi=31;OK\x1b\\")),
        ("a=p,i=99", Some("\x1b_Gi=99;ENOENT:no such image\x1b\\")),
        ("a=d,d=A", None),
    ];
    for (body, want) in cases {
        assert_eq!(run(&mut g, body).reply.as_deref(), want, "{body}");
    }
    assert!(g.kept.is_empty(), "a query keeps nothing");
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

fn png_bytes() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(png(2, 2))
        .unwrap()
}

#[test]
fn a_temporary_file_is_read_and_handed_back_to_be_deleted_only_by_kittys_rule() {
    let dir = tempfile::Builder::new()
        .prefix("kitty")
        .tempdir_in(std::env::temp_dir())
        .unwrap();
    let temp = dir.path().join("tty-graphics-protocol-1.png");
    let plain = dir.path().join("plain.png");
    for path in [&temp, &plain] {
        std::fs::write(path, png_bytes()).unwrap();
    }
    let cases = [
        ("t", &temp, Some(temp.clone())),
        ("t", &plain, None),
        ("f", &temp, None),
    ];
    for (medium, path, spent) in cases {
        let body = format!("a=T,U=1,f=100,i=1,t={medium};{}", b64(path.to_str().unwrap()));
        let out = run(&mut Graphics::default(), &body);
        assert_eq!(stored(&out).len(), 1, "{body}: {:?}", out.reply);
        assert_eq!(out.spent, spent, "{body}");
    }
    assert!(
        temp.exists() && plain.exists(),
        "nothing here deletes: the node decides"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn shared_memory_is_read_and_handed_back_to_be_deleted() {
    let shm = format!("kampr-test-{}", std::process::id());
    let path = std::path::PathBuf::from(format!("/dev/shm/{shm}"));
    std::fs::write(&path, png_bytes()).unwrap();
    let out = run(
        &mut Graphics::default(),
        &format!("a=T,U=1,f=100,i=2,t=s;{}", b64(&shm)),
    );
    assert_eq!(stored(&out).len(), 1, "{:?}", out.reply);
    assert_eq!(out.spent.as_ref(), Some(&path));
    let _ = std::fs::remove_file(&path);
    let query = run(
        &mut Graphics::default(),
        &format!("a=q,i=9,f=100,t=s;{}", b64("no-such-kampr-shm")),
    );
    assert!(query.reply.is_some_and(|r| r.contains("ENOENT")));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn shared_memory_is_refused_where_it_has_no_path() {
    let query = run(
        &mut Graphics::default(),
        &format!("a=q,i=9,f=100,t=s;{}", b64("kampr")),
    );
    assert!(query.reply.is_some_and(|r| r.contains("EINVAL")));
}

#[test]
fn the_oldest_picture_goes_once_the_session_is_over_its_quota() {
    let mut g = Graphics::default();
    g.restore(vec![Kept {
        image: 1,
        bytes: QUOTA,
        width: 1,
        height: 1,
        cells: (1, 1),
        order: 4,
        placed: Vec::new(),
    }]);
    let out = run(&mut g, &format!("a=t,f=100,i=2;{}", png(1, 1)));
    assert_eq!(out.changes.last(), Some(&Change::Freed(1)));
    assert_eq!(g.kept.keys().copied().collect::<Vec<_>>(), vec![2]);
    assert_eq!(g.kept[&2].order, 5);
}
