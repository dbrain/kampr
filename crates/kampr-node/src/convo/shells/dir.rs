//! Where a Claude keeps its task files.

use kampr_proc::Table;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

type Vars = HashMap<String, String>;

/// `<tmp>/claude-<uid>/<cwd-slug>/<session>/tasks`, never beside the transcript (#649, #310), whose
/// parent names the `<cwd-slug>` and whose stem is the `<session>`. `<tmp>` is `CLAUDE_CODE_TMPDIR`,
/// or `os.tmpdir()` as that Claude's own environment has it, which need not be this node's: a Mac
/// gives every login a `TMPDIR` of its own.
#[derive(Default)]
pub(super) struct TaskDir {
    of: Option<(PathBuf, u32)>,
    temps: Vec<PathBuf>,
}

impl TaskDir {
    /// `pid` is the Claude's, `None` once it has gone: it wrote where it wrote.
    pub fn find(&mut self, transcript: &Path, pid: Option<u32>) -> PathBuf {
        let known = self
            .of
            .as_ref()
            .is_some_and(|(read, of)| read == transcript && pid.is_none_or(|pid| pid == *of));
        if !known {
            // Between the fork and the exec a process has an environment of nothing (#542).
            let env = pid
                .and_then(|pid| kampr_proc::here().environ(pid))
                .filter(|env| !env.is_empty());
            self.of = env
                .is_some()
                .then_some(pid)
                .flatten()
                .map(|pid| (transcript.to_path_buf(), pid));
            self.temps = temps(
                &settings(transcript),
                &env.unwrap_or_default().into_iter().collect(),
            );
        }
        let mut dirs = self.temps.iter().map(|temp| under(temp, transcript));
        let first = dirs.next().unwrap_or_default();
        if first.is_dir() {
            return first;
        }
        dirs.find(|dir| dir.is_dir()).unwrap_or(first)
    }
}

fn under(temp: &Path, transcript: &Path) -> PathBuf {
    temp.join(format!("claude-{}", rustix::process::getuid().as_raw()))
        .join(transcript.parent().and_then(Path::file_name).unwrap_or_default())
        .join(transcript.file_stem().unwrap_or_default())
        .join("tasks")
}

/// The likeliest first; the ones after are for an environment nobody can read, or one that has been
/// added to since it was started.
fn temps(settings: &Vars, env: &Vars) -> Vec<PathBuf> {
    let mut both = env.clone();
    both.extend(settings.clone());
    let mut found: Vec<PathBuf> = Vec::new();
    for temp in [
        named(&both),
        named(env),
        Some(std::env::temp_dir()),
        Some("/tmp".into()),
    ] {
        if let Some(temp) = temp.filter(|t| t.is_absolute() && !found.contains(t)) {
            found.push(temp);
        }
    }
    found
}

fn named(vars: &Vars) -> Option<PathBuf> {
    ["CLAUDE_CODE_TMPDIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .find_map(|name| vars.get(*name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// What Claude's own settings add to its environment, which the kernel's copy of it never shows:
/// `<config>/settings.json`, for a transcript in `<config>/projects/<cwd-slug>`.
fn settings(transcript: &Path) -> Vars {
    let read = || -> Option<Vars> {
        let path = transcript.ancestors().nth(3)?.join("settings.json");
        let settings: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let vars = settings["env"].as_object()?.iter();
        Some(
            vars.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect(),
        )
    };
    read().unwrap_or_default()
}
