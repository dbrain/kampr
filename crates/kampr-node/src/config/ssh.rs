use super::{Config, ConfigError};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_PATH: &str = "kampr";
pub const DEFAULT_PROGRAM: &str = "ssh";
/// What fits in a child's node id with nothing cut off, so two names are two ids.
const NAME: usize = 32;

/// One machine this node runs a child on over ssh (docs/15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHost {
    pub name: String,
    /// What the operator would type after `ssh`: `user@host`, or a `Host` from ~/.ssh/config.
    pub target: String,
    #[serde(default = "default_path", skip_serializing_if = "is_default_path")]
    pub path: String,
    #[serde(default = "default_program", skip_serializing_if = "is_default_program")]
    pub program: String,
}

fn default_path() -> String {
    DEFAULT_PATH.into()
}

fn default_program() -> String {
    DEFAULT_PROGRAM.into()
}

fn is_default_path(path: &str) -> bool {
    path == DEFAULT_PATH
}

fn is_default_program(program: &str) -> bool {
    program == DEFAULT_PROGRAM
}

impl SshHost {
    pub fn new(name: &str, target: &str) -> Self {
        Self {
            name: name.into(),
            target: target.into(),
            path: default_path(),
            program: default_program(),
        }
    }

    /// The name a machine takes from its target when nobody gave it one.
    pub fn name_from(target: &str) -> String {
        let host = target.strip_prefix("ssh://").unwrap_or(target);
        let host = host.rsplit('@').next().unwrap_or(host);
        let first = host.split(['.', ':', '/']).next().unwrap_or(host);
        // An address is no name by its first octet.
        let host = if first.bytes().all(|b| b.is_ascii_digit()) {
            host
        } else {
            first
        };
        host.chars()
            .map(|c| if named(c) { c } else { '-' })
            .skip_while(|c| !c.is_ascii_alphanumeric())
            .take(NAME)
            .collect()
    }

    /// The far side's login shell reads the remote command, and ssh reads a word that starts with
    /// a dash as an option, so neither is ever handed anything but these characters.
    pub fn validate(&self) -> Result<(), String> {
        let begins = self
            .name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        if !begins || self.name.len() > NAME || !self.name.chars().all(named) {
            return Err(format!(
                "{:?} cannot name a machine: 1 to {NAME} letters, digits, `.`, `_` or `-`, starting with a letter or digit",
                self.name
            ));
        }
        let host = self.target.rsplit('@').next().unwrap_or_default();
        let spelled = self
            .target
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-@:/[]+%".contains(c));
        if self.target.starts_with('-') || host.is_empty() || host.starts_with('-') || !spelled {
            return Err(format!(
                "{:?} is not an ssh target: user@host, or a Host from ~/.ssh/config",
                self.target
            ));
        }
        let rest = self.path.strip_prefix("~/").unwrap_or(&self.path);
        let spelled = rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/+".contains(c));
        if rest.is_empty() || rest.starts_with('-') || !spelled {
            return Err(format!(
                "{:?} is not a path to kampr this can run on another machine: letters, digits, `.`, `_`, `-`, `+`, `/` and a leading `~/`",
                self.path
            ));
        }
        if self.program.is_empty() || self.program.starts_with('-') {
            return Err(format!("{:?} is not an ssh program", self.program));
        }
        Ok(())
    }
}

fn named(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._-".contains(c)
}

impl Config {
    /// The machines to run, and why each other entry is not one. A bad entry costs only itself: a
    /// node that refused to start over it would take every other machine with it.
    pub fn ssh_hosts(&self) -> (Vec<SshHost>, Vec<String>) {
        let mut hosts: Vec<SshHost> = Vec::new();
        let mut bad = Vec::new();
        for host in &self.ssh {
            match host.validate() {
                Err(why) => bad.push(why),
                Ok(()) if hosts.iter().any(|h| h.name == host.name) => {
                    bad.push(format!(
                        "two [[ssh]] entries are named {:?}; only the first is used",
                        host.name
                    ));
                }
                Ok(()) => hosts.push(host.clone()),
            }
        }
        (hosts, bad)
    }
}

/// Adds an entry to config.toml and leaves the rest of it, comments included, as it was.
pub fn add(config_dir: &Path, host: &SshHost) -> Result<(), ConfigError> {
    change(config_dir, |doc| {
        let tables = doc
            .entry("ssh")
            .or_insert_with(|| toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or("ssh is not a list of [[ssh]] entries")?;
        let mut table = toml_edit::Table::new();
        table["name"] = toml_edit::value(&host.name);
        table["target"] = toml_edit::value(&host.target);
        if !is_default_path(&host.path) {
            table["path"] = toml_edit::value(&host.path);
        }
        if !is_default_program(&host.program) {
            table["program"] = toml_edit::value(&host.program);
        }
        tables.push(table);
        Ok(())
    })
}

/// Whether there was an entry to remove.
pub fn remove(config_dir: &Path, name: &str) -> Result<bool, ConfigError> {
    let mut removed = false;
    change(config_dir, |doc| {
        let Some(tables) = doc.get_mut("ssh").and_then(|i| i.as_array_of_tables_mut()) else {
            return Ok(());
        };
        let before = tables.len();
        tables.retain(|t| t.get("name").and_then(|n| n.as_str()) != Some(name));
        removed = tables.len() < before;
        Ok(())
    })?;
    Ok(removed)
}

/// Written beside and renamed over, because a running node reads the file when it changes.
fn change(
    config_dir: &Path,
    edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), &'static str>,
) -> Result<(), ConfigError> {
    let path = Config::path(config_dir);
    // A symlinked config.toml (a dotfiles checkout) is changed where it is kept, not replaced.
    let path = std::fs::canonicalize(&path).map_err(|e| ConfigError::Io(path.clone(), e))?;
    let text = std::fs::read_to_string(&path).map_err(|e| ConfigError::Io(path.clone(), e))?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| ConfigError::Invalid(path.clone(), e.to_string()))?;
    edit(&mut doc).map_err(|e| ConfigError::Invalid(path.clone(), e.into()))?;
    let next = doc.to_string();
    if next == text {
        return Ok(());
    }
    let partial = path.with_extension("toml.partial");
    let mode = std::fs::metadata(&path).map_err(|e| ConfigError::Io(path.clone(), e))?;
    std::fs::write(&partial, next)
        .and_then(|()| std::fs::set_permissions(&partial, mode.permissions()))
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|e| ConfigError::Io(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, target: &str, path: &str) -> SshHost {
        SshHost {
            path: path.into(),
            ..SshHost::new(name, target)
        }
    }

    #[test]
    fn nothing_that_ssh_or_a_shell_would_read_as_its_own_is_an_entry() {
        for (name, target, path) in [
            ("box", "dan@box.example.com", "kampr"),
            ("box", "box", "~/.local/bin/kampr"),
            ("a.b_c-1", "ssh://dan@[fe80::1%eth0]:2222", "/opt/kampr+1/kampr"),
        ] {
            assert_eq!(host(name, target, path).validate(), Ok(()), "{target}");
        }
        for (name, target, path) in [
            ("", "box", "kampr"),
            ("-box", "box", "kampr"),
            ("../box", "box", "kampr"),
            ("a b", "box", "kampr"),
            (&"n".repeat(33), "box", "kampr"),
            ("box", "", "kampr"),
            ("box", "-oProxyCommand=sh", "kampr"),
            ("box", "dan@-oProxyCommand=sh", "kampr"),
            ("box", "dan@", "kampr"),
            ("box", "box; sh", "kampr"),
            ("box", "box\nsh", "kampr"),
            ("box", "$(sh)", "kampr"),
            ("box", "box", ""),
            ("box", "box", "-x"),
            ("box", "box", "kampr; sh"),
            ("box", "box", "$HOME/kampr"),
            ("box", "box", "~root/kampr"),
            ("box", "box", "kampr x"),
        ] {
            assert!(
                host(name, target, path).validate().is_err(),
                "{name:?} {target:?} {path:?}"
            );
        }
    }

    #[test]
    fn a_machine_is_named_for_its_host() {
        for (target, name) in [
            ("dan@box.example.com", "box"),
            ("box", "box"),
            ("ssh://dan@box:2222", "box"),
            ("dan@192.168.1.4", "192.168.1.4"),
        ] {
            assert_eq!(SshHost::name_from(target), name);
            assert_eq!(SshHost::new(name, target).validate(), Ok(()));
        }
    }

    #[test]
    fn an_entry_is_added_and_removed_around_what_the_operator_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::bootstrap("hub");
        config.node_id = "01J".into();
        config.save(dir.path()).unwrap();
        let path = Config::path(dir.path());
        let before = format!("# mine\n{}", std::fs::read_to_string(&path).unwrap());
        std::fs::write(&path, &before).unwrap();

        add(dir.path(), &SshHost::new("box", "dan@box")).unwrap();
        add(dir.path(), &host("attic", "attic", "~/bin/kampr")).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.starts_with("# mine\n"), "{written}");
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(
            loaded.ssh_hosts(),
            (
                vec![
                    SshHost::new("box", "dan@box"),
                    host("attic", "attic", "~/bin/kampr")
                ],
                Vec::new()
            )
        );
        loaded.save(dir.path()).unwrap();
        assert_eq!(
            Config::load(dir.path()).unwrap().ssh,
            loaded.ssh,
            "a rewrite keeps them"
        );
        std::fs::write(&path, &written).unwrap();

        assert!(remove(dir.path(), "box").unwrap());
        assert!(!remove(dir.path(), "box").unwrap());
        assert!(remove(dir.path(), "attic").unwrap());
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after.trim_end(), before.trim_end());
    }

    #[test]
    fn a_bad_entry_costs_only_itself() {
        let mut config = Config::bootstrap("hub");
        config.ssh = vec![
            SshHost::new("box", "-oProxyCommand=sh"),
            SshHost::new("attic", "attic"),
            SshHost::new("attic", "other"),
        ];
        let (hosts, bad) = config.ssh_hosts();
        assert_eq!(hosts, [SshHost::new("attic", "attic")]);
        assert_eq!(bad.len(), 2, "{bad:?}");
    }
}
