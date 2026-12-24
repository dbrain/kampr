//! A shell that registered nothing to resume, through real keepers that are killed and nodes that
//! start again (docs/25): where it was and what it last showed are offered, and come back once.

use kampr_core::provider::{Input, PaneInfo, Provider};
use kampr_core::tile::Split;
use kampr_keep::{Launch, SessionDir};
use kampr_native::{NativeConfig, NativeProvider, NewSession, PREFIX, Resumable, Resume, ResumeMode};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(20);

struct Root {
    sessions: tempfile::TempDir,
    state: tempfile::TempDir,
}

impl Root {
    fn new() -> Self {
        let make = |prefix| {
            tempfile::Builder::new()
                .prefix(prefix)
                .tempdir_in("/tmp")
                .expect("a dir")
        };
        Self {
            sessions: make("kr"),
            state: make("ks"),
        }
    }

    fn resume(&self, mode: ResumeMode, shells: bool) -> Resume {
        Resume {
            mode,
            shells,
            dir: self.state.path().join("resume"),
        }
    }

    fn provider_as(&self, mode: ResumeMode, shells: bool) -> NativeProvider {
        NativeProvider::new(self.config(mode, shells)).expect("a provider")
    }

    fn config(&self, mode: ResumeMode, shells: bool) -> NativeConfig {
        let mut config = NativeConfig::new(
            Some(self.sessions.path().to_path_buf()),
            Some(kampr_testkit::keeper()),
        )
        .expect("a config");
        config.launch = Some(Launch::Detached);
        config.forget_ended = true;
        config.resume = Some(self.resume(mode, shells));
        config
    }

    fn provider(&self) -> NativeProvider {
        self.provider_as(ResumeMode::Ask, true)
    }

    fn dir(&self, pane: &str) -> SessionDir {
        SessionDir::at(self.sessions.path().join(local(pane)))
    }

    fn kept(&self, pane: &str) -> PathBuf {
        self.state
            .path()
            .join("resume/shells")
            .join(format!("{}.json", local(pane)))
    }

    fn work(&self, name: &str) -> String {
        let dir = self.state.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir.display().to_string()
    }

    async fn kept_with(&self, pane: &str, text: &str) {
        until(&format!("{text:?} kept"), || {
            std::fs::read_to_string(self.kept(pane))
                .ok()
                .filter(|kept| kept.contains(text))
        })
        .await;
    }

    /// The keeper alone, as a crash takes it: the program is left to its terminal hanging up.
    async fn crash(&self, pane: &str) {
        let dir = self.dir(pane);
        let keeper = dir.keeper().expect("a keeper").keeper;
        unsafe { libc::kill(keeper as i32, libc::SIGKILL) };
        until("the session to be lost", || (!dir.alive()).then_some(())).await;
        assert!(dir.exit().is_none(), "a killed keeper wrote an ending");
    }

    /// Everything a boot takes: the keepers, the programs and the tmpfs they were kept on.
    async fn reboot(&self) {
        for session in kampr_keep::list(self.sessions.path()).unwrap() {
            if let Some(keeper) = session.keeper() {
                unsafe {
                    libc::kill(keeper.keeper as i32, libc::SIGKILL);
                    libc::kill(-(keeper.child as i32), libc::SIGKILL);
                }
            }
            until("the session to die", || (!session.alive()).then_some(())).await;
        }
        for entry in std::fs::read_dir(self.sessions.path()).unwrap().flatten() {
            let path = entry.path();
            match path.is_dir() {
                true => std::fs::remove_dir_all(path).unwrap(),
                false => std::fs::remove_file(path).unwrap(),
            }
        }
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        kampr_testkit::stop_keepers(self.sessions.path());
    }
}

fn local(pane: &str) -> &str {
    pane.strip_prefix(PREFIX).expect("a native pane")
}

async fn until<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + SOON;
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(Instant::now() < end, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn start(provider: &NativeProvider, new: NewSession) -> String {
    provider
        .create(NewSession {
            argv: ["bash", "--norc", "--noprofile", "-i"]
                .map(str::to_string)
                .to_vec(),
            cols: 90,
            rows: 20,
            env: vec![("PS1".into(), "$ ".into())],
            ..new
        })
        .await
        .expect("a shell")
}

async fn shell(provider: &NativeProvider) -> String {
    start(provider, NewSession::default()).await
}

async fn types(provider: &NativeProvider, pane: &str, line: &str) {
    provider
        .write_pane(pane, Input::Bytes(format!("{line}\r").into_bytes()))
        .await
        .expect("typed");
}

async fn shows(provider: &NativeProvider, pane: &str, want: &str) -> String {
    until(&format!("{want:?} on {pane}"), || {
        provider.visible(pane).filter(|s| s.contains(want))
    })
    .await
}

async fn info(provider: &NativeProvider, pane: &str) -> Option<PaneInfo> {
    let panes = provider.list_panes().await.expect("panes");
    panes.into_iter().find(|p| p.pane_id == pane)
}

fn offered(provider: &NativeProvider, pane: &str) -> Option<Resumable> {
    let id = format!("{}/shell", local(pane));
    provider.resumable().into_iter().find(|r| r.id == id)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_whose_keeper_crashed_comes_back_where_it_was_under_what_it_showed() {
    let root = Root::new();
    let provider = root.provider();
    let dir = root.work("project");
    let pane = start(
        &provider,
        NewSession {
            label: Some("build box".into()),
            ..NewSession::default()
        },
    )
    .await;
    types(&provider, &pane, &format!("cd {dir}")).await;
    types(&provider, &pane, "printf '\\033[31mold-%s\\033[0m\\n' output").await;
    shows(&provider, &pane, "old-output").await;
    root.kept_with(&pane, "old-output").await;
    assert!(
        offered(&provider, &pane).is_none(),
        "a running shell is not offered"
    );

    root.crash(&pane).await;
    let record = until("the offer", || offered(&provider, &pane)).await;
    assert_eq!(record.label.as_deref(), Some("build box"));
    assert_eq!(record.command.cwd.as_deref(), Some(dir.as_str()));

    let back = provider.resume(&record.id).await.expect("resumed");
    let screen = until("the new shell's prompt under the old screen", || {
        provider
            .visible(&back)
            .filter(|s| s.rsplit_once("──").is_some_and(|(_, after)| after.contains('$')))
    })
    .await;
    let (above, below) = screen.split_once("── ended ").expect("a divider");
    assert!(above.contains("old-output"), "{screen}");
    assert!(!below.contains("old-output"), "{screen}");
    types(&provider, &back, "pwd; tty").await;
    shows(&provider, &back, "/dev/").await;
    let now = info(&provider, &back).await.expect("the new pane");
    assert_eq!(now.cwd.as_deref(), Some(dir.as_str()));
    assert_eq!(now.label.as_deref(), Some("build box"));
    assert!(
        info(&provider, &pane).await.is_none(),
        "the lost session is still listed"
    );
    let raw = provider.read_scrollback(&back).await.unwrap().unwrap().text;
    let old = raw
        .lines()
        .find(|l| l.contains("old-output") && !l.contains("printf"))
        .unwrap();
    assert!(old.contains(";38;5;1"), "the old row kept its colour: {old:?}");
    let rule = raw.lines().find(|l| l.contains("── ended ")).unwrap();
    assert!(rule.starts_with("\x1b[0;2"), "the divider is dim: {rule:?}");
    assert!(
        provider.resume(&record.id).await.is_err(),
        "a shell was resumed twice"
    );
    assert!(!root.kept(&pane).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_that_dies_holding_a_terminal_the_node_typed_into_does_not_leave_a_dumb_shell() {
    for shells in [true, false] {
        a_dead_keeper_is_let_go_of(shells).await;
    }
}

async fn a_dead_keeper_is_let_go_of(shells: bool) {
    let root = Root::new();
    let provider = root.provider_as(ResumeMode::Ask, shells);
    let pane = shell(&provider).await;
    types(&provider, &pane, "echo typed-into").await;
    if shells {
        root.kept_with(&pane, "typed-into").await;
    }
    shows(&provider, &pane, "typed-into").await;
    let mut topology = provider.topology();
    topology.borrow_and_update();
    let child = root.dir(&pane).keeper().unwrap().child;
    root.crash(&pane).await;
    until("the shell to go with its terminal", || {
        (unsafe { libc::kill(child as i32, 0) } != 0).then_some(())
    })
    .await;
    let deadline = tokio::time::Instant::now() + SOON;
    while info(&provider, &pane).await.is_some() {
        tokio::time::timeout_at(deadline, topology.changed())
            .await
            .expect("the herd is told")
            .expect("a topology");
    }
    match shells {
        true => {
            until("the offer", || offered(&provider, &pane)).await;
        }
        false => assert!(provider.resumable().is_empty()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_reboot_shells_return_to_their_workspace_and_their_splits() {
    let root = Root::new();
    let first = root.provider();
    let workspace = first.new_workspace("My API").unwrap();
    let mut panes = Vec::new();
    for name in ["left", "top", "bottom"] {
        let pane = start(
            &first,
            NewSession {
                workspace: Some(workspace.clone()),
                cwd: Some(root.work(name)),
                label: Some(name.into()),
                ..NewSession::default()
            },
        )
        .await;
        panes.push(pane);
    }
    first.split(&panes[0], &panes[1], Split::Right, 400).unwrap();
    first.split(&panes[1], &panes[2], Split::Down, 700).unwrap();
    for (pane, name) in panes.iter().zip(["left", "top", "bottom"]) {
        types(&first, pane, &format!("echo said-{name}")).await;
    }
    for (pane, name) in panes.iter().zip(["left", "top", "bottom"]) {
        root.kept_with(pane, &format!("said-{name}")).await;
        root.kept_with(pane, &panes[2]).await;
    }
    let listed = first.list_panes().await.unwrap();
    let place = |panes: &[PaneInfo], label: &str| {
        let pane = panes.iter().find(|p| p.label.as_deref() == Some(label)).cloned();
        pane.and_then(|p| p.tile.map(|t| (t.path, p.workspace)))
    };
    let before: Vec<_> = ["left", "top", "bottom"].map(|l| place(&listed, l)).to_vec();
    assert!(before.iter().all(Option::is_some));
    drop(first);
    root.reboot().await;

    let mut after = root.provider();
    assert_eq!(after.resumable().len(), 3);
    for (n, at) in [2usize, 0, 1].into_iter().enumerate() {
        let record = offered(&after, &panes[at]).expect("offered");
        let back = after.resume(&record.id).await.expect("resumed");
        shows(&after, &back, "── ended ").await;
        if n == 0 {
            // What is left of the tree has to be found again by a node that started in between.
            drop(after);
            after = root.provider();
        }
    }
    let listed = after.list_panes().await.unwrap();
    assert_eq!(listed.len(), 3);
    let now: Vec<_> = ["left", "top", "bottom"].map(|l| place(&listed, l)).to_vec();
    assert_eq!(now, before);
    assert!(after.resumable().is_empty());
}

/// Takes the alternate screen with every mode that would reach a shell left on, and asks the
/// terminal four questions, whose answers would be typed into whoever reads it next.
const FULL_SCREEN: &str = "printf 'before-it\\n'; printf '\\033[?1049h\\033[?1000h\\033[?1006h\\033[?2004h\\033[?1h\\033=\\033[?25l\\033[5;10r\\033[>5u\\033]2;old-title\\007\\033]10;#ff0000\\007\\033[44m\\033[2J\\033[7;3Hfull-screen-row\\033[c\\033[6n\\033]10;?\\007\\033[?u'; sleep 600";

#[tokio::test(flavor = "multi_thread")]
async fn a_full_screen_programs_last_screen_is_text_and_none_of_its_modes_come_back() {
    let root = Root::new();
    let first = root.provider();
    let pane = shell(&first).await;
    types(&first, &pane, FULL_SCREEN).await;
    root.kept_with(&pane, "full-screen-row").await;
    drop(first);
    root.reboot().await;

    let after = root.provider();
    let record = offered(&after, &pane).expect("offered");
    let back = after.resume(&record.id).await.unwrap();
    shows(&after, &back, "── ended ").await;
    types(&after, &back, "echo fresh-$((40+2))").await;
    shows(&after, &back, "fresh-42").await;
    let raw = after
        .read_scrollback(&back)
        .await
        .unwrap()
        .expect("not the alternate screen")
        .text;
    assert!(raw.contains("before-it"), "the screen under it: {raw:?}");
    assert!(raw.contains("full-screen-row"), "{raw:?}");
    let fresh = raw.split("fresh-42").last().unwrap();
    assert!(
        !fresh.contains("48;5;4"),
        "the old background came back: {fresh:?}"
    );
    let screen = after.visible(&back).unwrap();
    let screen = screen.split("── ended ").nth(1).expect("a divider").to_string();
    for answer in ["[?6", "c\u{1b}", "rgb:", "[?5u", ";1R"] {
        assert!(
            !screen.contains(answer),
            "an answer was typed into the shell: {screen}"
        );
    }
    let pane_info = info(&after, &back).await.unwrap();
    assert_eq!(pane_info.terminal_title, None);
    let log = log_of(&root.dir(&back));
    for left in [
        "\u{1b}[?1049",
        "\u{1b}[?1000",
        "\u{1b}[?1006",
        "\u{1b}[?1h",
        "\u{1b}[>5u",
        "\u{1b}]2;",
        "\u{1b}]10;",
        "\u{1b}[6n",
        "\u{1b}[c",
        "\u{1b}[?25l",
    ] {
        assert!(!log.contains(left), "{left:?} was replayed");
    }
}

fn log_of(dir: &SessionDir) -> String {
    let mut log = Vec::new();
    let mut reader = kampr_keep::SizedReader::at(dir.path(), 0).unwrap();
    let mut buf = vec![0u8; 1 << 16];
    while let Ok(kampr_keep::Replay::Data(n)) = reader.read(&mut buf) {
        log.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&log).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_was_closed_or_left_is_not_offered_and_nothing_of_it_is_kept() {
    let root = Root::new();
    let provider = root.provider();
    let mut panes = Vec::new();
    for _ in 0..4 {
        let pane = shell(&provider).await;
        types(&provider, &pane, "echo is-kept").await;
        panes.push(pane);
    }
    // One that leaves while no node runs.
    let away = shell(&provider).await;
    let go = format!("{}/go", root.work("away"));
    types(
        &provider,
        &away,
        &format!("until [ -e {go} ]; do sleep 0.1; done; exit"),
    )
    .await;
    for pane in &panes {
        root.kept_with(pane, "is-kept").await;
    }
    root.kept_with(&away, "until [ -e").await;
    provider.close(&panes[0]).unwrap();
    types(&provider, &panes[1], "exit 0").await;
    types(&provider, &panes[2], "exit 3").await;
    for pane in &panes[..3] {
        until("its file to go", || (!root.kept(pane).exists()).then_some(())).await;
    }
    // Killed is neither closed nor left: it leaves the herd (docs/30) and is offered, and its
    // file goes when somebody dismisses the offer.
    let child = root.dir(&panes[3]).keeper().unwrap().child;
    unsafe { libc::kill(child as i32, libc::SIGKILL) };
    let offer = until("the offer", || offered(&provider, &panes[3])).await;
    provider.dismiss(&offer.id).unwrap();
    assert!(!root.kept(&panes[3]).exists());

    drop(provider);
    let dir = root.dir(&away);
    std::fs::write(&go, b"").unwrap();
    until("it to end", || dir.exit()).await;
    assert!(root.kept(&away).exists(), "nobody was there to see it");
    let later = root.provider();
    until("its file to go", || (!root.kept(&away).exists()).then_some(())).await;
    root.reboot().await;
    assert!(later.resumable().is_empty(), "{:?}", later.resumable());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_kept_is_private_bounded_and_deleted_by_a_dismissal() {
    let root = Root::new();
    let first = root.provider();
    let pane = shell(&first).await;
    types(
        &first,
        &pane,
        "awk 'BEGIN { for (i = 0; i < 3000; i++) { r = \"\"; for (c = 0; c < 80; c++) r = r \"\\033[38;2;\" (c % 250) \";2;\" (i % 250) \"mx\"; print r \"\\033[0m\" } }'; echo all-done",
    )
    .await;
    root.kept_with(&pane, "all-done").await;
    let meta = std::fs::metadata(root.kept(&pane)).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert!(meta.len() < 512 * 1024, "{} bytes", meta.len());
    let dir = root.kept(&pane).parent().unwrap().to_path_buf();
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    drop(first);
    root.reboot().await;

    // Old ones and ones past the count go, whatever is in them.
    let kept = std::fs::read_to_string(root.kept(&pane)).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&kept).unwrap();
    let now = value["seen"].as_u64().unwrap();
    value["ended"] = serde_json::Value::Null;
    for n in 0..80u64 {
        value["seen"] = (now - 10 - n).into();
        value["text"] = "filler".into();
        std::fs::write(dir.join(format!("01filler{n:02}.json")), value.to_string()).unwrap();
    }
    value["seen"] = (now - 90 * 24 * 3600).into();
    std::fs::write(dir.join("01ancient.json"), value.to_string()).unwrap();
    let after = root.provider();
    let files = || {
        let names = std::fs::read_dir(&dir).unwrap().flatten();
        names
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .count()
    };
    until("the count to be held", || (files() <= 64).then_some(())).await;
    assert!(!dir.join("01ancient.json").exists());
    assert!(!dir.join("01filler79.json").exists() && dir.join("01filler00.json").exists());

    let record = offered(&after, &pane).expect("the newest is still offered");
    after.dismiss(&record.id).unwrap();
    assert!(!root.kept(&pane).exists());
    assert!(offered(&after, &pane).is_none());
    assert!(after.dismiss(&record.id).is_err());
    assert!(after.resume(&record.id).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_shells_directory_decides_whether_it_is_offered_and_auto_brings_it_back() {
    let root = Root::new();
    let first = root.provider_as(ResumeMode::Auto, true);
    let (here, gone) = (root.work("here"), root.work("gone"));
    let mut panes = Vec::new();
    for cwd in [&here, &gone] {
        let pane = start(
            &first,
            NewSession {
                cwd: Some(cwd.clone()),
                ..NewSession::default()
            },
        )
        .await;
        types(&first, &pane, "echo worked-here").await;
        panes.push(pane);
    }
    for pane in &panes {
        root.kept_with(pane, "worked-here").await;
    }
    drop(first);
    root.reboot().await;
    std::fs::remove_dir(&gone).unwrap();

    let after = root.provider_as(ResumeMode::Auto, true);
    after.resume_all().await;
    let listed = after.list_panes().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].cwd.as_deref(), Some(here.as_str()));
    shows(&after, &listed[0].pane_id, "worked-here").await;
    assert!(root.kept(&panes[1]).exists(), "a directory may be mounted later");
}

const OFF: [(ResumeMode, bool); 3] = [
    (ResumeMode::Ask, false),
    (ResumeMode::Auto, false),
    (ResumeMode::Off, true),
];

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_a_shell_kept_before_is_offered_by_nothing_and_its_file_goes_when_the_node_starts() {
    for (mode, shells) in OFF {
        let root = Root::new();
        let first = root.provider();
        let pane = shell(&first).await;
        types(&first, &pane, "echo was-kept").await;
        root.kept_with(&pane, "was-kept").await;
        drop(first);
        root.reboot().await;
        let id = format!("{}/shell", local(&pane));
        let case = format!("{mode:?} {shells}");

        let (config, resume) = (root.config(mode, shells), root.resume(mode, shells));
        let sessions = root.sessions.path();
        assert!(
            kampr_native::resume_offered(&resume, sessions, local(&pane)).is_empty(),
            "{case}: kampr attach offered it"
        );
        assert!(
            kampr_native::resume_start(&config, &id).unwrap().is_none(),
            "{case}: kampr attach started it"
        );
        assert!(
            root.kept(&pane).exists(),
            "{case}: attach is not the node's start"
        );

        let kept = std::fs::read(root.kept(&pane)).unwrap();
        let after = root.provider_as(mode, shells);
        let dir = root.kept(&pane).parent().unwrap().to_path_buf();
        assert!(!dir.exists(), "{case}: a screen was left on disk");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(root.kept(&pane), kept).unwrap();
        assert!(after.resumable().is_empty(), "{case}: offered");
        after.resume_all().await;
        assert!(
            after.list_panes().await.unwrap().is_empty(),
            "{case}: brought back"
        );
        for refused in [after.resume(&id).await.map(drop), after.dismiss(&id)] {
            let why = format!("{:#}", refused.expect_err(&case));
            assert!(why.contains("resume_shells"), "{case}: {why}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_resume_shells_no_screen_is_kept_and_a_container_shell_never_is() {
    let root = Root::new();
    let mut pane = String::new();
    for (mode, shells) in OFF {
        let off = root.provider_as(mode, shells);
        pane = shell(&off).await;
        types(&off, &pane, "echo unkept").await;
        shows(&off, &pane, "unkept").await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        drop(off);
        assert!(
            !root.state.path().join("resume/shells").exists(),
            "{mode:?} {shells}"
        );
    }

    let ask = root.provider();
    let docker = start(
        &ask,
        NewSession {
            container: Some("db".into()),
            ..NewSession::default()
        },
    )
    .await;
    types(&ask, &docker, "echo in-a-container").await;
    root.kept_with(&pane, "unkept").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!root.kept(&docker).exists());
}

/// A container's restart leaves the sessions' directories where a boot takes them, and each stood in the
/// herd as a dead terminal beside the offer to resume it.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_session_is_an_offer_and_no_terminal_and_leaves_once_the_offer_is_dismissed() {
    let root = Root::new();
    let first = root.provider();
    let pane = shell(&first).await;
    types(&first, &pane, "echo is-kept").await;
    root.kept_with(&pane, "is-kept").await;
    root.crash(&pane).await;
    until("the offer", || offered(&first, &pane)).await;
    assert!(
        info(&first, &pane).await.is_none(),
        "listed by the node that saw it"
    );
    drop(first);

    let after = root.provider();
    let offer = until("the offer", || offered(&after, &pane)).await;
    assert!(info(&after, &pane).await.is_none(), "listed after a restart");
    let dir = root.dir(&pane);
    assert!(dir.path().exists(), "it went before anybody answered");

    let mut topology = after.topology();
    topology.borrow_and_update();
    after.dismiss(&offer.id).unwrap();
    assert!(!dir.path().exists(), "nothing is offered for it any more");
    assert!(topology.has_changed().unwrap(), "the herd is not told");
}

/// The report: a container's restart killed every keeper in it, and with nothing kept to resume them
/// each shell stayed in the herd as a dead terminal, one more with every restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_session_with_nothing_to_offer_leaves_the_herd_when_the_node_starts() {
    let root = Root::new();
    let first = root.provider_as(ResumeMode::Ask, false);
    let pane = shell(&first).await;
    root.crash(&pane).await;
    drop(first);

    let after = root.provider_as(ResumeMode::Ask, false);
    let dir = root.dir(&pane);
    until("the lost session to go", || (!dir.path().exists()).then_some(())).await;
    assert!(
        info(&after, &pane).await.is_none(),
        "the lost session is still listed"
    );
}
