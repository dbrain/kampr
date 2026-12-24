//! Staging, committing and reviewing from the terminal client, against a scripted node that runs
//! the ops of docs/33 on a real repository of its own.

use crate::press::Press as _;
use crate::shell::{self, Fake, painted, until};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::{Client, Event, Role};
use kampr_tui::app::App;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PANE: &str = "01JNODE/w1:p1";
const OPS: [&str; 10] = [
    "git.stage",
    "git.unstage",
    "git.discard",
    "git.apply",
    "git.commit",
    "git.switch",
    "git.fetch",
    "git.pull",
    "git.push",
    "git.pr",
];
const PR: &str = "https://example.com/pr/7";

const BEFORE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";
const AFTER: &str = "one\nTWO\nnew\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\nELEVEN\ntwelve\n";

fn run(dir: &Path, args: &[&str], input: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=Tester"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(input.as_bytes()).expect("written");
    drop(stdin);
    let out = child.wait_with_output().expect("git ends");
    let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    match out.status.success() {
        true => Ok(said(&out.stdout)),
        false => Err(format!("{}{}", said(&out.stdout), said(&out.stderr))),
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    run(dir, args, "").unwrap_or_else(|why| panic!("{args:?}: {why}"))
}

/// The reads of docs/33, off the node's own code where it has them.
fn read(path: &str) -> Option<String> {
    let id = path.rsplit('/').next()?;
    let fields = String::from_utf8(URL_SAFE_NO_PAD.decode(id).ok()?).ok()?;
    let fields: Vec<&str> = fields.split('\u{1f}').collect();
    let dir = Path::new(fields.get(1)?);
    match fields[0] {
        "repo" => summary(dir),
        "commit" if fields.len() == 3 => kampr_node::git::commit_patch(dir, fields[2]).ok(),
        "commit" => run(dir, &["show", "--patch", "--format=fuller", "-w", fields[2]], "").ok(),
        "branch" => {
            let whitespace = if fields.len() == 3 { "-w" } else { "--patch" };
            run(dir, &["diff", whitespace, "main...HEAD"], "").ok()
        }
        "file" => std::fs::read_to_string(dir).ok(),
        "show" => {
            let shown = kampr_node::git::show_at(dir, fields[2]).ok()?;
            String::from_utf8(shown).ok()
        }
        "diff" | "staged" | "unstaged" => {
            let mut args = vec!["diff"];
            match fields[0] {
                "diff" => args.push("HEAD"),
                "staged" => args.push("--cached"),
                _ => {}
            }
            let context;
            for how in fields.get(2).unwrap_or(&"").split(',') {
                match how.strip_prefix('u') {
                    Some(n) => {
                        context = format!("-U{n}");
                        args.push(&context);
                        break;
                    }
                    None if how == "w" => args.push("-w"),
                    None => {}
                }
            }
            args.extend(["--", dir.to_str()?]);
            run(dir.parent()?, &args, "")
                .ok()
                .filter(|patch| !patch.is_empty())
        }
        _ => None,
    }
}

fn summary(dir: &Path) -> Option<String> {
    let summary = kampr_node::git::summary(dir).ok()?;
    let mut repo = serde_json::to_value(summary).ok()?;
    let root = PathBuf::from(repo["root"].as_str()?);
    let branches = run(
        &root,
        &["branch", "--format=%(refname:short) %(upstream:short) %(HEAD)"],
        "",
    )
    .ok()?;
    repo["branches"] = branches
        .lines()
        .map(|line| {
            let name = line.split(' ').next().unwrap_or_default();
            json!({ "name": name, "current": line.ends_with('*') })
        })
        .collect();
    let ahead = run(&root, &["rev-list", "--count", "main..HEAD"], "").unwrap_or_default();
    if ahead.trim().parse().is_ok_and(|n: u32| n > 0) {
        repo["base"] = json!("main");
    }
    repo["remote"] = json!(run(&root, &["remote"], "").is_ok_and(|names| !names.is_empty()));
    Some(repo.to_string())
}

fn write(op: &Value) -> Result<Value, (&'static str, String)> {
    let root = PathBuf::from(op["root"].as_str().expect("a root"));
    let said = |key: &str| op[key].as_str().unwrap_or_default().to_owned();
    let is = |key: &str| op[key].as_bool().unwrap_or_default();
    let paths: Vec<String> = serde_json::from_value(op["paths"].clone()).unwrap_or_default();
    let with = |args: &[&str]| {
        let args: Vec<&str> = args
            .iter()
            .copied()
            .chain(paths.iter().map(String::as_str))
            .collect();
        run(&root, &args, "").map_err(|why| ("git", why))
    };
    let name = op["op"].as_str().unwrap_or_default();
    match name {
        "git.stage" => with(&["add", "-A", "--"])?,
        "git.unstage" => with(&["reset", "-q", "HEAD", "--"])?,
        "git.discard" => {
            for path in &paths {
                let known = run(&root, &["ls-files", "--error-unmatch", path], "").is_ok();
                match known {
                    true => with(&["checkout", "--"])?,
                    false => with(&["clean", "-fq", "--"])?,
                };
            }
            String::new()
        }
        "git.apply" => {
            let mut args = vec!["apply", "--recount"];
            if op["to"] == "index" {
                args.push("--cached");
            }
            if is("reverse") {
                args.push("--reverse");
            }
            run(&root, &args, &said("patch")).map_err(|why| ("git_conflict", why))?
        }
        "git.commit" => {
            let message = said("message");
            let mut args = vec!["commit", "-qm", &message];
            if is("amend") {
                args.push("--amend");
            }
            let hooked = root.join(".git/hooks/pre-commit").exists();
            let code = if hooked { "git_hook" } else { "git_nothing_staged" };
            run(&root, &args, "").map_err(|why| (code, why))?;
            return Ok(json!({ "sha": git(&root, &["rev-parse", "HEAD"]).trim() }));
        }
        "git.switch" => {
            let (branch, create) = (said("branch"), is("create"));
            let args = if create {
                vec!["switch", "-qc", &branch]
            } else {
                vec!["switch", "-q", &branch]
            };
            run(&root, &args, "").map_err(|why| ("git", why))?
        }
        "git.fetch" => with(&["fetch", "-q"])?,
        "git.pull" => with(&["pull", "-q", "--ff-only"])?,
        "git.push" => {
            run(&root, &["push", "-q", "-u", "origin", "HEAD"], "").map_err(|why| ("git_rejected", why))?
        }
        "git.pr" => return Ok(json!({ "url": PR })),
        other => return Err(("bad_request", format!("no {other}"))),
    };
    Ok(json!({}))
}

struct Desk {
    app: App,
    size: (u16, u16),
    root: PathBuf,
    heard: Arc<Mutex<Vec<Value>>>,
    home: tempfile::TempDir,
    _fake: Fake,
}

/// A repository with an edited file, an untracked one and a remote, already in `home`.
fn repository(home: &Path) -> PathBuf {
    let root = home.canonicalize().expect("a path").join("work");
    std::fs::create_dir_all(&root).expect("a directory");
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("list.txt"), BEFORE).expect("write");
    std::fs::write(root.join("other.txt"), "a\n").expect("write");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "the first one\n\nAnd why."]);
    let origin = home.join("origin.git");
    let origin = origin.to_str().expect("a path");
    git(&root, &["init", "-q", "--bare", "-b", "main", origin]);
    git(&root, &["remote", "add", "origin", origin]);
    git(&root, &["push", "-qu", "origin", "main"]);
    std::fs::write(root.join("list.txt"), AFTER).expect("write");
    std::fs::write(root.join("fresh.txt"), "new\n").expect("write");
    root
}

impl Desk {
    async fn open(size: (u16, u16)) -> Self {
        Self::on(size, &OPS, "working", tempfile::tempdir().expect("a home")).await
    }

    /// What git says of the repository the focused pane is in.
    async fn on(size: (u16, u16), ops: &[&str], agent: &str, home: tempfile::TempDir) -> Self {
        let root = match home.path().join("work").exists() {
            true => home.path().canonicalize().expect("a path").join("work"),
            false => repository(home.path()),
        };
        let mut fake = Fake::serving(read).await;
        let client: Arc<Client> = Arc::new(fake.client_waiting(Duration::from_secs(5)));
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let mut node = shell::node("01JNODE", "comingclean", true);
        node["ops"] = json!(ops);
        let mut pane = shell::pane(PANE, "herdr", Some("claude"), agent);
        pane["cwd"] = json!(root);
        conn.greet(json!([node]), json!([pane]), "full");
        until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (hearing, answer) = (heard.clone(), conn.sender());
        tokio::spawn(async move {
            while let Some(frame) = conn.next().await {
                let op = frame["op"].as_str().unwrap_or_default().to_owned();
                if op.starts_with("git.") {
                    let mut ack = json!({ "t": "managed", "rid": frame["rid"], "op": op, "ok": true });
                    match write(&frame) {
                        Ok(more) => more
                            .as_object()
                            .into_iter()
                            .flatten()
                            .for_each(|(key, value)| ack[key] = value.clone()),
                        Err((code, message)) => {
                            ack["ok"] = json!(false);
                            ack["code"] = json!(code);
                            ack["message"] = json!(message);
                        }
                    }
                    answer(ack);
                }
                hearing.lock().expect("heard").push(frame);
            }
        });
        let mut app = shell::app(&client);
        app.remember_in(home.path().join("desk"));
        let mut desk = Self {
            app,
            size,
            root,
            heard,
            home,
            _fake: fake,
        };
        desk.changes().await;
        desk
    }

    async fn changes(&mut self) {
        self.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        self.keys("d");
        self.shows("log").await;
    }

    fn press(&mut self, key: impl Into<KeyEvent>) {
        self.app.press(key.into());
    }

    fn keys(&mut self, keys: &str) {
        for c in keys.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    fn alt(&mut self, code: KeyCode) {
        self.press(KeyEvent::new(code, KeyModifiers::ALT));
    }

    fn screen(&mut self) -> String {
        painted(&mut self.app, self.size.0, self.size.1)
    }

    async fn until(&mut self, what: &str, wanted: impl Fn(&str) -> bool) -> String {
        for _ in 0..200 {
            let screen = self.screen();
            if wanted(&screen) {
                return screen;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what} never came:\n{}", self.screen());
    }

    async fn shows(&mut self, text: &str) -> String {
        self.until(text, |screen| screen.contains(text)).await
    }

    async fn gone(&mut self, text: &str) -> String {
        self.until(text, |screen| !screen.contains(text)).await
    }

    async fn settled(&mut self) {
        self.until("everything read", |screen| {
            !["reading…", "staging…", "discarding…"]
                .iter()
                .any(|word| screen.contains(word))
        })
        .await;
    }

    /// Where `text` is on screen.
    fn at(&mut self, text: &str) -> (u16, u16) {
        let screen = self.screen();
        let found = screen.lines().enumerate().find_map(|(y, line)| {
            let at = line.find(text)?;
            Some((line[..at].chars().count() as u16, y as u16))
        });
        found.unwrap_or_else(|| panic!("no {text}:\n{screen}"))
    }

    fn mouse(&mut self, kind: MouseEventKind, (column, row): (u16, u16)) {
        self.screen();
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let click = self.app.mouse.hit(event, &self.app.layout, Role::Full);
        self.app.clicked(click);
    }

    fn click(&mut self, text: &str) {
        let at = self.at(text);
        self.mouse(MouseEventKind::Down(MouseButton::Left), at);
        self.mouse(MouseEventKind::Up(MouseButton::Left), at);
    }

    /// Opens the diff of a file from its row in the changes.
    async fn diff(&mut self, row: &str) {
        self.click(row);
        self.shows("@@").await;
    }

    fn staged(&self) -> Vec<String> {
        changed(&git(&self.root, &["diff", "--cached", "-U0"]))
    }

    fn unstaged(&self) -> Vec<String> {
        changed(&git(&self.root, &["diff", "-U0"]))
    }

    async fn wait(&mut self, what: &str, wanted: impl Fn(&Self) -> bool) {
        for _ in 0..200 {
            self.screen();
            if wanted(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what} never happened:\n{}", self.screen());
    }

    fn ops(&self) -> Vec<String> {
        let heard = self.heard.lock().expect("heard");
        let ops = heard.iter().filter_map(|frame| frame["op"].as_str());
        ops.filter(|op| op.starts_with("git."))
            .map(str::to_owned)
            .collect()
    }
}

/// The lines a patch adds and takes away.
fn changed(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter(|l| l.starts_with(['+', '-']) && !l.starts_with("+++") && !l.starts_with("---"))
        .map(str::to_owned)
        .collect()
}

/// Every screen as it is drawn, for somebody to look at: `KAMPR_DUMP=1 cargo nextest run … --no-capture`.
fn dump(name: &str, screen: &str) {
    if std::env::var_os("KAMPR_DUMP").is_some() {
        println!("=== {name}\n{screen}");
    }
}

const WIDE: (u16, u16) = (150, 40);
const NARROW: (u16, u16) = (90, 30);

#[tokio::test(flavor = "multi_thread")]
async fn files_are_staged_unstaged_and_discarded_from_the_list() {
    let mut desk = Desk::open(WIDE).await;
    dump("changes", &desk.screen());
    desk.keys("js");
    desk.shows("staged list.txt").await;
    let screen = desk.gone("not staged").await;
    assert!(screen.contains(" staged · 1"), "{screen}");
    // The cursor has gone on to what is left, and a file nobody knows is deleted only once sure.
    desk.keys("gju");
    desk.shows("unstaged list.txt").await;
    desk.shows("not staged · 1").await;
    desk.click("untracked · 1");
    desk.keys("x");
    dump("discard", &desk.shows("delete fresh.txt?").await);
    desk.press(KeyCode::Esc);
    assert!(desk.root.join("fresh.txt").exists());
    desk.keys("x");
    desk.shows("delete fresh.txt?").await;
    desk.click(" y yes");
    desk.shows("discarded fresh.txt").await;
    assert!(!desk.root.join("fresh.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hunk_and_some_lines_are_staged_unstaged_and_discarded() {
    for size in [WIDE, NARROW] {
        let mut desk = Desk::open(size).await;
        desk.diff("list.txt").await;
        desk.keys("nn");
        dump("hunk", &desk.shows("stage hunk").await);
        desk.keys("S");
        desk.wait("the second hunk staged", |d| d.staged() == ["-eleven", "+ELEVEN"])
            .await;
        desk.settled().await;
        desk.gone("ELEVEN").await;

        // One line of the two that were added.
        desk.click("new");
        dump("line", &desk.shows("stage line").await);
        desk.keys("S");
        desk.wait("one line staged", |d| d.staged().contains(&"+new".to_owned()))
            .await;
        assert_eq!(desk.staged(), ["+new", "-eleven", "+ELEVEN"]);
        desk.settled().await;
        assert_eq!(desk.unstaged(), ["-two", "+TWO"]);

        desk.press(KeyCode::Esc);
        desk.keys("aa");
        desk.settled().await;
        desk.shows("  staged").await;
        desk.keys("nn");
        desk.shows("unstage hunk").await;
        desk.keys("U");
        desk.wait("unstaged", |d| d.staged() == ["+new"]).await;
        desk.settled().await;
        desk.gone("ELEVEN").await;
        desk.keys("a");
        desk.settled().await;
        desk.keys("nn");
        desk.shows("discard hunk").await;
        desk.keys("X");
        desk.shows("discard this hunk?").await;
        assert_eq!(desk.unstaged().len(), 4);
        desk.keys("y");
        desk.wait("discarded", |d| d.unstaged() == ["-two", "+TWO"]).await;
        assert_eq!(desk.staged(), ["+new"]);

        // The last of it goes, and there is nothing left here to read.
        desk.settled().await;
        desk.keys("[");
        desk.keys("S");
        desk.shows("untracked · 1").await;
        assert_eq!(desk.unstaged(), Vec::<String>::new());
    }
}

/// The node has no diff of a path that is not there, so which half a deletion is in is worked out here.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_is_staged_and_then_there_is_nothing_left_to_stage() {
    let mut desk = Desk::open(WIDE).await;
    std::fs::remove_file(desk.root.join("other.txt")).expect("removed");
    desk.keys("r");
    desk.shows("D other.txt").await;
    desk.click("other.txt");
    desk.shows("deleted other.txt").await;
    desk.settled().await;
    desk.keys("S");
    let screen = desk.shows(" staged · 1").await;
    assert!(
        screen.contains("not staged · 1"),
        "only list.txt is left:\n{screen}"
    );
    assert_eq!(desk.staged(), ["-a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drag_picks_the_lines_a_key_is_for() {
    let mut desk = Desk::open(NARROW).await;
    desk.diff("list.txt").await;
    let (from, to) = (desk.at("TWO"), desk.at("+ new"));
    desk.mouse(MouseEventKind::Down(MouseButton::Left), from);
    desk.mouse(MouseEventKind::Drag(MouseButton::Left), to);
    desk.mouse(MouseEventKind::Up(MouseButton::Left), to);
    dump("dragged", &desk.shows("stage lines").await);
    desk.click("stage lines");
    desk.wait("staged", |d| d.staged() == ["+TWO", "+new"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_is_written_over_several_lines_and_amended() {
    let mut desk = Desk::open(WIDE).await;
    desk.keys("c");
    desk.shows("nothing is staged").await;
    desk.keys("Too soon");
    desk.press(KeyCode::Enter);
    desk.shows("nothing is staged to commit").await;
    desk.press(KeyCode::Esc);
    desk.keys("js");
    desk.shows("staged list.txt").await;
    desk.keys("c");
    let screen = desk.shows("commit 1 file to main").await;
    assert!(screen.contains("Too soon"), "what was written is kept:\n{screen}");
    desk.press(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    desk.keys("Shout");
    desk.alt(KeyCode::Enter);
    desk.alt(KeyCode::Enter);
    desk.app.paste("Because\nit is loud.");
    dump("commit", &desk.shows("it is loud").await);
    desk.press(KeyCode::Enter);
    desk.shows("committed ").await;
    let said = || git(&desk.root, &["log", "-1", "--format=%B"]);
    assert_eq!(said().trim(), "Shout\n\nBecause\nit is loud.");
    assert_eq!(desk.staged(), Vec::<String>::new());

    desk.shows("Shout").await;
    desk.keys("c");
    desk.alt(KeyCode::Char('a'));
    desk.shows("it is loud.").await;
    desk.keys("!");
    dump("amend", &desk.screen());
    desk.click("enter amend");
    desk.shows("amended as").await;
    let log = git(&desk.root, &["log", "--format=%B"]);
    assert!(log.starts_with("Shout\n\nBecause\nit is loud.!"), "{log}");
    assert_eq!(git(&desk.root, &["rev-list", "--count", "HEAD"]).trim(), "2");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn what_a_hook_says_is_shown_and_the_message_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let mut desk = Desk::open(WIDE).await;
    let hook = desk.root.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().expect("hooks")).expect("hooks");
    std::fs::write(
        &hook,
        "#!/bin/sh\necho 'lint: line 3'\necho 'lint: line 9'\nexit 1\n",
    )
    .expect("write");
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("a mode");
    desk.keys("js");
    desk.shows("staged list.txt").await;
    desk.keys("cWords");
    desk.press(KeyCode::Enter);
    let screen = desk.shows("lint: line 9").await;
    dump("hook", &screen);
    assert!(screen.contains("A hook refused it"), "{screen}");
    desk.press(KeyCode::Esc);
    let screen = desk.gone("lint: line 9").await;
    assert!(screen.contains("Words▏"), "{screen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn branches_are_switched_and_made_and_go_to_the_remote() {
    let mut desk = Desk::open(WIDE).await;
    desk.keys("bfix/it");
    dump("branches", &desk.shows("make fix/it").await);
    desk.press(KeyCode::Enter);
    desk.shows("on fix/it").await;
    desk.shows("fix/it · 2 changed").await;
    desk.keys("P");
    desk.shows("pushed").await;
    desk.shows("origin/fix/it").await;
    desk.keys("O");
    let screen = desk.shows("pull request from fix/it").await;
    assert!(screen.contains("the first one"), "{screen}");
    desk.press(KeyCode::Tab);
    desk.keys("Body");
    desk.alt(KeyCode::Char('d'));
    dump("pull request", &desk.shows("☑ a draft").await);
    desk.press(KeyCode::Enter);
    desk.shows("pull request opened").await;
    let sent = {
        let heard = desk.heard.lock().expect("heard");
        heard.iter().find(|f| f["op"] == "git.pr").cloned().expect("sent")
    };
    assert_eq!(
        (&sent["title"], &sent["body"], &sent["draft"]),
        (&json!("the first one"), &json!("Body"), &json!(true))
    );
    desk.keys("Fp");
    desk.shows("fetched").await;
    desk.keys("b");
    desk.click("  main");
    desk.shows("on main").await;
    assert_eq!(git(&desk.root, &["branch", "--show-current"]).trim(), "main");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_the_remote_is_ahead_of_says_to_pull() {
    let mut desk = Desk::open(WIDE).await;
    let other = desk.home.path().join("other");
    let origin = desk.home.path().join("origin.git");
    git(
        desk.home.path(),
        &[
            "clone",
            "-q",
            origin.to_str().expect("a path"),
            other.to_str().expect("a path"),
        ],
    );
    git(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
    git(&other, &["push", "-q"]);
    git(&desk.root, &["commit", "-q", "--allow-empty", "-m", "ours"]);
    desk.keys("P");
    let screen = desk.shows("p pulls what is there first").await;
    dump("rejected", &screen);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_diff_is_read_with_more_around_it_and_without_whitespace() {
    let mut desk = Desk::open(NARROW).await;
    let indented = AFTER.replace("twelve", "  twelve");
    std::fs::write(desk.root.join("list.txt"), indented).expect("write");
    desk.diff("list.txt").await;
    let screen = desk.shows("  twelve").await;
    assert!(!screen.contains("six"), "{screen}");
    desk.keys("e");
    desk.shows("six").await;
    desk.shows("· wider").await;
    desk.keys("W");
    let screen = desk.shows("whitespace ignored").await;
    dump("whitespace", &screen);
    desk.until("the last line as context", |s| s.matches("twelve").count() == 1)
        .await;
    desk.keys("nS");
    desk.shows("read with W off").await;
    assert_eq!(desk.ops(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_ticked_as_read_folds_until_it_changes() {
    let mut desk = Desk::open(NARROW).await;
    desk.diff("list.txt").await;
    desk.keys("t");
    dump("read", &desk.shows("✓ read").await);
    desk.gone("TWO").await;
    desk.press(KeyCode::Esc);
    desk.shows("untracked").await;
    desk.click("list.txt");
    let screen = desk.shows("✓ read").await;
    assert!(!screen.contains("TWO"), "still folded:\n{screen}");
    std::fs::write(desk.root.join("list.txt"), AFTER.replace("TWO", "2")).expect("write");
    desk.keys("r");
    desk.gone("✓ read").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn comments_are_kept_listed_and_sent_to_the_agent_as_one_message() {
    let mut desk = Desk::open(WIDE).await;
    desk.diff("list.txt").await;
    let (from, to) = (desk.at("TWO"), desk.at("+ new"));
    desk.mouse(MouseEventKind::Down(MouseButton::Left), from);
    desk.mouse(MouseEventKind::Drag(MouseButton::Left), to);
    desk.mouse(MouseEventKind::Up(MouseButton::Left), to);
    desk.keys("m");
    desk.shows("comment on list.txt:2-3").await;
    desk.keys("Why shout?");
    dump("comment", &desk.screen());
    desk.press(KeyCode::Enter);
    let screen = desk.shows("▌ Why shout?").await;
    dump("inline", &screen);
    assert!(screen.contains("1 comment"), "{screen}");
    // The other side of the page is the line that was there.
    desk.click("eleven");
    desk.keys("hm");
    desk.shows("comment on list.txt:11").await;
    desk.keys("Keep this.");
    desk.press(KeyCode::Enter);
    desk.shows("▌ Keep this.").await;

    // Another run of this desk still has them, and the lines may have moved since.
    let Desk { root, home, .. } = desk;
    std::fs::write(root.join("list.txt"), format!("zero\n{AFTER}")).expect("write");
    let mut desk = Desk::on(WIDE, &OPS, "blocked", home).await;
    desk.shows("2 to send").await;
    desk.diff("list.txt").await;
    dump("moved", &desk.shows("lines 2-3 · moved").await);
    desk.keys("M");
    let screen = desk.shows("list.txt:11  removed").await;
    assert!(screen.contains("claude · herdr · comingclean"), "{screen}");
    desk.keys("mAll in all.");
    desk.press(KeyCode::Enter);
    dump("review", &desk.shows("overall  All in all.").await);
    desk.keys("s");
    desk.shows("answer that first").await;

    let Desk { home, .. } = desk;
    let mut desk = Desk::on(WIDE, &OPS, "idle", home).await;
    desk.keys("M");
    desk.shows("list.txt:2-3").await;
    desk.click("send it");
    desk.shows("sent").await;
    let whole = "Review of main, 2 comments:\n\n\
        1. list.txt:2-3\n```txt\nTWO\nnew\n```\nWhy shout?\n\n\
        2. list.txt:11 (removed line)\n```txt\neleven\n```\nKeep this.\n\n\
        All in all.";
    let sent = |desk: &Desk| {
        let heard = desk.heard.lock().expect("heard");
        let inputs = heard.iter().filter(|f| f["t"] == "input" && f["pane"] == PANE);
        inputs
            .filter_map(|f| f["text"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    desk.wait("the message", |d| sent(d).len() == 2).await;
    assert_eq!(sent(&desk), [kampr_core::paste::bracketed(whole), "\r".into()]);
    let screen = desk.shows("untracked").await;
    assert!(!screen.contains("to send"), "{screen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comment_is_opened_changed_and_deleted_from_the_list() {
    let mut desk = Desk::open(WIDE).await;
    desk.diff("list.txt").await;
    desk.click("ELEVEN");
    desk.keys("mFirst");
    desk.press(KeyCode::Enter);
    desk.shows("▌ First").await;
    desk.press(KeyCode::Esc);
    desk.shows("untracked").await;
    desk.keys("M");
    desk.shows("list.txt:12").await;
    desk.press(KeyCode::Enter);
    desk.shows("▌ First").await;
    desk.shows("comment").await;
    desk.click("▌ First");
    desk.keys(" and more");
    desk.press(KeyCode::Enter);
    desk.shows("▌ First and more").await;
    desk.press(KeyCode::Esc);
    desk.shows("send to").await;
    desk.keys("x");
    desk.shows("no comments").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_committed_is_reviewed_as_what_is_not_and_goes_in_the_same_message() {
    let home = tempfile::tempdir().expect("a home");
    let root = repository(home.path());
    git(&root, &["switch", "-qc", "work"]);
    git(&root, &["commit", "-qam", "Shout"]);
    std::fs::write(root.join("other.txt"), "  a\nb\n").expect("write");
    git(&root, &["commit", "-qam", "Indent"]);
    let mut desk = Desk::on(WIDE, &OPS, "idle", home).await;
    dump("a branch", &desk.shows("everything since main").await);
    desk.click("Shout");
    let screen = desk.shows("@@").await;
    assert!(!screen.contains("six"), "{screen}");
    desk.keys("e");
    desk.shows("six").await;
    desk.click("TWO");
    desk.keys("mLoud.");
    desk.press(KeyCode::Enter);
    desk.shows("▌ Loud.").await;
    desk.keys("S");
    desk.shows("this is for what is not").await;
    desk.press(KeyCode::Esc);

    desk.shows("1 to send").await;
    desk.keys("B");
    let screen = desk.shows("all since main").await;
    let screen = if screen.contains("@@") {
        screen
    } else {
        desk.shows("▌ Loud.").await
    };
    dump("whole branch", &screen);
    assert!(
        screen.contains("2 files") && screen.contains("1 comment"),
        "{screen}"
    );
    desk.click("+ b");
    desk.keys("mAnd b.");
    desk.press(KeyCode::Enter);
    desk.shows("▌ And b.").await;
    desk.keys("W");
    desk.shows("whitespace ignored").await;
    desk.until("the indent as context", |s| {
        s.contains("+1 -0") || s.contains("1     a")
    })
    .await;
    desk.keys("We");
    desk.shows("six").await;
    desk.keys("g]t");
    desk.shows("✓ read").await;
    desk.press(KeyCode::Esc);
    desk.shows("2 to send").await;
    desk.keys("B");
    desk.shows("✓ read").await;

    desk.keys("Ms");
    let whole = "Review of work, 2 comments:\n\n\
        1. list.txt:2\n```txt\nTWO\n```\nLoud.\n\n\
        2. other.txt:2\n```txt\nb\n```\nAnd b.";
    desk.wait("the message", |d| {
        let heard = d.heard.lock().expect("heard");
        heard
            .iter()
            .any(|f| f["text"].as_str() == Some(&kampr_core::paste::bracketed(whole)))
    })
    .await;
    desk.gone("1 comment").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_takes_no_writes_is_offered_none_and_can_still_be_reviewed() {
    let mut desk = Desk::on(WIDE, &[], "working", tempfile::tempdir().expect("a home")).await;
    let screen = desk.screen();
    assert!(
        !screen.contains("commit") && !screen.contains("discard"),
        "{screen}"
    );
    desk.keys("jsuxP");
    desk.diff("list.txt").await;
    desk.keys("nSUXWe");
    let screen = desk.shows("comment").await;
    assert!(!screen.contains("stage hunk"), "{screen}");
    assert_eq!(desk.ops(), Vec::<String>::new());
}
