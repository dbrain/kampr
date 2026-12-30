//! What was last told of each herd, by its origin, so a page is drawn before anything is asked.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::path::Path;

pub struct Kept<T> {
    file: &'static str,
    held: BTreeMap<String, T>,
}

impl<T: Serialize + DeserializeOwned> Kept<T> {
    pub fn new(file: &'static str) -> Self {
        Self {
            file,
            held: BTreeMap::new(),
        }
    }

    /// Anything unreadable is as good as nothing kept: it is asked for either way.
    pub fn load(&mut self, config_dir: &Path) {
        self.held = std::fs::read(config_dir.join(self.file))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
    }

    pub fn save(&self, config_dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(config_dir)?;
        let path = config_dir.join(self.file);
        crate::replace::whole(&path, &serde_json::to_string(&self.held)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // It quotes sessions and private repositories.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    pub fn of(&self, herd: &str) -> Option<&T> {
        self.held.get(herd)
    }

    pub fn keep(&mut self, herd: &str, told: T) {
        self.held.insert(herd.into(), told);
    }
}
