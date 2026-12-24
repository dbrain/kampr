//! A copy from a machine that is not to be trusted with names.

use crate::tree;
use kampr_copy::{Landing, Target};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use tar::{EntryType, Header};

/// Written into the header as it is, because the tar crate will not write `..` for us.
fn entry(out: &mut Vec<u8>, kind: EntryType, name: &str, link: &str, holds: &[u8]) {
    let mut header = Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(holds.len() as u64);
    header.set_mode(0o777);
    let raw = header.as_gnu_mut().unwrap();
    raw.name[..name.len()].copy_from_slice(name.as_bytes());
    raw.linkname[..link.len()].copy_from_slice(link.as_bytes());
    header.set_cksum();
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(holds);
    out.resize(out.len().next_multiple_of(512), 0);
}

type Entry<'a> = (EntryType, &'a str, &'a str, &'a [u8]);

async fn sent(entries: &[Entry<'_>], to: &Path, overwrite: bool) -> Result<(), String> {
    let mut stream = Vec::new();
    for (kind, name, link, holds) in entries {
        entry(&mut stream, *kind, name, link, holds);
    }
    stream.resize(stream.len() + 1024, 0);
    let seal = Sha256::digest(&stream);
    stream.extend_from_slice(&seal);
    let target = Target {
        path: to.to_path_buf(),
        dir: true,
        overwrite,
        ..Target::default()
    };
    let mut landing = Landing::open(target, None);
    landing.send(stream).await.map_err(|e| e.0)?;
    landing.finish().await.map(drop).map_err(|e| e.0)
}

#[tokio::test]
async fn a_name_or_a_link_that_leaves_the_copy_is_refused_and_nothing_is_written() {
    use EntryType::{Block, Directory, Link, Regular, Symlink};
    let root: Entry<'_> = (Directory, "root", "", b"");
    let cases: [(&str, Vec<Entry<'_>>); 10] = [
        ("climbs", vec![root, (Regular, "root/../../evil", "", b"x")]),
        ("absolute", vec![root, (Regular, "/evil", "", b"x")]),
        ("another root", vec![root, (Regular, "evil", "", b"x")]),
        ("link out", vec![root, (Symlink, "root/l", "../../out", b"")]),
        ("absolute link", vec![root, (Symlink, "root/l", "/etc", b"")]),
        (
            "through a link",
            vec![
                root,
                (Directory, "root/d", "", b""),
                (Symlink, "root/l", "d", b""),
                (Regular, "root/l/evil", "", b"x"),
            ],
        ),
        (
            "a link through a link",
            vec![
                root,
                (Directory, "root/d", "", b""),
                (Symlink, "root/d/l", "..", b""),
                (Symlink, "root/d/l/m", "../../out", b""),
            ],
        ),
        ("hard link", vec![root, (Link, "root/h", "/etc/passwd", b"")]),
        ("device", vec![root, (Block, "root/dev", "", b"")]),
        ("the root is a link", vec![(Symlink, "root", "out", b"")]),
    ];
    for (what, entries) in cases {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("to");
        let said = sent(&entries, &to, false).await;
        assert!(said.is_err(), "{what}");
        assert!(tree(dir.path()).is_empty(), "{what}: {:?}", tree(dir.path()));
    }
}

#[tokio::test]
async fn a_merge_never_writes_through_a_link_in_what_is_there() {
    use EntryType::{Directory, Regular};
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("to");
    fs::create_dir_all(&to).unwrap();
    fs::create_dir(dir.path().join("out")).unwrap();
    symlink("../out", to.join("sub")).unwrap();
    let entries: Vec<Entry<'_>> = vec![
        (Directory, "root", "", b""),
        (Regular, "root/first", "", b"x"),
        (Directory, "root/sub", "", b""),
        (Regular, "root/sub/evil", "", b"x"),
    ];
    let said = sent(&entries, &to, true).await.unwrap_err();
    assert!(
        said.contains("is not a directory, and a directory has to go there"),
        "{said}"
    );
    assert_eq!(tree(dir.path()), ["out", "to", "to/sub"]);
}
