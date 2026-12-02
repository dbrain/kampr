//! A machine that went down and came back, whole: the sessions of one boot, every keeper and program
//! killed, the directory a Mac leaves on disk, and a node that starts under the next boot's id.

use super::resume::REPORT;
use super::*;
use std::time::Instant;

fn boot<const BOOT: u8, const AUTO: bool, const SHELLS: bool>(config: &mut Config) {
    let home = PathBuf::from(&config.native.root).parent().unwrap().to_path_buf();
    let id = BOOT.to_string().repeat(8);
    let dir = kampr_keep::boot::runtime(&home, &home.join("absent"), &id).expect("a home short enough");
    config.native.root = dir.join("s").display().to_string();
    config.native.resume = if AUTO { "auto" } else { "ask" }.into();
    config.native.resume_shells = SHELLS;
}

/// What a session is brought back from is written, some seconds after it has something to say.
async fn kept(path: &Path, text: &str) {
    let deadline = Instant::now() + SOON;
    while !std::fs::read_to_string(path).is_ok_and(|kept| kept.contains(text)) {
        assert!(Instant::now() < deadline, "no {text:?} in {}", path.display());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn local_of(pane: &str) -> &str {
    pane.rsplit_once("/n:").unwrap().1
}

struct Before {
    records: PathBuf,
    shells: bool,
}

impl Before {
    async fn shell(&self, client: &mut Client, label: &str) -> String {
        let pane = client
            .create(
                &["bash", "--norc", "--noprofile", "-i"],
                json!({ "label": label }),
            )
            .await;
        client.watch(&pane, false).await;
        client
            .type_text(&pane, &format!("echo {label}-$((40+2))\r"))
            .await;
        client.shows(&pane, &format!("{label}-42")).await;
        pane
    }

    async fn shell_kept(&self, pane: &str, label: &str) {
        if self.shells {
            let path = self.records.join(format!("shells/{}.json", local_of(pane)));
            kept(&path, &format!("{label}-42")).await;
        }
    }

    async fn program(&self, client: &mut Client, label: &str) -> String {
        use base64::Engine as _;
        let argv = ["sh", "-c", &format!("echo back-{label}; exec sleep 600")]
            .map(|a| base64::engine::general_purpose::STANDARD.encode(a))
            .join(",");
        let script = REPORT.replace("$ARGV", &argv);
        let pane = client
            .create(&["sh", "-c", &script], json!({ "label": label }))
            .await;
        let path = self.records.join(format!("{}.json", local_of(&pane)));
        kept(&path, "argv").await;
        pane
    }
}

async fn a_reboot<const AUTO: bool, const SHELLS: bool>() {
    let mut h = Harness::start_with(Harness::home(), boot::<1, AUTO, SHELLS>).await;
    let home = h.home.as_ref().unwrap().path().to_path_buf();
    let old = home.join(".kampr/11111111");
    let _keepers = ["11111111", "22222222"]
        .map(|boot| kampr_testkit::Keepers::under(home.join(".kampr").join(boot).join("s")));
    let mut client = h.client().await;
    let before = Before {
        records: home.join("state/resume"),
        shells: SHELLS,
    };
    let plain = before.shell(&mut client, "plain").await;
    let closed = before.shell(&mut client, "closed").await;
    let left = before.shell(&mut client, "left").await;
    for (pane, label) in [(&plain, "plain"), (&closed, "closed"), (&left, "left")] {
        before.shell_kept(pane, label).await;
    }
    before.program(&mut client, "registered").await;
    let stopped = before.program(&mut client, "stopped").await;
    // Ended by somebody, so nothing of either comes back.
    for pane in [closed, stopped] {
        let ack = client.manage(json!({ "op": "native.close", "at": pane })).await;
        assert_eq!(ack["ok"], true, "{ack}");
        client.gone(&pane).await;
    }
    client.type_text(&left, "exit 0\r").await;
    client.gone(&left).await;
    drop(client);

    h.node.shutdown();
    kampr_testkit::stop_keepers(&old.join("s"));
    assert!(old.join("s").exists(), "a Mac keeps the directory over a boot");
    h = h.restart_with(boot::<2, AUTO, SHELLS>).await;
    assert!(!old.exists(), "the last boot's sessions were left behind");

    let mut client = h.client().await;
    let mut want = vec!["registered"];
    want.extend(SHELLS.then_some("plain"));
    want.sort_unstable();
    let mut offered = Vec::new();
    if !AUTO {
        let listed = client
            .manage(json!({ "op": "native.resumable", "node": NODE }))
            .await;
        offered = listed["resumable"].as_array().unwrap().clone();
        offered.sort_by_key(|r| r["label"].as_str().unwrap().to_string());
        let labels: Vec<&str> = offered.iter().map(|r| r["label"].as_str().unwrap()).collect();
        assert_eq!(labels, want);
        assert!(client.panes.is_empty(), "ask ran something: {:?}", client.panes);
    }
    for record in &offered {
        let ran = client
            .manage(json!({ "op": "native.resume", "node": NODE, "id": record["id"] }))
            .await;
        assert_eq!(ran["ok"], true, "{ran}");
    }
    let back = client
        .until("what comes back", |c| {
            let mut back: Vec<(String, String)> = c
                .panes
                .values()
                .map(|p| {
                    (
                        p["label"].as_str().unwrap().into(),
                        p["id"].as_str().unwrap().into(),
                    )
                })
                .collect();
            back.sort();
            (back.len() == want.len()).then_some(back)
        })
        .await;
    let labels: Vec<&str> = back.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, want);
    for (label, pane) in &back {
        client.watch(pane, false).await;
        match label.as_str() {
            "registered" => drop(client.shows(pane, "back-registered").await),
            _ => {
                client.shows(pane, "plain-42").await;
                client.shows(pane, " ──").await;
                client.type_text(pane, "echo again-$((40+2))\r").await;
                client.shows(pane, "again-42").await;
            }
        }
    }
    let again = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    assert_eq!(again["resumable"], json!([]), "{again}");
    assert_eq!(client.panes.len(), want.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_reboot_what_was_running_is_offered_and_what_somebody_ended_is_not() {
    a_reboot::<false, true>().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_reboot_a_shell_is_not_offered_without_resume_shells() {
    a_reboot::<false, false>().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_reboot_auto_brings_back_what_was_running_and_nothing_somebody_ended() {
    a_reboot::<true, true>().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_reboot_auto_does_not_bring_back_a_shell_without_resume_shells() {
    a_reboot::<true, false>().await;
}
