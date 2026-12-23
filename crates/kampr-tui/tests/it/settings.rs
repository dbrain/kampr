//! `tui.toml`: what a desk reads from it, what it says it could not, and how it writes it back.

use crate::rebind::launched;
use crate::shell::painted;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_tui::prefs::Prefs;
use std::path::Path;

const FIELDS: [(&str, &str, &str); 5] = [
    ("order", "order = \"priority\"", "order = \"sideways\""),
    ("sidebar", "sidebar = 31", "sidebar = \"wide\""),
    (
        "toast",
        "[toast]\n# quiet\ndelivery = \"off\" # always\n",
        "[toast]\n# quiet\ndelivery = \"shout\" # always\n",
    ),
    (
        "recent",
        "[recent]\n\"http://hub\" = [\"01JNODE/w1:p9\"]\n",
        "[recent]\n\"http://hub\" = 3\n",
    ),
    (
        "hosts",
        "[hosts.01JNODE]\narea = \"containers\"\nstopped = true\n",
        "[hosts.01JNODE]\narea = \"containers\"\nstopped = \"yes\"\n",
    ),
];

const KEYS: &str = "[keys]\nprefix = \"ctrl+a\" # by the thumb\n";

fn config(bad: Option<&str>) -> String {
    let mut text: String = FIELDS
        .iter()
        .map(|(name, good, broken)| format!("{}\n", if bad == Some(name) { broken } else { good }))
        .collect();
    text.push_str(KEYS);
    text
}

fn read(dir: &Path) -> String {
    std::fs::read_to_string(Prefs::path(dir)).expect("read back")
}

#[tokio::test]
async fn one_bad_value_costs_only_itself_and_is_never_written_over() {
    let good = Prefs::default();
    for (name, _, broken) in FIELDS {
        let (mut app, _client, _conn, dir) = launched(&config(Some(name))).await;
        let screen = painted(&mut app, 200, 30);
        assert!(
            screen.contains(&format!("tui.toml · {name}: ")),
            "{name}:\n{screen}"
        );

        app.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        let footer = painted(&mut app, 200, 30);
        assert!(footer.contains("ctrl+a send prefix"), "{name}:\n{footer}");
        app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        let help = painted(&mut app, 110, 160);
        assert!(help.contains(&format!("{name}: ")), "{name}:\n{help}");

        let mut prefs = Prefs::load(dir.path());
        assert_eq!(prefs.order == good.order, name == "order", "{name}");
        assert_eq!(prefs.sidebar, (name != "sidebar").then_some(31), "{name}");
        assert_eq!(prefs.toast.is_some(), name != "toast", "{name}");
        assert_eq!(prefs.recent("http://hub").is_empty(), name == "recent", "{name}");
        assert_eq!(prefs.hosts.stopped("01JNODE"), name != "hosts", "{name}");
        prefs.viewed("http://hub", "01JNODE/w1:p1");
        prefs.sidebar = Some(44);
        prefs.save(dir.path()).expect("saved");

        let kept = read(dir.path());
        assert!(kept.contains(broken.trim_end()), "{name}:\n{kept}");
        assert!(kept.contains(KEYS), "{name}:\n{kept}");
        assert!(kept.contains("# quiet\ndelivery"), "{name}:\n{kept}");
        assert_eq!(
            kept.contains("sidebar = 44"),
            name != "sidebar",
            "{name}:\n{kept}"
        );
        assert_eq!(
            kept.contains("order = \"priority\""),
            name != "order",
            "{name}:\n{kept}"
        );
        assert_eq!(
            kept.contains("area = \"containers\"\nstopped = true"),
            name != "hosts",
            "{name}:\n{kept}"
        );
        assert_eq!(
            kept.contains("\"01JNODE/w1:p1\""),
            name != "recent",
            "{name}:\n{kept}"
        );
    }
}

#[tokio::test]
async fn a_hand_written_toast_is_read_and_left_exactly_as_it_is() {
    let (_app, _client, _conn, dir) = launched(&config(None)).await;
    let mut prefs = Prefs::load(dir.path());
    assert_eq!(prefs.problems, Vec::<String>::new());
    prefs.viewed("http://hub", "01JNODE/w1:p1");
    prefs.toast = None;
    prefs.save(dir.path()).expect("saved");
    assert!(read(dir.path()).contains(FIELDS[2].1), "{}", read(dir.path()));
}

#[tokio::test]
async fn a_file_that_is_not_toml_is_said_at_startup_and_never_written() {
    let broken = format!("{}[keys\n", config(None));
    let (mut app, _client, _conn, dir) = launched(&broken).await;
    let screen = painted(&mut app, 200, 30);
    let line = broken.lines().count();
    assert!(
        screen.contains(&format!("tui.toml · line {line} is not TOML")),
        "{screen}"
    );
    assert_eq!(read(dir.path()), broken);

    // Mended while kampr runs: what is in it was never read, so a save would still lose it.
    std::fs::write(Prefs::path(dir.path()), config(None)).expect("mended");
    app.clicked(kampr_tui::mouse::Click::Order);
    assert_eq!(read(dir.path()), config(None));
}

#[cfg(unix)]
#[test]
fn a_save_replaces_the_file_whole_and_keeps_the_link_and_the_mode() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().expect("a config dir");
    let dotfiles = tempfile::tempdir().expect("somewhere else");
    let real = dotfiles.path().join("kampr.toml");
    std::fs::write(&real, KEYS).expect("written");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).expect("a mode");
    symlink(&real, Prefs::path(dir.path())).expect("a link");

    let mut prefs = Prefs::load(dir.path());
    for n in 0..20 {
        prefs.viewed("http://hub", &format!("01JNODE/w1:p{n}"));
    }
    prefs.save(dir.path()).expect("saved");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = std::thread::spawn({
        let (real, done) = (real.clone(), done.clone());
        move || {
            let mut short = 0;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let text = std::fs::read_to_string(&real).expect("the file is always there");
                short += usize::from(!text.contains(KEYS) || !text.contains("01JNODE/w1:p0"));
            }
            short
        }
    });
    for n in 0..400 {
        prefs.sidebar = Some(n);
        prefs.save(dir.path()).expect("saved");
    }
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(reader.join().expect("the reader"), 0, "reads of half a file");

    let link = std::fs::symlink_metadata(Prefs::path(dir.path())).expect("still there");
    assert!(link.file_type().is_symlink(), "the link was replaced by a file");
    let mode = std::fs::metadata(&real)
        .expect("still there")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o640);
    for at in [dir.path(), dotfiles.path()] {
        let left = std::fs::read_dir(at).expect("listed").count();
        assert_eq!(left, 1, "something was left beside it in {}", at.display());
    }

    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o440)).expect("a mode");
    prefs.sidebar = Some(30);
    assert!(
        prefs.save(dir.path()).is_err(),
        "a read-only file is not replaced"
    );
    std::fs::remove_file(&real).expect("gone");
    prefs
        .save(dir.path())
        .expect("a link to nothing is written through");
    assert!(real.is_file());
}

#[test]
fn two_clients_open_at_once_each_keep_what_the_other_wrote() {
    let dir = tempfile::tempdir().expect("a config dir");
    let (mut one, mut two) = (Prefs::load(dir.path()), Prefs::load(dir.path()));
    one.filters = vec!["-is:agent".into()];
    one.save(dir.path()).expect("saved");
    two.sidebar = Some(44);
    two.save(dir.path()).expect("saved");
    let kept = Prefs::load(dir.path());
    assert_eq!(
        (kept.filters, kept.sidebar),
        (vec!["-is:agent".to_string()], Some(44))
    );
}
