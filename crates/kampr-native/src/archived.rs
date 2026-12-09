//! The archive served as panes nobody lists: an ended session keeps its pane id, so a watch, a
//! search or a scrollback read of one that left the herd is answered from its copy (docs/30).

use crate::archive::{Archive, FLEET_PREFIX};
use crate::provider::{NativeConfig, NativeProvider, PREFIX};
use anyhow::{Result, bail};
use async_trait::async_trait;
use kampr_core::provider::{
    Found, Input, PaneInfo, PaneStream, Provider, RawScrollback, Reflow, split_view, view_key,
};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;

pub struct ArchiveProvider {
    native: NativeProvider,
    archive: Arc<Archive>,
}

impl ArchiveProvider {
    pub fn new(archive: Arc<Archive>) -> Result<Self> {
        let mut config = NativeConfig::new(Some(archive.dir().to_path_buf()), Some(PathBuf::new()))?;
        config.read_only = true;
        Ok(Self {
            native: NativeProvider::new(config)?,
            archive,
        })
    }

    /// The native id of the copy, by either id the session could have had, view and all.
    fn copy_of(&self, pane: &str) -> Option<String> {
        let (base, cols) = split_view(pane);
        let session = match base.strip_prefix(PREFIX) {
            Some(session) => session.to_string(),
            None => base.strip_prefix(FLEET_PREFIX)?.to_ascii_lowercase(),
        };
        if !self.archive.has(&session) {
            return None;
        }
        let id = format!("{PREFIX}{session}");
        Some(match cols {
            Some(cols) => view_key(&id, cols),
            None => id,
        })
    }

    fn copy(&self, pane: &str) -> Result<String> {
        match self.copy_of(pane) {
            Some(copy) => Ok(copy),
            None => bail!("{pane} is not in the history"),
        }
    }
}

#[async_trait]
impl Provider for ArchiveProvider {
    async fn list_panes(&self) -> Result<Vec<PaneInfo>> {
        Ok(Vec::new())
    }

    async fn watch_pane(&self, pane_id: &str) -> Result<PaneStream> {
        self.native.watch_pane(&self.copy(pane_id)?).await
    }

    async fn write_pane(&self, pane_id: &str, _input: Input) -> Result<()> {
        bail!("{pane_id} has ended")
    }

    async fn read_scrollback(&self, pane_id: &str) -> Result<Option<RawScrollback>> {
        self.native.read_scrollback(&self.copy(pane_id)?).await
    }

    async fn read_rows(&self, pane_id: &str, from: u32, to: u32) -> Result<Option<Vec<String>>> {
        self.native.read_rows(&self.copy(pane_id)?, from, to).await
    }

    async fn find(
        &self,
        pane_id: &str,
        query: &str,
        backward: bool,
        from: Option<u32>,
    ) -> Result<Option<Found>> {
        self.native
            .find(&self.copy(pane_id)?, query, backward, from)
            .await
    }

    fn topology(&self) -> watch::Receiver<u64> {
        self.native.topology()
    }

    fn pane_changes(&self, pane_id: &str) -> kampr_core::push::PaneChanges {
        self.copy_of(pane_id)
            .map(|copy| self.native.pane_changes(&copy))
            .unwrap_or_default()
    }

    fn harness_owns_the_screen(&self, pane_id: &str) -> bool {
        self.copy_of(pane_id)
            .is_some_and(|copy| self.native.harness_owns_the_screen(&copy))
    }

    fn reflow(&self, pane_id: &str) -> Reflow {
        self.copy_of(pane_id)
            .map_or(Reflow::Unsupported, |copy| self.native.reflow(&copy))
    }

    fn owns(&self, pane_id: &str) -> bool {
        self.copy_of(pane_id).is_some()
    }
}
