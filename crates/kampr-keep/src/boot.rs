//! Where a Mac keeps what must outlive a file sweep and not a reboot. `/tmp` there is swept every
//! midnight of files untouched for three days, which is an idle session's `spec.json` and its log
//! (probe #702), and there is no `XDG_RUNTIME_DIR`. So sessions live under the home directory, in a
//! directory named for the boot: a pid recorded in one can only be a process of this boot.

use crate::dir::{list_tree, make_private_dir};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

// `ctl.sock` has 103 bytes, and a fleet session spends up to 63 of them under this directory.
const LONGEST: usize = 40;
const NAME: usize = 8;

/// `None` is a home too long for a session's socket, or one that cannot be written.
pub(crate) fn runtime(home: &Path, tmp: &Path, boot: &str) -> Option<PathBuf> {
    let boots = home.join(".kampr");
    let dir = boots.join(boot);
    if dir.as_os_str().as_bytes().len() > LONGEST {
        return None;
    }
    make_private_dir(&boots).ok()?;
    if !dir.exists() {
        forget(&boots, boot);
        move_in(tmp, &dir);
    }
    make_private_dir(&dir).ok()?;
    Some(dir)
}

// The keepers of an older release are serving `/tmp`, by that path, so it stays a link to where
// their sessions went.
fn move_in(tmp: &Path, dir: &Path) {
    let ours = fs::symlink_metadata(tmp).is_ok_and(|m| m.is_dir()) && make_private_dir(tmp).is_ok();
    if ours && fs::rename(tmp, dir).is_ok() && std::os::unix::fs::symlink(dir, tmp).is_err() {
        let _ = fs::rename(dir, tmp);
    }
}

fn forget(boots: &Path, current: &str) {
    for entry in fs::read_dir(boots).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let past = name.len() == NAME
            && name != current
            && name.as_bytes().iter().all(u8::is_ascii_hexdigit)
            && entry.file_type().is_ok_and(|t| t.is_dir());
        // An unreadable one might hold a session, so it stays.
        let sessions = entry.path().join("s");
        let ended =
            !sessions.exists() || list_tree(&sessions).is_ok_and(|found| found.iter().all(|s| !s.alive()));
        if past && ended {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn session() -> Option<String> {
    let mut buf = [0u8; 64];
    let mut len = buf.len();
    let got = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    let uuid = buf.get(..len.min(buf.len())).filter(|_| got == 0)?;
    let name: String = uuid
        .iter()
        .filter(|b| b.is_ascii_hexdigit())
        .take(NAME)
        .map(|&b| b.to_ascii_lowercase() as char)
        .collect();
    (name.len() == NAME).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> tempfile::TempDir {
        let home = tempfile::Builder::new().prefix("kb").tempdir_in("/tmp").unwrap();
        fs::write(home.path().join("marker"), "").unwrap();
        home
    }

    #[test]
    fn a_new_boot_starts_empty_and_forgets_the_last_one() {
        let home = home();
        let tmp = home.path().join("absent");
        let first = runtime(home.path(), &tmp, "11111111").unwrap();
        make_private_dir(&first.join("s/dead")).unwrap();
        make_private_dir(&first.join("s")).unwrap();
        fs::write(first.join("s/dead/spec.json"), "{}").unwrap();
        assert_eq!(runtime(home.path(), &tmp, "11111111").unwrap(), first);
        assert!(first.join("s/dead/spec.json").exists());

        let second = runtime(home.path(), &tmp, "22222222").unwrap();
        assert!(!first.exists() && second.is_dir());
        assert!(!second.join("s").exists());
    }

    // An update is run while shells are open, and theirs were under /tmp.
    #[test]
    fn what_was_in_tmp_moves_in_and_is_still_reached_by_its_old_path() {
        let home = home();
        let tmp = home.path().join("tmp");
        fs::create_dir_all(tmp.join("s/live")).unwrap();
        fs::write(tmp.join("s/live/spec.json"), "{}").unwrap();

        for _ in 0..2 {
            let dir = runtime(home.path(), &tmp, "11111111").unwrap();
            assert!(dir.join("s/live/spec.json").is_file());
            assert_eq!(
                fs::canonicalize(tmp.join("s/live")).unwrap(),
                fs::canonicalize(dir.join("s/live")).unwrap()
            );
        }
        let rebooted = runtime(home.path(), &tmp, "22222222").unwrap();
        assert!(
            !rebooted.join("s/live").exists(),
            "a past boot's link is not moved in"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_kernel_names_this_boot() {
        let name = session().expect("kern.bootsessionuuid");
        assert!(
            name.len() == NAME && name.bytes().all(|b| b.is_ascii_hexdigit()),
            "{name}"
        );
        assert_eq!(session(), Some(name));
    }

    #[test]
    fn a_home_too_long_for_a_socket_is_not_used() {
        let home = home();
        let long = home.path().join("a-home-directory-with-a-long-name");
        fs::create_dir(&long).unwrap();
        assert_eq!(runtime(&long, &home.path().join("absent"), "11111111"), None);
        assert!(!long.join(".kampr").exists());
    }
}
