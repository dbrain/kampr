//! docs/33's writes, sent to a hub for a repository on a peer: real git over throwaway repositories,
//! with a home, a config and a `gh` of their own.

use crate::approvals::{answer, approval, mode};
use crate::paste_mesh::{Fixture, connect};
use kampr_auth::Role;
use kampr_journal::attach::{Between, FileRef, Reading, Source};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
printf '%s\n' "$@" > "$here/args"
case "$2" in
  view)
    said=$(cat "$here/pr" 2>/dev/null)
    [ -f "$here/slow" ] && sleep 3
    [ -n "$said" ] || exit 1
    echo "$said" ;;
  create)
    if [ -f "$here/loggedout" ]; then
      echo "To get started with GitHub CLI, please run:  gh auth login" >&2
      exit 4
    fi
    cat > "$here/body"
    echo '{"number":7,"url":"https://example.test/pull/7","state":"OPEN","isDraft":true}' > "$here/pr"
    echo "https://example.test/pull/7" ;;
esac
"#;

struct Work {
    f: Fixture,
    dir: tempfile::TempDir,
    env: Vec<(String, String)>,
    root: PathBuf,
    peer: String,
}

impl Work {
    async fn start() -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let base = dir.path().canonicalize().expect("a real path");
        for made in ["home", "bin", "work"] {
            std::fs::create_dir(base.join(made)).expect("a directory");
        }
        script(&base.join("bin/gh"), GH);
        std::fs::write(
            base.join("home/.gitconfig"),
            "[user]\n\tname = Tester\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n",
        )
        .expect("a config");
        let path = std::env::var("PATH").expect("a PATH");
        let env: Vec<(String, String)> = [
            ("HOME", base.join("home").display().to_string()),
            ("PATH", format!("{}:{path}", base.join("bin").display())),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            (
                "GIT_CONFIG_GLOBAL",
                base.join("home/.gitconfig").display().to_string(),
            ),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into();
        let given = env.clone();
        let f = Fixture::start_tweaked(|config| config.git.env = Some(given)).await;
        let peer = f.herd.peer_id().to_string();
        let work = Self {
            f,
            env,
            root: base.join("work"),
            peer,
            dir,
        };
        work.git(&["init", "-q"]);
        work
    }

    /// With one commit of `notes.md`.
    async fn committed() -> Self {
        let work = Self::start().await;
        work.put("notes.md", &lines(&[]));
        work.git(&["add", "-A"]);
        work.git(&["commit", "-qm", "first"]);
        work
    }

    fn base(&self) -> PathBuf {
        self.dir.path().canonicalize().expect("a real path")
    }

    fn put(&self, path: &str, text: &str) {
        let at = self.root.join(path);
        std::fs::create_dir_all(at.parent().expect("a parent")).expect("directories");
        std::fs::write(at, text).expect("a file");
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).expect("a file")
    }

    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .env_clear()
            .envs(self.env.iter().cloned())
            .output()
            .expect("git");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {err}");
        String::from_utf8(out.stdout)
            .expect("utf-8")
            .trim_end()
            .to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.root, args)
    }

    fn status(&self) -> String {
        self.git(&["status", "--porcelain", "-uall"])
    }

    fn hook(&self, name: &str, text: &str) {
        script(&self.root.join(".git/hooks").join(name), text);
    }

    /// A bare repository `main` is pushed to, and a second clone of it.
    fn with_remote(&self) -> (PathBuf, PathBuf) {
        let base = self.base();
        let (bare, other) = (base.join("bare.git"), base.join("other"));
        self.git_in(&base, &["init", "-q", "--bare", "bare.git"]);
        self.git(&["remote", "add", "origin", &bare.display().to_string()]);
        self.git(&["push", "-q", "-u", "origin", "main"]);
        self.git_in(&base, &["clone", "-q", "bare.git", "other"]);
        (bare, other)
    }

    async fn op_at(&mut self, root: &str, op: &str, more: Value) -> Value {
        let mut sent = more;
        sent["op"] = json!(op);
        sent["node"] = json!(self.peer);
        sent["root"] = json!(root);
        self.f.client.manage(sent).await
    }

    async fn op(&mut self, op: &str, more: Value) -> Value {
        let root = self.root.display().to_string();
        self.op_at(&root, op, more).await
    }

    async fn does(&mut self, op: &str, more: Value) -> Value {
        let ack = self.op(op, more).await;
        assert_eq!(ack["ok"], true, "{ack}");
        ack
    }

    async fn refused(&mut self, op: &str, more: Value, code: &str) -> String {
        let ack = self.op(op, more).await;
        assert_eq!((&ack["ok"], &ack["code"]), (&json!(false), &json!(code)), "{ack}");
        ack["message"].as_str().expect("words").to_string()
    }

    async fn get(&self, source: Source) -> (u16, String) {
        let reply = self.f.herd.c.get(&self.peer, &source, &[]).await;
        (reply.status, reply.text().to_string())
    }

    async fn diff(&self, path: &str, between: Between, how: Reading) -> String {
        let file = FileRef::new(self.root.join(path));
        let source = match how == Reading::default() {
            true if between == Between::Staged => Source::Staged(file),
            true => Source::Unstaged(file),
            false => Source::Read {
                file,
                between,
                reading: how,
            },
        };
        let (status, text) = self.get(source).await;
        assert_eq!(status, 200, "{text}");
        text
    }

    async fn summary(&self) -> Value {
        let (status, text) = self.get(Source::Repo(FileRef::new(&self.root))).await;
        assert_eq!(status, 200, "{text}");
        serde_json::from_str(&text).expect("json")
    }
}

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).expect("a script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("a mode");
}

/// `line 1` to `line 20`, with these changed.
fn lines(changed: &[usize]) -> String {
    (1..=20)
        .map(|n| match changed.contains(&n) {
            true => format!("LINE {n}\n"),
            false => format!("line {n}\n"),
        })
        .collect()
}

/// `diff` with only its `nth` hunk.
fn hunk(diff: &str, nth: usize) -> String {
    let at: Vec<usize> = diff.match_indices("\n@@ ").map(|(i, _)| i + 1).collect();
    let end = at.get(nth + 1).copied().unwrap_or(diff.len());
    format!("{}{}", &diff[..at[0]], &diff[at[nth]..end])
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_staged_unstaged_and_discarded_by_name_before_and_after_a_first_commit() {
    let mut w = Work::start().await;
    let odd = ["a file.txt", "two\nlines.txt", "[x]*.txt", "-n", ":(top)y"];
    for path in odd {
        w.put(path, "new\n");
    }
    w.put("x.txt", "the pattern would take this\n");

    w.does("git.stage", json!({ "paths": odd })).await;
    let staged = w.git(&["diff", "--cached", "--name-only", "-z"]);
    let mut staged: Vec<&str> = staged.split_terminator('\0').collect();
    staged.sort_unstable();
    let mut wanted = odd.to_vec();
    wanted.sort_unstable();
    assert_eq!(staged, wanted);

    w.does("git.unstage", json!({ "paths": ["[x]*.txt", "-n"] }))
        .await;
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]).lines().count(), 3);
    assert_eq!(w.read("[x]*.txt"), "new\n");
    let staged = w.diff("a file.txt", Between::Staged, Reading::default()).await;
    assert!(staged.contains("+new"), "{staged}");

    w.does("git.commit", json!({ "message": "first" })).await;
    w.put("a file.txt", "edited\n");
    std::fs::remove_file(w.root.join("two\nlines.txt")).expect("removed");
    w.does("git.stage", json!({ "paths": ["a file.txt", "two\nlines.txt"] }))
        .await;
    w.does(
        "git.unstage",
        json!({ "paths": ["a file.txt", "two\nlines.txt"] }),
    )
    .await;
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]), "");
    w.does(
        "git.discard",
        json!({ "paths": ["a file.txt", "two\nlines.txt", "[x]*.txt"] }),
    )
    .await;
    assert_eq!(w.read("a file.txt"), "new\n");
    assert_eq!(w.read("two\nlines.txt"), "new\n");
    assert!(!w.root.join("[x]*.txt").exists());
    assert_eq!(w.read("x.txt"), "the pattern would take this\n");
    w.refused("git.discard", json!({ "paths": ["a file.txt.gone"] }), "git")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_file_is_unstaged_with_the_name_it_had() {
    let mut w = Work::committed().await;
    w.git(&["mv", "notes.md", "renamed.md"]);
    w.does("git.unstage", json!({ "paths": ["renamed.md"] })).await;
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]), "");
    assert_eq!(w.status(), " D notes.md\n?? renamed.md");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_or_a_root_that_reaches_outside_the_repository_is_refused_and_touches_nothing() {
    let mut w = Work::committed().await;
    let outside = w.base().join("outside.txt");
    std::fs::write(&outside, "mine\n").expect("a file");
    std::os::unix::fs::symlink(w.base(), w.root.join("way-out")).expect("a link");
    let absolute = outside.display().to_string();
    let bad = [
        "../outside.txt",
        &absolute,
        "",
        ".",
        "a/../../outside.txt",
        ".git/config",
    ];
    for op in ["git.stage", "git.unstage", "git.discard"] {
        for path in bad {
            w.refused(op, json!({ "paths": ["notes.md", path] }), "bad_request")
                .await;
        }
        w.refused(op, json!({ "paths": [] }), "bad_request").await;
        let ack = w.op(op, json!({ "paths": ["way-out/outside.txt"] })).await;
        // To unstage what is not in the index is to do nothing.
        assert_eq!(ack["ok"], op == "git.unstage", "{op}: {ack}");
    }
    for name in ["../outside.txt", "way-out/outside.txt", ".git/config"] {
        let patch = format!("--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-mine\n+theirs\n");
        let ack = w
            .op("git.apply", json!({ "patch": patch, "to": "worktree" }))
            .await;
        assert_eq!(ack["ok"], false, "{name}: {ack}");
    }
    assert_eq!(std::fs::read_to_string(&outside).expect("still there"), "mine\n");

    w.put("sub/a.txt", "a\n");
    let sub = w.root.join("sub").display().to_string();
    let base = w.base().display().to_string();
    for root in [sub.as_str(), &base, "work", ""] {
        let ack = w.op_at(root, "git.stage", json!({ "paths": ["a.txt"] })).await;
        assert_eq!(ack["code"], "bad_request", "{root:?}: {ack}");
    }
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hunk_or_some_of_its_lines_is_staged_unstaged_and_discarded() {
    let mut w = Work::committed().await;
    // What `git apply` could not read back.
    w.git(&["config", "diff.noprefix", "true"]);
    w.put("notes.md", &lines(&[2, 3, 18]));
    let diff = w.diff("notes.md", Between::Unstaged, Reading::default()).await;

    w.does("git.apply", json!({ "patch": hunk(&diff, 1), "to": "index" }))
        .await;
    assert_eq!(w.git(&["show", ":notes.md"]) + "\n", lines(&[18]));
    assert_eq!(w.read("notes.md"), lines(&[2, 3, 18]));

    // Line 2 of the first hunk without line 3, its counts left as they were.
    let some = hunk(&diff, 0)
        .replace("-line 3\n", " line 3\n")
        .replace("+LINE 3\n", "")
        .replace("-line 2\n line 3\n+LINE 2\n", "-line 2\n+LINE 2\n line 3\n");
    w.does("git.apply", json!({ "patch": some, "to": "index" })).await;
    assert_eq!(w.git(&["show", ":notes.md"]) + "\n", lines(&[2, 18]));

    let staged = w.diff("notes.md", Between::Staged, Reading::default()).await;
    w.does(
        "git.apply",
        json!({ "patch": hunk(&staged, 1), "to": "index", "reverse": true }),
    )
    .await;
    assert_eq!(w.git(&["show", ":notes.md"]) + "\n", lines(&[2]));

    let left = w.diff("notes.md", Between::Unstaged, Reading::default()).await;
    w.does(
        "git.apply",
        json!({ "patch": hunk(&left, 1), "to": "worktree", "reverse": true }),
    )
    .await;
    assert_eq!(w.read("notes.md"), lines(&[2, 3]));

    w.put("notes.md", "all different\n");
    w.refused(
        "git.apply",
        json!({ "patch": hunk(&left, 0), "to": "worktree", "reverse": true }),
        "git_conflict",
    )
    .await;
    for (patch, to) in [("", "index"), ("not a patch", ""), ("not a patch", "stash")] {
        w.refused("git.apply", json!({ "patch": patch, "to": to }), "bad_request")
            .await;
    }
    w.refused(
        "git.apply",
        json!({ "patch": "not a patch", "to": "index" }),
        "git",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_takes_the_index_and_says_which_it_made() {
    let mut w = Work::start().await;
    w.refused(
        "git.commit",
        json!({ "message": "nothing" }),
        "git_nothing_staged",
    )
    .await;
    w.put("a.txt", "a\n");
    w.refused(
        "git.commit",
        json!({ "message": "nothing staged" }),
        "git_nothing_staged",
    )
    .await;
    w.does("git.stage", json!({ "paths": ["a.txt"] })).await;
    w.refused("git.commit", json!({ "message": "  " }), "bad_request")
        .await;

    let message = "A subject\n\n# not a comment\n-m \"quoted\" $(id)";
    let ack = w.does("git.commit", json!({ "message": message })).await;
    assert_eq!(ack["sha"], json!(w.git(&["rev-parse", "HEAD"])), "{ack}");
    assert_eq!(w.git(&["log", "-1", "--format=%B"]).trim_end(), message);

    w.put("a.txt", "b\n");
    w.does("git.stage", json!({ "paths": ["a.txt"] })).await;
    let amended = w
        .does("git.commit", json!({ "message": "", "amend": true }))
        .await;
    assert_ne!(amended["sha"], ack["sha"]);
    assert_eq!(w.git(&["log", "-1", "--format=%B"]).trim_end(), message);
    w.does("git.commit", json!({ "message": "Reworded", "amend": true }))
        .await;
    assert_eq!(w.git(&["log", "--format=%s"]), "Reworded");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_nobody_is_named_for_or_a_hook_refuses_says_which() {
    let mut w = Work::committed().await;
    w.put("notes.md", "changed\n");
    w.does("git.stage", json!({ "paths": ["notes.md"] })).await;

    w.hook(
        "pre-commit",
        "#!/bin/sh\ngit rev-parse --verify -q nothing\nprintf '\\033[31mlint failed\\033[0m\\n'\nexit 1\n",
    );
    let said = w
        .refused("git.commit", json!({ "message": "m" }), "git_hook")
        .await;
    assert_eq!(said, "lint failed");
    w.hook("pre-commit", "#!/bin/sh\nexit 1\n");
    let said = w
        .refused("git.commit", json!({ "message": "m" }), "git_hook")
        .await;
    assert_eq!(said, "the pre-commit hook refused and said nothing");
    // What fails inside a hook that lets the commit go on is not the hook refusing.
    w.hook("pre-commit", "#!/bin/sh\ngit -c alias.x='!false' x\nexit 0\n");
    w.git(&["config", "commit.gpgSign", "true"]);
    w.git(&["config", "gpg.program", "false"]);
    let said = w.refused("git.commit", json!({ "message": "m" }), "git").await;
    assert!(said.contains("sign"), "{said}");
    std::fs::remove_file(w.root.join(".git/hooks/pre-commit")).expect("removed");

    std::fs::write(
        w.base().join("home/.gitconfig"),
        "[user]\n\tuseConfigOnly = true\n",
    )
    .expect("a config");
    w.refused("git.commit", json!({ "message": "m" }), "git_identity")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_branch_is_made_and_switched_to_unless_it_would_lose_a_change() {
    let mut w = Work::committed().await;
    w.does("git.switch", json!({ "branch": "topic/one", "create": true }))
        .await;
    assert_eq!(w.git(&["branch", "--show-current"]), "topic/one");
    w.put("notes.md", "topic\n");
    w.git(&["commit", "-qam", "on topic"]);
    w.put("notes.md", "not committed\n");
    let said = w.refused("git.switch", json!({ "branch": "main" }), "git").await;
    assert!(said.contains("notes.md"), "{said}");
    w.does("git.discard", json!({ "paths": ["notes.md"] })).await;
    w.does("git.switch", json!({ "branch": "main" })).await;
    assert_eq!(w.git(&["branch", "--show-current"]), "main");
    for branch in ["", "-c", "--detach"] {
        w.refused("git.switch", json!({ "branch": branch }), "bad_request")
            .await;
    }
    w.refused("git.switch", json!({ "branch": "nowhere" }), "git")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_sends_one_branch_and_is_refused_once_the_remote_has_moved_on() {
    let mut w = Work::committed().await;
    w.refused("git.push", json!({}), "git").await;
    let (bare, other) = w.with_remote();
    w.git(&["config", "push.default", "matching"]);
    w.git(&["config", "remote.origin.push", "+refs/heads/*:refs/heads/*"]);

    w.git(&["commit", "-q", "--allow-empty", "-m", "only on main"]);
    let main = w.git_in(&bare, &["rev-parse", "main"]);
    w.does("git.switch", json!({ "branch": "topic", "create": true }))
        .await;
    w.does("git.push", json!({})).await;
    assert_eq!(
        w.git_in(&bare, &["rev-parse", "topic"]),
        w.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(
        w.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/topic"
    );
    assert_eq!(w.git_in(&bare, &["rev-parse", "main"]), main);

    w.does("git.switch", json!({ "branch": "main" })).await;
    w.git_in(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
    w.git_in(&other, &["push", "-q"]);
    let theirs = w.git_in(&bare, &["rev-parse", "main"]);
    w.refused("git.push", json!({}), "git_rejected").await;
    w.refused("git.pull", json!({}), "git_rejected").await;
    assert_eq!(w.git_in(&bare, &["rev-parse", "main"]), theirs);

    w.git(&["reset", "-q", "--hard", "origin/main~1"]);
    w.does("git.fetch", json!({})).await;
    assert_eq!(w.summary().await["behind"], 1);
    w.does("git.pull", json!({})).await;
    assert_eq!(w.git(&["rev-parse", "HEAD"]), theirs);

    w.hook("pre-push", "#!/bin/sh\necho 'tests failed' >&2\nexit 1\n");
    w.git(&["commit", "-q", "--allow-empty", "-m", "mine"]);
    let said = w.refused("git.push", json!({}), "git_hook").await;
    assert!(said.contains("tests failed"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_that_wants_a_login_is_told_from_any_other_failure() {
    let mut w = Work::committed().await;
    w.git(&["remote", "add", "origin", "ssh://somewhere.test/x.git"]);
    script(
        &w.base().join("bin/refusing"),
        "#!/bin/sh\necho \"$@\" > \"$(dirname \"$0\")/ssh-args\"\necho 'me@somewhere.test: Permission denied (publickey).' >&2\nexit 255\n",
    );
    let refusing = w.base().join("bin/refusing").display().to_string();
    w.git(&["config", "core.sshCommand", &refusing]);
    w.refused("git.push", json!({}), "git_auth").await;
    let asked = std::fs::read_to_string(w.base().join("bin/ssh-args")).expect("ssh ran");
    assert!(asked.contains("BatchMode=yes"), "{asked}");

    let gone = w.base().join("gone.git").display().to_string();
    w.git(&["remote", "set-url", "origin", &gone]);
    w.refused("git.push", json!({}), "git").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_pushes_first_and_is_then_in_the_summary() {
    let mut w = Work::committed().await;
    let (bare, _) = w.with_remote();
    w.does("git.switch", json!({ "branch": "topic", "create": true }))
        .await;
    w.git(&["commit", "-q", "--allow-empty", "-m", "work"]);
    assert!(w.summary().await.get("pr").is_none());
    let asks = json!({ "title": "-T itle", "body": "A body\n", "draft": true, "base": "main" });

    w.refused("git.pr", json!({ "title": " " }), "bad_request").await;
    std::fs::write(w.base().join("bin/loggedout"), "").expect("a mark");
    w.refused("git.pr", asks.clone(), "git_auth").await;
    std::fs::remove_file(w.base().join("bin/loggedout")).expect("removed");

    let ack = w.does("git.pr", asks).await;
    assert_eq!(ack["url"], "https://example.test/pull/7", "{ack}");
    assert_eq!(
        w.git_in(&bare, &["rev-parse", "topic"]),
        w.git(&["rev-parse", "HEAD"])
    );
    let args = std::fs::read_to_string(w.base().join("bin/args")).expect("gh ran");
    assert!(args.contains("--title=-T itle\n--draft\n--base=main\n"), "{args}");
    let body = std::fs::read_to_string(w.base().join("bin/body")).expect("a body");
    assert_eq!(body, "A body\n");
    let pr = json!({ "number": 7, "url": "https://example.test/pull/7", "state": "open", "draft": true });
    assert_eq!(w.summary().await["pr"], pr);
}

/// GitHub can take longer than a summary waits, and can be asked before the pull request is opened
/// and answer after.
#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_just_opened_is_known_however_slowly_github_answers() {
    let mut w = Work::committed().await;
    w.with_remote();
    w.does("git.switch", json!({ "branch": "topic", "create": true }))
        .await;
    std::fs::write(w.base().join("bin/slow"), "").expect("a mark");
    assert!(w.summary().await.get("pr").is_none());
    w.does("git.pr", json!({ "title": "it", "draft": true })).await;
    let pr = json!({ "number": 7, "url": "https://example.test/pull/7", "state": "open", "draft": true });
    assert_eq!(w.summary().await["pr"], pr);
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert_eq!(w.summary().await["pr"], pr, "the older answer won");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_says_what_is_under_way_and_a_merge_is_finished_by_a_commit() {
    let mut w = Work::committed().await;
    let summary = w.summary().await;
    assert_eq!(summary["remote"], false, "{summary}");
    assert!(summary.get("doing").is_none(), "{summary}");
    w.with_remote();
    w.git(&["switch", "-q", "-c", "topic"]);
    w.put("notes.md", "theirs\n");
    w.git(&["commit", "-qam", "theirs"]);
    w.git(&["switch", "-q", "main"]);
    w.put("notes.md", "ours\n");
    w.git(&["commit", "-qam", "ours"]);
    let merge = Command::new("git")
        .current_dir(&w.root)
        .args(["merge", "-q", "topic"])
        .env_clear()
        .envs(w.env.iter().cloned())
        .output()
        .expect("git");
    assert!(!merge.status.success());

    let summary = w.summary().await;
    assert_eq!(summary["doing"], "merge", "{summary}");
    assert_eq!(summary["remote"], true, "{summary}");
    assert_eq!(summary["changes"][0]["conflict"], true, "{summary}");
    let mut branches = summary["branches"].as_array().expect("branches").clone();
    branches.sort_by_key(|b| b["name"].to_string());
    let wanted = json!([
        { "name": "main", "upstream": "origin/main", "current": true },
        { "name": "topic", "upstream": null, "current": false },
    ]);
    assert_eq!(json!(branches), wanted);

    w.refused("git.commit", json!({ "message": "too soon" }), "git")
        .await;
    // Resolved as ours, so nothing differs from HEAD and there is still a commit to make.
    w.put("notes.md", "ours\n");
    w.does("git.stage", json!({ "paths": ["notes.md"] })).await;
    w.does("git.commit", json!({ "message": "Merge topic" })).await;
    assert_eq!(w.git(&["log", "-1", "--format=%p"]).split(' ').count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_counts_the_lines_of_each_change_as_its_own_diff_shows_them() {
    let w = Work::committed().await;
    let counted = |summary: &Value| (summary["added"].as_u64(), summary["removed"].as_u64());
    assert_eq!(counted(&w.summary().await), (Some(0), Some(0)));

    w.put("moved.md", "one\ntwo\nthree\n");
    w.git(&["add", "-A"]);
    w.git(&["commit", "-qm", "second"]);
    // Staged and then edited again is a diff in each list, both of them read.
    w.put("notes.md", &lines(&[3]));
    w.git(&["add", "-A"]);
    w.put("notes.md", &lines(&[3, 10]));
    assert_eq!(counted(&w.summary().await), (Some(2), Some(2)));

    // A renamed file is asked for by the name it has now, where all of it is new.
    w.git(&["mv", "moved.md", "here.md"]);
    assert_eq!(counted(&w.summary().await), (Some(5), Some(2)));

    w.put("new/a file.txt", "one\ntwo");
    w.put("new/empty.txt", "");
    std::fs::write(w.root.join("new/picture"), b"\x00\n\n").expect("a file");
    std::os::unix::fs::symlink("nowhere", w.root.join("new/dangling")).expect("a link");
    assert_eq!(counted(&w.summary().await), (Some(7), Some(2)));

    w.git(&["reset", "-q", "--hard"]);
    w.git(&["clean", "-qfd"]);
    w.git(&["switch", "-q", "-c", "topic"]);
    w.put("moved.md", "theirs\n");
    w.git(&["commit", "-qam", "theirs"]);
    w.git(&["switch", "-q", "main"]);
    w.put("moved.md", "ours\n");
    w.git(&["commit", "-qam", "ours"]);
    let merge = Command::new("git")
        .current_dir(&w.root)
        .args(["merge", "-q", "topic"])
        .env_clear()
        .envs(w.env.iter().cloned())
        .output()
        .expect("git");
    assert!(!merge.status.success());
    // Three markers and their line, against this branch's side.
    assert_eq!(counted(&w.summary().await), (Some(4), Some(0)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_diff_is_read_without_whitespace_and_with_more_around_it() {
    let w = Work::committed().await;
    w.put("notes.md", &lines(&[10]).replace("line 2\n", "  line 2\n"));
    let reading = |ignore_whitespace, context| Reading {
        ignore_whitespace,
        context,
    };
    let whole = w.diff("notes.md", Between::Head, reading(true, Some(100))).await;
    assert!(
        whole.contains("+LINE 10") && !whole.contains("+  line 2"),
        "{whole}"
    );
    assert!(whole.contains(" line 20"), "{whole}");
    let tight = w
        .diff("notes.md", Between::Unstaged, reading(false, Some(0)))
        .await;
    assert_eq!(tight.matches("\n@@ ").count(), 2, "{tight}");
    w.put("notes.md", &lines(&[]).replace("line 2\n", "  line 2\n"));
    assert_eq!(w.diff("notes.md", Between::Head, reading(true, None)).await, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_branch_is_read_as_one_patch_from_where_it_left_its_base() {
    let w = Work::committed().await;
    let branch = |reading| Source::Branch {
        root: FileRef::new(&w.root),
        reading,
    };
    let without = Reading {
        ignore_whitespace: true,
        context: None,
    };
    assert!(w.summary().await.get("base").is_none());
    assert_eq!(w.get(branch(Reading::default())).await.0, 404);

    w.git(&["switch", "-q", "-c", "topic"]);
    assert_eq!(w.summary().await["base"], "main");
    assert_eq!(
        w.get(branch(Reading::default())).await.0,
        404,
        "nothing committed yet"
    );
    let (_, other) = w.with_remote();
    assert_eq!(w.summary().await["base"], "origin/main");

    w.put("notes.md", &lines(&[10]));
    w.git(&["commit", "-qam", "one"]);
    w.put("spaced.md", "a\n");
    w.git(&["add", "-A"]);
    w.git(&["commit", "-qm", "two"]);
    w.put("notes.md", &lines(&[10]).replace("line 2\n", "  line 2\n"));
    w.git(&["commit", "-qam", "three"]);
    w.put("notes.md", "not committed\n");
    std::fs::write(other.join("theirs.md"), "theirs\n").expect("a file");
    w.git_in(&other, &["add", "-A"]);
    w.git_in(&other, &["commit", "-qm", "theirs"]);
    w.git_in(&other, &["push", "-q"]);
    w.git(&["fetch", "-q"]);

    let (status, patch) = w.get(branch(Reading::default())).await;
    assert_eq!(status, 200, "{patch}");
    for there in ["2 files changed", "+LINE 10", "+a\n", "+  line 2\n"] {
        assert!(patch.contains(there), "{there:?} is not in {patch}");
    }
    for not_there in ["theirs", "not committed"] {
        assert!(!patch.contains(not_there), "{not_there:?} is in {patch}");
    }
    let (_, patch) = w.get(branch(without)).await;
    assert!(
        patch.contains("+LINE 10") && !patch.contains("+  line 2"),
        "{patch}"
    );

    let sha = w.git(&["rev-parse", "HEAD"]);
    let commit = |reading| Source::Commit {
        repo: FileRef::new(&w.root),
        sha: sha.clone(),
        reading,
    };
    let (_, patch) = w.get(commit(Reading::default())).await;
    assert!(patch.contains("+  line 2\n"), "{patch}");
    let (status, patch) = w.get(commit(without)).await;
    assert!(
        status == 200 && patch.contains("three") && !patch.contains("+  line 2"),
        "{patch}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_names_the_ops_and_writes_them_down_and_a_read_only_device_has_none() {
    let mut w = Work::committed().await;
    let peer = w.peer.clone();
    let node =
        w.f.client
            .until("the peer", |c| c.nodes.get(&peer).cloned())
            .await;
    let ops: Vec<&str> = node["ops"]
        .as_array()
        .expect("ops")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let git: Vec<&str> = ops.into_iter().filter(|op| op.starts_with("git.")).collect();
    assert_eq!(
        git,
        [
            "git.apply",
            "git.commit",
            "git.discard",
            "git.fetch",
            "git.pr",
            "git.pull",
            "git.push",
            "git.stage",
            "git.switch",
            "git.unstage",
            "git.where"
        ]
    );

    w.put("notes.md", "changed\n");
    let op = json!({
        "op": "git.stage", "node": peer, "root": w.root.display().to_string(), "paths": ["notes.md"],
    });
    let mut reader = connect(&w.f.herd, Role::Readonly).await;
    let ack = reader.manage(op.clone()).await;
    assert_eq!(ack["code"], "not_writer", "{ack}");
    assert_eq!(w.status(), " M notes.md");

    let ack = w.f.client.manage(op).await;
    assert_eq!(ack["ok"], true, "{ack}");
    w.does("git.commit", json!({ "message": "Written down" })).await;
    for node in [&w.f.herd.c.h.node, &w.f.herd.peer] {
        let log = std::fs::read_to_string(node.state_dir.join("audit.jsonl")).expect("a log");
        for wanted in ["\"paths\":[\"notes.md\"]", "\"message\":\"Written down\""] {
            assert!(log.contains(wanted), "{wanted} is not in {log}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_writes_wait_for_a_person_who_is_told_what_each_would_do() {
    let mut w = Work::committed().await;
    let mut agent = connect(&w.f.herd, Role::Agent).await;
    mode(&w.f, "ask_each").await;
    let (peer, root) = (w.peer.clone(), w.root.display().to_string());
    let commit = |message: &str| {
        json!({
            "op": "git.commit", "node": peer, "root": root, "message": message,
        })
    };
    w.put("notes.md", "changed\n");
    w.git(&["add", "-A"]);

    let ack = agent.manage(commit("Good")).await;
    assert_eq!(ack["code"], "approval_required", "{ack}");
    let id = ack["approval"].as_str().expect("an approval").to_string();
    let seen = approval(&mut w.f.client, &id, "pending").await;
    let wanted = format!("git.commit \"Good\" · in {root}");
    assert_eq!(seen["summary"], json!(wanted), "{seen}");

    answer(&mut w.f, &id, "allow").await;
    approval(&mut agent, &id, "allowed").await;
    let other = agent.manage(commit("Something else")).await;
    assert_eq!(other["code"], "approval_required", "{other}");
    let ack = agent.manage(commit("Good")).await;
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(w.git(&["log", "-1", "--format=%s"]), "Good");

    // Always is for this repository, and another on the same machine still asks.
    let ack = agent.manage(commit("Again")).await;
    let id = ack["approval"].as_str().expect("an approval").to_string();
    answer(&mut w.f, &id, "always").await;
    approval(&mut agent, &id, "allowed").await;
    for message in ["Again", "And again"] {
        let ack = agent.manage(commit(message)).await;
        assert_ne!(ack["code"], "approval_required", "{ack}");
    }
    let other = w.base().join("elsewhere");
    std::fs::create_dir(&other).expect("a directory");
    w.git_in(&other, &["init", "-q"]);
    let mut elsewhere = commit("Again");
    elsewhere["root"] = json!(other.display().to_string());
    let ack = agent.manage(elsewhere).await;
    assert_eq!(ack["code"], "approval_required", "{ack}");
}
