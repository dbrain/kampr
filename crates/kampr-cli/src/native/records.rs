use super::resumed::configured;
use crate::dirs::Dirs;
use anyhow::Result;
use kampr_native::{ResumeMode, resume_recorded, shell_line};

/// What a reboot now would leave to resume (docs/25), running sessions included, read from the
/// records the node keeps.
pub fn ls(dirs: &Dirs) -> Result<()> {
    let (native, resume) = configured(dirs)?;
    if resume.mode == ResumeMode::Off {
        println!("resume is off on this machine ([native] resume)");
        return Ok(());
    }
    let records = resume_recorded(&resume, &native.root);
    if records.is_empty() {
        println!("nothing would be resumed");
        return Ok(());
    }
    let rows = records
        .into_iter()
        .map(|(record, running)| {
            let session = record
                .id
                .split_once('/')
                .map_or(&*record.id, |(s, _)| s)
                .to_string();
            let command = match record.shell {
                Some(_) => format!("shell: {}", shell_line(&record.command.argv)),
                None => shell_line(&record.command.argv),
            };
            [
                session,
                if running { "running" } else { "lost" }.to_string(),
                record.label.unwrap_or_default(),
                record.command.cwd.unwrap_or_default(),
                command,
            ]
        })
        .collect::<Vec<_>>();
    super::table(["SESSION", "STATE", "LABEL", "CWD", "COMMAND"], &rows);
    Ok(())
}
