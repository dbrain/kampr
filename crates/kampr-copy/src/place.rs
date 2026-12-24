use crate::walk::{Item, special, walk};
use crate::{Fault, fault, pack};
use rustix::fs::Access;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// How many of the things a copy leaves out are named.
const NAMED: usize = 20;

/// What a copy reads, resolved and measured before anything is asked of the operator.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    /// With every link followed: what is read, and what a rule is held against.
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub bytes: u64,
    pub files: u64,
    pub left_out: Vec<String>,
    /// How many more were left out than are named.
    pub left_out_more: u64,
}

/// Where a copy is wanted.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    pub path: &'a str,
    /// What it is called when `path` is the directory to put it in.
    pub name: Option<&'a str>,
    /// `None` while nobody has said yet whether a file or a directory is coming.
    pub dir: Option<bool>,
    pub overwrite: bool,
}

/// Where a copy lands, resolved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub path: PathBuf,
    pub dir: bool,
    pub overwrite: bool,
    /// Something is there already, and `overwrite` allows for it.
    pub exists: bool,
    pub free: u64,
}

/// `~` is `home`, and what is relative is relative to `base`.
pub fn absolute(path: &str, home: &Path, base: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => base.join(path),
    }
}

/// The name a path was given for what it is about: the link's rather than its target's.
pub fn last_name(path: &str) -> Option<&str> {
    let name = Path::new(path).file_name()?.to_str()?;
    (name != "~").then_some(name)
}

pub fn source(path: &str, home: &Path, base: &Path) -> Result<Source, Fault> {
    let typed = absolute(path, home, base);
    let real = std::fs::canonicalize(&typed).map_err(|e| Fault::of(&e, "read", &typed))?;
    sayable(&real)?;
    let name = last_name(path)
        .or_else(|| real.file_name()?.to_str())
        .ok_or_else(|| Fault::new(format!("{} cannot be copied whole", real.display())))?;
    let mut found = Source {
        name: name.to_string(),
        path: real.clone(),
        ..Source::default()
    };
    let meta = std::fs::metadata(&real).map_err(|e| Fault::of(&e, "read", &real))?;
    if meta.is_file() {
        pack::open(&real)?;
        (found.bytes, found.files) = (meta.len(), 1);
        return Ok(found);
    }
    if !meta.is_dir() {
        return Err(pack::not_a_file(&real, special(&meta.file_type())));
    }
    found.dir = true;
    walk(&real, &mut |below, full, item| {
        match item {
            Item::Dir(_) => {}
            Item::File(meta) => {
                rustix::fs::access(full, Access::READ_OK).map_err(|e| Fault::of(&e.into(), "read", full))?;
                found.bytes += meta.len();
                found.files += 1;
            }
            Item::Link(_) => found.files += 1,
            Item::LeftOut(what) if found.left_out.len() < NAMED => {
                found.left_out.push(format!("{} ({what})", below.display()));
            }
            Item::LeftOut(_) => found.left_out_more += 1,
        }
        Ok(())
    })?;
    Ok(found)
}

pub fn target(wanted: &Wanted<'_>, home: &Path, base: &Path) -> Result<Target, Fault> {
    let mut typed = absolute(wanted.path, home, base);
    if names_a_directory(wanted.path) {
        let name = wanted
            .name
            .filter(|name| one_name(name))
            .ok_or_else(|| Fault::new(format!("name what to call it in {}", wanted.path)))?;
        typed.push(name);
    }
    let (path, existing) = resolve(&typed)?;
    sayable(&path)?;
    let exists = path == existing;
    if exists {
        fits(&path, wanted)?;
    }
    let inside = match exists {
        true => path.parent().unwrap_or(&path),
        false => existing.as_path(),
    };
    rustix::fs::access(inside, Access::WRITE_OK | Access::EXEC_OK)
        .map_err(|e| Fault::of(&e.into(), "write in", inside))?;
    let disk = rustix::fs::statvfs(inside).map_err(|e| Fault::of(&e.into(), "write in", inside))?;
    Ok(Target {
        path,
        dir: wanted.dir.unwrap_or_default(),
        overwrite: wanted.overwrite,
        exists,
        free: disk.f_bavail.saturating_mul(disk.f_frsize),
    })
}

/// Whether what is at `path` may give way to what is coming.
fn fits(path: &Path, wanted: &Wanted<'_>) -> Result<(), Fault> {
    let meta = std::fs::metadata(path).map_err(|e| Fault::of(&e, "read", path))?;
    let shown = path.display();
    if !meta.is_dir() && !meta.is_file() {
        return Err(Fault::new(format!(
            "{shown} is {}: nothing can be copied over it",
            special(&meta.file_type())
        )));
    }
    match wanted.dir {
        Some(false) if meta.is_dir() => Err(Fault::new(format!(
            "{shown} is a directory: end it with / to copy into it"
        ))),
        Some(true) if meta.is_file() => Err(Fault::new(format!(
            "{shown} is a file, and a directory cannot take its place"
        ))),
        _ if wanted.overwrite => Ok(()),
        _ if meta.is_dir() => Err(Fault::new(format!(
            "{shown} already exists; end it with / to copy into it, or pass overwrite: true to replace the files \
             in it that are also in what is copied"
        ))),
        _ => Err(Fault::new(fault::already_there(&shown))),
    }
}

fn names_a_directory(path: &str) -> bool {
    path == "~" || path.ends_with('/') || matches!(path.rsplit('/').next(), Some("." | ".."))
}

/// A name from another machine is one component, and nothing that could be read as more.
fn one_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(only)), None) if only == name)
}

/// `typed` with every link in it followed, and the deepest part of it that is there. What is not
/// there yet is only ever names, so it cannot climb out of what is.
fn resolve(typed: &Path) -> Result<(PathBuf, PathBuf), Fault> {
    let mut there = typed.to_path_buf();
    let mut missing: Vec<OsString> = Vec::new();
    loop {
        match std::fs::symlink_metadata(&there) {
            Ok(_) => break,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let name = there.file_name().ok_or_else(|| Fault::of(&e, "write", typed))?;
                missing.push(name.to_os_string());
                there.pop();
            }
            Err(e) => return Err(Fault::of(&e, "write", typed)),
        }
    }
    let real = std::fs::canonicalize(&there).map_err(|e| match e.kind() {
        ErrorKind::NotFound => Fault::new(format!(
            "{} is a link to something that is not there",
            there.display()
        )),
        _ => Fault::of(&e, "write", &there),
    })?;
    if !missing.is_empty() && !real.is_dir() {
        return Err(Fault::new(format!("{} is not a directory", real.display())));
    }
    let mut path = real.clone();
    path.extend(missing.iter().rev());
    Ok((path, real))
}

/// The path is shown to a person and sent to another machine, and both need it as text.
fn sayable(path: &Path) -> Result<(), Fault> {
    match path.to_str() {
        Some(text) if !text.contains(char::is_control) => Ok(()),
        _ => Err(Fault::new(format!(
            "{} has characters in its name that cannot be shown, so it cannot be asked about",
            path.display()
        ))),
    }
}
