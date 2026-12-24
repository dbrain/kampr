mod hostile;
mod round_trip;

use kampr_copy::{Fault, Landed, Landing, Source, Target, Wanted};
use std::path::Path;

pub fn tree(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            found.push(path.strip_prefix(root).unwrap().display().to_string());
            if entry.file_type().unwrap().is_dir() {
                pending.push(path);
            }
        }
    }
    found.sort();
    found
}

pub fn at(path: &Path) -> String {
    path.display().to_string()
}

pub fn found(path: &str) -> Result<Source, Fault> {
    kampr_copy::source(path, Path::new("/nowhere"), Path::new("/nowhere"))
}

pub fn wanted(path: &str, source: &Source, overwrite: bool) -> Result<Target, Fault> {
    let wanted = Wanted {
        path,
        name: Some(&source.name),
        dir: Some(source.dir),
        overwrite,
    };
    kampr_copy::target(&wanted, Path::new("/nowhere"), Path::new("/nowhere"))
}

pub async fn copy(from: &str, to: &str, overwrite: bool) -> Result<Landed, Fault> {
    let source = found(from)?;
    let target = wanted(to, &source, overwrite)?;
    let mut chunks = kampr_copy::pack(&source.path, source.dir);
    let mut landing = Landing::open(target, None);
    while let Some(chunk) = chunks.recv().await {
        landing.send(chunk?).await?;
    }
    landing.finish().await
}
