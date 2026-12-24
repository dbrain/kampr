//! The device store's watch, against the files sqlite actually makes and unmakes beside it.

use kampr_node::device_watch;
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use tokio::time::Instant;

fn append(path: &Path, bytes: &[u8]) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
}

async fn heard(watch: &mut device_watch::StoreWatch, what: &str) {
    assert!(
        watch
            .changes
            .changed_before(Instant::now() + Duration::from_millis(500))
            .await,
        "{what} woke nothing"
    );
    // Past the first later look and short of the second, so neither passes for the next write.
    tokio::time::sleep(Duration::from_millis(400)).await;
    watch.changes.seen();
}

/// SQLite writes a commit to `-wal`, syncs it, and only then shows it to readers, through a mapped
/// file no event reports.
#[tokio::test]
async fn one_write_is_looked_at_again_for_a_commit_that_was_slow_to_sync() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("kampr.db");
    let wal = dir.path().join("kampr.db-wal");
    append(&db, b"");
    append(&wal, b"");
    let mut watch = device_watch::store(&db).expect("a watch");

    append(&wal, b"a commit");
    heard(&mut watch, "the write").await;
    assert!(
        watch
            .changes
            .changed_before(Instant::now() + Duration::from_secs(5))
            .await,
        "nothing looked again after a slow sync"
    );
}

/// A revoked device keeps its socket until the next look after the sync, so no gap between looks is
/// longer than the sync has already taken, give or take the scheduler.
#[tokio::test]
async fn a_commit_that_is_slow_to_sync_waits_no_longer_again_to_be_seen() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("kampr.db");
    let wal = dir.path().join("kampr.db-wal");
    append(&db, b"");
    append(&wal, b"");
    let mut watch = device_watch::store(&db).expect("a watch");

    let written = Instant::now();
    append(&wal, b"a commit");
    while written.elapsed() < Duration::from_secs(4) {
        let gap = written.elapsed().max(Duration::from_millis(300)) * 5 / 2;
        let due = Instant::now() + gap;
        assert!(
            watch.changes.changed_before(due).await,
            "no look in the {gap:?} after {:?}",
            written.elapsed()
        );
        watch.changes.seen();
    }
}

/// A `-wal` is a new inode whenever sqlite makes it: absent until a connection opens the store,
/// and unlinked by the last one to close. A watch put on the files that were there misses every
/// commit into one that came later.
#[tokio::test]
async fn a_commit_is_heard_in_a_wal_made_after_the_watch_and_in_one_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("kampr.db");
    let wal = dir.path().join("kampr.db-wal");
    append(&db, b"");
    let mut watch = device_watch::store(&db).expect("a watch");

    append(&wal, b"");
    heard(&mut watch, "the wal appearing").await;
    append(&wal, b"a commit");
    heard(&mut watch, "a commit into a wal made after the watch").await;

    std::fs::remove_file(&wal).unwrap();
    heard(&mut watch, "the wal going").await;
    append(&wal, b"");
    heard(&mut watch, "the wal made again").await;
    append(&wal, b"another commit");
    heard(&mut watch, "a commit into a wal made again").await;

    append(&dir.path().join("reads.json"), b"{}");
    assert!(
        !watch
            .changes
            .changed_before(Instant::now() + Duration::from_millis(300))
            .await,
        "a file beside the store is not the store"
    );
}
