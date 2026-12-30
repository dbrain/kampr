//! Which repository a remote's address names.

/// `github.com/owner/name`, or nothing where the address is not a host and a path of two parts.
pub(super) fn repository(address: &str) -> Option<String> {
    let address = address.trim();
    let (authority, path) = match address.split_once("://") {
        Some(("https" | "http" | "ssh" | "git" | "git+ssh", rest)) => {
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit('@').next()?;
            (host.split_once(':').map_or(host, |(host, _)| host), path)
        }
        Some(_) => return None,
        None => {
            let (authority, path) = address.split_once(':')?;
            (authority.rsplit('@').next()?, path)
        }
    };
    let host = match authority.to_lowercase() {
        // GitHub's own way past a firewall that shuts port 22.
        host if host == "ssh.github.com" => "github.com".into(),
        host => host,
    };
    let path = path.trim_matches('/');
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    [&host, owner, name]
        .iter()
        .all(|part| is_word(part))
        .then(|| format!("{host}/{owner}/{name}"))
}

/// Nothing else reaches the wire: an address can hold a password in places nobody expects one.
fn is_word(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_host_and_two_parts_whatever_way_it_is_written() {
        for (address, wanted) in [
            (
                "https://github.com/Work/klaxon.git",
                Some("github.com/Work/klaxon"),
            ),
            ("https://github.com/Work/klaxon/", Some("github.com/Work/klaxon")),
            (
                "https://dana:ghp_secret@GitHub.com/Work/klaxon",
                Some("github.com/Work/klaxon"),
            ),
            (
                "https://dana:p@ss@github.com/Work/klaxon.git",
                Some("github.com/Work/klaxon"),
            ),
            (
                "ssh://git@github.com/Work/klaxon.git",
                Some("github.com/Work/klaxon"),
            ),
            (
                "ssh://git@ssh.github.com:443/Work/klaxon.git",
                Some("github.com/Work/klaxon"),
            ),
            ("git@github.com:Work/klaxon.git", Some("github.com/Work/klaxon")),
            (
                "git@git.work.example:/Work/dot.files.git",
                Some("git.work.example/Work/dot.files"),
            ),
            ("github.com:Work/klaxon", Some("github.com/Work/klaxon")),
            ("https://gitlab.com/group/sub/klaxon.git", None),
            ("https://github.com/klaxon.git", None),
            ("https://github.com/Work/klaxon?token=secret", None),
            ("file:///srv/Work/klaxon.git", None),
            ("/srv/Work/klaxon.git", None),
            ("../klaxon.git", None),
            (".", None),
            ("", None),
        ] {
            assert_eq!(repository(address).as_deref(), wanted, "{address}");
        }
    }
}
