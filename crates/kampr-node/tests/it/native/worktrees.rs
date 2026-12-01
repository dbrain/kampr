//! The worktrees a repository has, and taking one away.

use super::structure::{git, repo, repo_at, resolved};
use super::*;
use crate::paste_mesh::Fixture;

async fn listed(client: &mut Client, at: Value) -> Vec<Value> {
    let mut op = json!({ "op": "worktree.list" });
    for (k, v) in at.as_object().unwrap() {
        op[k] = v.clone();
    }
    let ack = client.manage(op).await;
    assert_eq!(ack["ok"], json!(true), "{ack}");
    ack["worktrees"].as_array().expect("worktrees").clone()
}

fn at_path<'a>(trees: &'a [Value], path: &Path) -> Option<&'a Value> {
    let path = std::fs::canonicalize(path).ok()?;
    trees
        .iter()
        .find(|t| std::fs::canonicalize(t["path"].as_str().unwrap()).is_ok_and(|p| p == path))
}

#[tokio::test]
async fn a_repositorys_worktrees_are_listed_with_what_is_open_and_dirty_in_each() {
    let h = Harness::start().await;
    let repo = repo(&h);
    let mut client = h.client().await;
    let (_, inside) = client
        .made(json!({ "op": "worktree.create", "cwd": repo, "branch": "feat/y" }))
        .await;
    let linked = resolved(&inside["cwd"]);
    let spare = h.work().join("spare");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "spare", spare.to_str().unwrap()],
    );
    std::fs::write(spare.join("new.txt"), "x").unwrap();

    let trees = listed(&mut client, json!({ "node": NODE, "cwd": repo })).await;
    assert_eq!(trees.len(), 3, "{trees:?}");
    let main = at_path(&trees, &repo).expect("the main worktree");
    assert_eq!((&main["main"], &main["dirty"]), (&json!(true), &json!(false)));
    let tree = at_path(&trees, &linked).expect("the linked worktree");
    assert_eq!(tree["branch"], "feat/y", "{tree}");
    assert_eq!((&tree["main"], &tree["dirty"]), (&json!(false), &json!(false)));
    assert_eq!(tree["open"], inside["id"], "{tree}");
    let tree = at_path(&trees, &spare).expect("the spare worktree");
    assert_eq!(tree["dirty"], json!(true), "{tree}");
    assert!(tree["open"].is_null(), "{tree}");

    let by_pane = listed(&mut client, json!({ "at": inside["id"] })).await;
    assert_eq!(by_pane.len(), 3, "the pane says which repository: {by_pane:?}");

    let outside = client
        .manage(json!({ "op": "worktree.list", "node": NODE, "cwd": "/" }))
        .await;
    assert_eq!(outside["ok"], json!(false), "{outside}");
}

#[tokio::test]
async fn a_worktree_is_removed_only_when_it_is_linked_clean_and_nobody_is_in_it() {
    let h = Harness::start().await;
    let repo = repo(&h);
    let mut client = h.client().await;
    let (_, inside) = client
        .made(json!({ "op": "worktree.create", "cwd": repo, "branch": "feat/y" }))
        .await;
    let linked = resolved(&inside["cwd"]);
    let remove = |path: &Path| json!({ "op": "worktree.remove", "node": NODE, "path": path });

    let lived_in = client.manage(remove(&linked)).await;
    assert_eq!(lived_in["ok"], json!(false), "{lived_in}");
    assert!(
        lived_in["message"].as_str().unwrap().contains("feat/y"),
        "the session in it is named: {lived_in}"
    );
    client
        .manage(json!({ "op": "native.close", "at": inside["id"] }))
        .await;
    client.gone(inside["id"].as_str().unwrap()).await;

    std::fs::create_dir(linked.join("sub")).unwrap();
    for (path, why) in [
        (repo.clone(), "the main worktree"),
        (linked.join("sub"), "a directory inside one"),
        (h.work(), "a directory git does not list"),
    ] {
        let mut op = remove(&path);
        op["force"] = json!(true);
        let refused = client.manage(op).await;
        assert_eq!(refused["ok"], json!(false), "{why}: {refused}");
        assert!(path.exists(), "{why}");
    }

    std::fs::write(linked.join("one.txt"), "x").unwrap();
    std::fs::write(linked.join("sub/two.txt"), "x").unwrap();
    let dirty = client.manage(remove(&linked)).await;
    assert_eq!(dirty["ok"], json!(false), "{dirty}");
    assert_eq!(dirty["code"], "worktree_dirty", "{dirty}");
    assert!(
        dirty["message"].as_str().unwrap().contains("2 changed files"),
        "{dirty}"
    );
    assert!(linked.join("one.txt").exists());

    let mut force = remove(&linked);
    force["force"] = json!(true);
    let gone = client.manage(force).await;
    assert_eq!(gone["ok"], json!(true), "{gone}");
    assert!(!linked.exists());
    assert!(
        git(&repo, &["branch"]).contains("feat/y"),
        "the branch is not the worktree"
    );
    assert_eq!(
        listed(&mut client, json!({ "node": NODE, "cwd": repo }))
            .await
            .len(),
        1
    );
}

/// What is nowhere but in the worktree is counted before it goes: a commit made on a detached head,
/// which no branch has, and the files git ignores, which do not block but are named. A worktree whose
/// directory somebody deleted is listed as gone and can be taken off git's list.
async fn what_a_removal_takes_is_said(client: &mut Client, node: &str) {
    let dir = Harness::home();
    let at = dir.path().join("repo");
    repo_at(&at);
    let add = |name: &str, how: &[&str]| {
        let path = dir.path().join(name);
        let mut args = vec!["worktree", "add", "-q"];
        args.extend(how);
        args.push(path.to_str().unwrap());
        git(&at, &args);
        path
    };
    let commit = |tree: &Path| {
        git(
            tree,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                &format!("only in {}", tree.display()),
            ],
        )
    };
    let loose = add("loose", &["--detach"]);
    let kept = add("kept", &["--detach"]);
    let secret = add("secret", &["-b", "secret"]);
    let gone = add("gone", &["-b", "gone"]);
    let lost = add("lost", &["--detach"]);
    for tree in [&loose, &loose, &kept, &lost] {
        commit(tree);
    }
    git(&kept, &["branch", "kept"]);
    std::fs::write(at.join(".git/info/exclude"), ".env\ntarget/\n").unwrap();
    std::fs::write(secret.join(".env"), "x").unwrap();
    std::fs::create_dir(secret.join("target")).unwrap();
    std::fs::write(secret.join("target/a"), "x").unwrap();
    std::fs::write(secret.join("target/b"), "x").unwrap();
    std::fs::write(loose.join(".env"), "x").unwrap();
    for tree in [&gone, &lost] {
        std::fs::remove_dir_all(tree).unwrap();
    }

    let trees = listed(client, json!({ "node": node, "cwd": at })).await;
    let of = |name: &str| {
        let found = trees.iter().find(|t| t["path"].as_str().unwrap().ends_with(name));
        found.unwrap_or_else(|| panic!("{name}: {trees:?}"))
    };
    for (name, commits, ignored, missing) in [
        ("/repo", json!(null), json!(null), json!(null)),
        ("/loose", json!(2), json!(".env"), json!(null)),
        ("/kept", json!(null), json!(null), json!(null)),
        ("/secret", json!(null), json!(".env, target/"), json!(null)),
        ("/gone", json!(null), json!(null), json!(true)),
        ("/lost", json!(1), json!(null), json!(true)),
    ] {
        let tree = of(name);
        assert_eq!(
            (&tree["commits"], &tree["ignored"], &tree["gone"], &tree["dirty"]),
            (&commits, &ignored, &missing, &json!(false)),
            "{tree}"
        );
    }

    // As a Mac's /tmp is: the name a client has is not the one git lists.
    std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
    let linked = dir.path().join("link/lost");
    let remove = |path: &Path, force: bool| json!({ "op": "worktree.remove", "node": node, "path": path, "cwd": at, "force": force });
    for (tree, why) in [
        (
            &loose,
            "this worktree has 2 commits on no branch, which removing it would lose; it also deletes ignored files: .env",
        ),
        (
            &lost,
            "this worktree has 1 commit on no branch, which removing it would lose",
        ),
        (
            &linked,
            "this worktree has 1 commit on no branch, which removing it would lose",
        ),
    ] {
        let refused = client.manage(remove(tree, false)).await;
        assert_eq!(
            (&refused["code"], &refused["message"]),
            (&json!("worktree_dirty"), &json!(why)),
            "{refused}"
        );
    }
    assert!(loose.exists());
    let mut unsaid = remove(&gone, false);
    unsaid.as_object_mut().unwrap().remove("cwd");
    let refused = client.manage(unsaid).await;
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|m| m.contains("no longer there")),
        "{refused}"
    );
    for (tree, force) in [
        (&gone, false),
        (&lost, true),
        (&secret, false),
        (&kept, false),
        (&loose, true),
    ] {
        let ack = client.manage(remove(tree, force)).await;
        assert_eq!(ack["ok"], json!(true), "{tree:?}: {ack}");
        assert!(!tree.exists(), "{tree:?}");
    }
    assert_eq!(listed(client, json!({ "node": node, "cwd": at })).await.len(), 1);
    assert!(
        git(&at, &["branch"]).contains("gone"),
        "the branch is not the worktree"
    );
}

#[tokio::test]
async fn a_removal_says_what_only_that_worktree_has() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    what_a_removal_takes_is_said(&mut client, NODE).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removal_on_a_peer_says_what_only_that_worktree_has() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id();
    what_a_removal_takes_is_said(&mut f.client, &peer).await;
}

/// A herdr that is there and does not answer may have a pane in the worktree. One that is not there
/// has none.
#[tokio::test]
async fn a_herdr_that_does_not_answer_keeps_a_worktree_from_being_removed() {
    #[derive(Debug)]
    enum Herdr {
        Absent,
        Refusing,
        Silent,
    }
    for herdr in [Herdr::Silent, Herdr::Refusing, Herdr::Absent] {
        let h = Harness::start_with(Harness::home(), |c| c.herdr.enabled = Some(true)).await;
        let socket = PathBuf::from(&h.node.config.herdr.socket);
        let _listening = match herdr {
            Herdr::Absent => None,
            Herdr::Refusing => {
                drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
                None
            }
            Herdr::Silent => {
                let listener = tokio::net::UnixListener::bind(&socket).unwrap();
                Some(tokio::spawn(async move {
                    while let Ok((stream, _)) = listener.accept().await {
                        drop(stream);
                    }
                }))
            }
        };
        let repo = repo(&h);
        let spare = h.work().join("spare");
        git(
            &repo,
            &["worktree", "add", "-q", "-b", "spare", spare.to_str().unwrap()],
        );
        let mut client = h.client().await;
        let ack = client
            .manage(json!({ "op": "worktree.remove", "node": NODE, "path": spare, "provider": "native" }))
            .await;
        let kept = matches!(herdr, Herdr::Silent);
        assert_eq!(
            (&ack["ok"], spare.exists()),
            (&json!(!kept), kept),
            "{herdr:?}: {ack}"
        );
        if kept {
            assert_eq!(ack["code"], "herdr_unavailable", "{ack}");
        }
    }
}
