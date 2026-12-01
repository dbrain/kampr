use kampr_core::provider::Provider;
use kampr_core::tile::Split;
use kampr_keep::Launch;
use kampr_native::{NativeConfig, NativeProvider, NewSession};
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_split_made_while_the_herd_is_being_listed_stays() {
    let root = tempfile::Builder::new().prefix("kl").tempdir_in("/tmp").unwrap();
    let mut config =
        NativeConfig::new(Some(root.path().to_path_buf()), Some(kampr_testkit::keeper())).expect("a config");
    config.launch = Some(Launch::Detached);
    let provider = Arc::new(NativeProvider::new(config).expect("a provider"));
    let fresh = || NewSession {
        argv: vec!["sleep".into(), "60".into()],
        ..NewSession::default()
    };
    let at = provider.create(fresh()).await.expect("a session");
    let listing: Vec<_> = (0..8)
        .map(|_| {
            let provider = provider.clone();
            tokio::spawn(async move {
                loop {
                    provider.list_panes().await.expect("a list");
                }
            })
        })
        .collect();
    let mut made = vec![at.clone()];
    for _ in 0..25 {
        let new = provider.create(fresh()).await.expect("a session");
        provider.split(&at, &new, Split::Down, 500).unwrap();
        made.push(new);
    }
    for task in listing {
        task.abort();
    }
    let panes = provider.list_panes().await.unwrap();
    let alone: Vec<_> = made
        .iter()
        .filter(|id| panes.iter().any(|p| &p.pane_id == *id && p.tile.is_none()))
        .collect();
    kampr_testkit::stop_keepers(root.path());
    assert!(
        alone.is_empty(),
        "{} of {} lost their split",
        alone.len(),
        made.len()
    );
}
