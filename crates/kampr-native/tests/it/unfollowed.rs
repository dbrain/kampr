//! What a session costs while nobody follows it.

use kampr_core::provider::{Input, Provider};
use kampr_keep::Launch;
use kampr_native::{NativeConfig, NativeProvider, NewSession};
use std::time::Duration;

const WRITES: usize = 400;

/// So a failed assertion does not leave the session's keeper running for days.
struct Keepers(std::path::PathBuf);

impl Drop for Keepers {
    fn drop(&mut self) {
        kampr_testkit::stop_keepers(&self.0);
    }
}

/// Reads this process's own threads, which is one test's alone under nextest.
/// CPU the session threads (`kampr-native-<id>`) have spent, from this process's own tasks.
fn session_cpu() -> Duration {
    let tasks = std::fs::read_dir("/proc/self/task").expect("tasks");
    let ns: u64 = tasks
        .flatten()
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.starts_with("kampr-native-0"))
        })
        .filter_map(|t| std::fs::read_to_string(t.path().join("schedstat")).ok())
        .filter_map(|s| s.split_whitespace().next()?.parse::<u64>().ok())
        .sum();
    Duration::from_nanos(ns)
}

async fn session(provider: &NativeProvider) -> String {
    provider
        .create(NewSession {
            argv: vec!["cat".into()],
            cols: 300,
            rows: 100,
            ..NewSession::default()
        })
        .await
        .expect("a session")
}

/// What the session threads spend on `WRITES` small writes, each one read of the log.
async fn cost(provider: &NativeProvider, pane: &str) -> Duration {
    let line = format!("{}\r", "x".repeat(200));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = session_cpu();
    for _ in 0..WRITES {
        provider
            .write_pane(pane, Input::Bytes(line.as_bytes().to_vec()))
            .await
            .expect("typed");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    session_cpu().saturating_sub(before)
}

/// Each read of the log used to be answered with a diff of the whole screen against the last one
/// sent, whether or not anybody was there to send it to: ~0.5 ms a read at 289x74 in release
/// against ~10 ns a byte to parse, so a TUI repainting in an unwatched pane held a node thread at
/// several percent. Measured against the same work followed, since a loaded machine slows both.
#[tokio::test(flavor = "multi_thread")]
async fn an_unfollowed_session_does_not_diff_its_screen_per_read() {
    let root = tempfile::Builder::new()
        .prefix("ku")
        .tempdir_in("/tmp")
        .expect("a root");
    let _keepers = Keepers(root.path().to_path_buf());
    let mut config =
        NativeConfig::new(Some(root.path().to_path_buf()), Some(kampr_testkit::keeper())).expect("a config");
    config.launch = Some(Launch::Detached);
    let provider = NativeProvider::new(config).expect("a provider");

    let alone = session(&provider).await;
    let unfollowed = cost(&provider, &alone).await;

    let watched = session(&provider).await;
    let mut stream = provider.watch_pane(&watched).await.expect("a stream");
    let drain = tokio::spawn(async move { while stream.recv().await.is_some() {} });
    let followed = cost(&provider, &watched).await;
    drain.abort();

    assert!(
        unfollowed * 3 < followed,
        "{WRITES} small writes cost {unfollowed:?} with nobody following and {followed:?} followed"
    );
}
