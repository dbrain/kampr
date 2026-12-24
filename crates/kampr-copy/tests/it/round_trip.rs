use crate::{at, copy, found, tree, wanted};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn made(path: &Path, mode: u32, holds: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, holds).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[tokio::test]
async fn a_file_lands_whole_with_its_mode_and_the_directories_it_needed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (name, holds, was, is) in [
        ("empty", Vec::new(), 0o644, 0o644),
        ("run", vec![0, 159, 146, 150, 255, b'\n'], 0o777, 0o755),
        (
            "key",
            (0..300_000).map(|n| (n % 251) as u8).collect(),
            0o600,
            0o600,
        ),
    ] {
        made(&root.join(name), was, &holds);
        let to = root.join("new/deep").join(name);
        let landed = copy(&at(&root.join(name)), &at(&to), false).await.unwrap();
        assert_eq!(
            (landed.path.as_path(), landed.files, landed.bytes),
            (to.as_path(), 1, holds.len() as u64)
        );
        assert_eq!(fs::read(&to).unwrap(), holds, "{name}");
        assert_eq!(mode(&to), is, "{name}");
    }
    assert_eq!(
        tree(&root.join("new")),
        ["deep", "deep/empty", "deep/key", "deep/run"]
    );
}

#[tokio::test]
async fn a_directory_lands_with_its_links_and_without_what_points_out_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let from = root.join("from");
    made(&root.join("outside/secret"), 0o644, b"secret");
    made(&from.join("a/b/run.sh"), 0o755, b"#!/bin/sh\n");
    let long = "n".repeat(200);
    made(&from.join("a").join(&long), 0o644, b"long");
    fs::create_dir(from.join("hollow")).unwrap();
    symlink("a/b/run.sh", from.join("run")).unwrap();
    symlink("..", from.join("a/loop")).unwrap();
    symlink("../outside/secret", from.join("out")).unwrap();
    symlink(root.join("outside"), from.join("a/abs")).unwrap();
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        from.join("pipe"),
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();

    let source = found(&at(&from)).unwrap();
    assert_eq!((source.files, source.left_out_more), (4, 0));
    assert_eq!(
        source.left_out,
        [
            "out (a link out of the directory)",
            "pipe (a named pipe)",
            "a/abs (a link out of the directory)"
        ]
    );
    let to = root.join("to");
    let landed = copy(&at(&from), &at(&to), false).await.unwrap();
    assert_eq!(landed.files, 4);
    assert_eq!(
        tree(&to),
        [
            "a",
            "a/b",
            "a/b/run.sh",
            "a/loop",
            &format!("a/{long}"),
            "hollow",
            "run"
        ]
    );
    assert_eq!(fs::read_link(to.join("run")).unwrap(), Path::new("a/b/run.sh"));
    assert_eq!(mode(&to.join("a/b/run.sh")), 0o755);
}

#[tokio::test]
async fn nothing_that_is_there_is_replaced_unless_it_was_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    made(&root.join("new"), 0o644, b"new");
    made(&root.join("tree/same"), 0o644, b"new");
    made(&root.join("tree/sub/more"), 0o644, b"new");
    made(&root.join("old"), 0o644, b"old");
    made(&root.join("there/same"), 0o644, b"old");
    made(&root.join("there/kept"), 0o644, b"old");
    let p = |name: &str| at(&root.join(name));
    for (from, to, overwrite, why) in [
        ("new", "old", false, "already exists; pass overwrite: true"),
        ("tree", "there", false, "already exists; end it with /"),
        ("new", "there", true, "is a directory: end it with /"),
        ("tree", "old", true, "is a file, and a directory cannot"),
        ("new", "old/x", true, "is a file, not a directory"),
        ("gone", "x", false, "no such file or directory"),
    ] {
        let said = copy(&p(from), &p(to), overwrite).await.unwrap_err();
        assert!(said.0.contains(why), "{from} to {to}: {said}");
    }
    assert_eq!(fs::read(root.join("old")).unwrap(), b"old");
    assert_eq!(fs::read(root.join("there/same")).unwrap(), b"old");

    copy(&p("new"), &p("old"), true).await.unwrap();
    assert_eq!(fs::read(root.join("old")).unwrap(), b"new");
    copy(&p("tree"), &p("there"), true).await.unwrap();
    assert_eq!(tree(&root.join("there")), ["kept", "same", "sub", "sub/more"]);
    assert_eq!(fs::read(root.join("there/same")).unwrap(), b"new");
    assert_eq!(fs::read(root.join("there/kept")).unwrap(), b"old");
    let landed = copy(&p("new"), &(p("there") + "/"), false).await.unwrap();
    assert_eq!(landed.path, root.join("there/new"));
}

/// What appears at the target while a copy is on its way is somebody else's.
#[tokio::test]
async fn a_file_that_appears_while_a_copy_runs_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    made(&root.join("new"), 0o644, b"new");
    let source = found(&at(&root.join("new"))).unwrap();
    let target = wanted(&at(&root.join("to")), &source, false).unwrap();
    fs::write(root.join("to"), b"theirs").unwrap();
    let mut landing = kampr_copy::Landing::open(target, None);
    let mut chunks = kampr_copy::pack(&source.path, source.dir);
    while let Some(chunk) = chunks.recv().await {
        landing.send(chunk.unwrap()).await.unwrap();
    }
    let said = landing.finish().await.unwrap_err();
    assert!(said.0.contains("already exists"), "{said}");
    assert_eq!(fs::read(root.join("to")).unwrap(), b"theirs");
    assert_eq!(tree(&root), ["new", "to"]);
}

#[tokio::test]
async fn a_copy_cut_off_leaves_nothing_and_a_tree_copied_into_itself_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    made(&root.join("from/big"), 0o644, &vec![7; 1 << 20]);
    let source = found(&at(&root.join("from"))).unwrap();
    let target = wanted(&at(&root.join("deep/to")), &source, false).unwrap();
    let mut chunks = kampr_copy::pack(&source.path, source.dir);
    let mut landing = kampr_copy::Landing::open(target, None);
    for _ in 0..4 {
        landing.send(chunks.recv().await.unwrap().unwrap()).await.unwrap();
    }
    let said = landing.finish().await.unwrap_err();
    assert!(
        said.0.contains("cut short") || said.0.contains("deep/to"),
        "{said}"
    );
    assert_eq!(tree(&root), ["from", "from/big"]);

    copy(&at(&root.join("from")), &at(&root.join("from/inside")), false)
        .await
        .unwrap();
    assert_eq!(
        tree(&root),
        ["from", "from/big", "from/inside", "from/inside/big"]
    );
}

#[test]
fn a_sender_waits_for_a_disk_that_is_behind_and_one_that_goes_away_lands_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    made(&root.join("from"), 0o644, b"whole");
    let source = found(&at(&root.join("from"))).unwrap();
    let target = wanted(&at(&root.join("to")), &source, false).unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let whole = kampr_copy::pack(&source.path, false)
            .recv()
            .await
            .unwrap()
            .unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let disk = tokio::task::spawn_blocking(move || wait.recv());
        let mut landing = kampr_copy::Landing::open(target, None);
        landing.send(whole).await.unwrap();
        let mut ahead = 0;
        while ahead < 100 {
            let mut sending = std::pin::pin!(landing.send(Vec::new()));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            match sending.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(sent) => sent.unwrap(),
                std::task::Poll::Pending => break,
            }
            ahead += 1;
        }
        assert!(ahead < 4, "{ahead} chunks were taken with nothing writing them");
        drop(landing);
        go.send(()).unwrap();
        disk.await.unwrap().unwrap();
        // The one thread there is runs it only once the landing has ended.
        tokio::task::spawn_blocking(|| ()).await.unwrap();
    });
    assert_eq!(tree(&root), ["from"]);
}

#[tokio::test]
async fn a_special_file_is_refused_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("pipe");
    rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, rustix::fs::Mode::from_raw_mode(0o600)).unwrap();
    for (path, what) in [(at(&pipe), "a named pipe"), ("/dev/zero".into(), "a device")] {
        let said = found(&path).unwrap_err();
        assert!(said.0.contains(what), "{said}");
    }
    // One put there after it was looked at must not hold the read until somebody writes to it.
    let mut chunks = kampr_copy::pack(&pipe, false);
    let first = tokio::time::timeout(std::time::Duration::from_secs(60), chunks.recv()).await;
    assert!(first.expect("an answer").unwrap().is_err());
}

#[test]
fn a_target_is_resolved_through_links_and_never_climbs_out_of_what_is_not_there() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    made(&root.join("f"), 0o644, b"x");
    fs::create_dir(root.join("real")).unwrap();
    symlink("real", root.join("link")).unwrap();
    symlink("nothing", root.join("dangling")).unwrap();
    let source = found(&at(&root.join("f"))).unwrap();
    let to = |path: &str| wanted(&at(&root.join(path)), &source, false);
    assert_eq!(to("link/x").unwrap().path, root.join("real/x"));
    assert_eq!(
        to("link").unwrap_err().0,
        format!(
            "{} is a directory: end it with / to copy into it",
            root.join("real").display()
        )
    );
    assert!(
        to("dangling")
            .unwrap_err()
            .0
            .contains("is a link to something that is not there")
    );
    assert!(to("no/such/../x").is_err());
    let into = wanted(&(at(&root.join("link")) + "/"), &source, false).unwrap();
    assert_eq!(into.path, root.join("real/f"));

    let home = kampr_copy::source("~/f", &root, Path::new("/")).unwrap();
    assert_eq!(home, source);
    assert_eq!(kampr_copy::source("f", Path::new("/"), &root).unwrap(), source);
}

#[tokio::test]
async fn a_file_that_does_not_say_its_length_is_refused_rather_than_copied_empty() {
    if !Path::new("/proc/self/status").exists() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let said = copy("/proc/self/status", &at(&dir.path().join("x")), false)
        .await
        .unwrap_err();
    assert!(said.0.contains("does not say how long it is"), "{said}");
}
