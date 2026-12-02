use crate::repo;

/// Files whose sessions live under the root of a harness in another file, which stops them.
const ELSEWHERE: &[&str] = &[
    "crates/kampr-node/tests/it/headless.rs",
    "crates/kampr-node/tests/it/native/ops_held.rs",
];

/// A keeper is detached, so one no test stops runs until the machine reboots.
#[test]
fn every_test_that_starts_keepers_stops_them() {
    let root = repo::root();
    let found: Vec<String> = repo::files(&root.join("crates"), &["rs"])
        .into_iter()
        .filter(|path| !path.starts_with(root.join("crates/kampr-testkit")))
        .filter(|path| {
            let text = repo::read(path);
            text.contains("kampr_testkit::keeper()")
                && !text.contains("kampr_testkit::Keepers")
                && !text.contains("kampr_testkit::stop_keepers")
        })
        .map(|path| repo::relative(&path))
        .collect();
    assert_eq!(
        found, ELSEWHERE,
        "hold a kampr_testkit::Keepers over the root the sessions are kept under"
    );
}
