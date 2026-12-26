//! Folders this machine sends to a project as drafts (L11, ADR 0013).
//!
//! The work is done by `rag-sync`; this adds the trusted Hubs and the
//! pairing window. Its credentials live apart from the ones AI clients use
//! (`<desktop>\sync`), so connecting an AI never makes a folder a source,
//! and an AI never finds a credential that can write.

use std::path::Path;

use rag_bridge::store::Purpose;
use rag_sync::engine::{Agreement, UplinkView};
use rag_sync::graph::{Relations, find_tool, relations};
use rag_sync::plan::Choice;
use rag_sync::{Place, Preview, SourceKind, SyncError, Syncer, Timing};
use serde::Deserialize;

use crate::{Desktop, Problem};

/// The channel of an uploading credential: drafts stay in the LAN.
const CHANNEL: &str = "internal";
const DIR: &str = "sync";

impl From<SyncError> for Problem {
    fn from(error: SyncError) -> Self {
        Self::new(error.code, error.message)
    }
}

/// What the person agreed to, as the window sends it.
#[derive(Debug, Deserialize)]
pub struct Agreed {
    pub branch: Option<String>,
    pub files: Vec<String>,
    pub instructions_read: bool,
}

impl From<Agreed> for Agreement {
    fn from(agreed: Agreed) -> Self {
        Self {
            branch: agreed.branch,
            files: agreed.files,
            instructions_read: agreed.instructions_read,
        }
    }
}

impl Desktop {
    /// Opened at the first use: a second start of the app must not touch the
    /// state the first one holds before it knows it is the second.
    fn syncer(&self) -> Result<&Syncer, Problem> {
        self.sync
            .get_or_init(|| Syncer::open(self.dir().join(DIR), self.timing).map_err(Problem::from))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Goes on with the sources of the last time. What is wrong is told by
    /// [`Self::sources`].
    pub fn start_sync(&self) {
        let _ = self.syncer();
    }

    /// The uploading credentials, if any was ever stored.
    pub(crate) fn uploaders(&self) -> Result<Vec<rag_bridge::store::BindingRecord>, Problem> {
        rag_bridge::store::Home::at(self.dir().join(DIR))
            .load()
            .map_err(Problem::local)
    }

    pub fn sources(&self) -> Result<Vec<UplinkView>, Problem> {
        Ok(self.syncer()?.overview()?)
    }

    /// Like [`Desktop::start_pairing`], for a credential that sends drafts
    /// and reads nothing.
    pub fn start_source_pairing(
        &self,
        hub: &str,
        project_id: &str,
        device_name: &str,
        code: &str,
    ) -> Result<(), Problem> {
        let home = self.syncer()?.home().dir().to_path_buf();
        self.pair(
            home,
            Purpose::Sync,
            CHANNEL,
            hub,
            project_id,
            device_name,
            code,
        )
    }

    /// What would be sent from a folder. Stays on this machine.
    pub fn preview_source(
        &self,
        kind: SourceKind,
        dir: &str,
        prefix: Option<&str>,
    ) -> Result<Preview, Problem> {
        Ok(Preview::of(kind, Path::new(dir.trim()), prefix)?)
    }

    /// What the chosen files of a previewed folder use and leave out, as an
    /// existing CodeGraph index tells it. Stays on this machine.
    pub fn related_files(
        &self,
        root: &str,
        folder: &str,
        files: &[String],
    ) -> Result<Relations, Problem> {
        let place = Place::reopen(SourceKind::Code, root, folder, "")?;
        let tool = find_tool(std::env::var_os("PATH"));
        Ok(relations(&place, files, tool.as_deref())?)
    }

    pub fn add_source(
        &self,
        binding_id: &str,
        kind: SourceKind,
        dir: &str,
        prefix: Option<&str>,
        agreed: Agreed,
    ) -> Result<String, Problem> {
        let syncer = self.syncer()?;
        if let Some(record) = self
            .uploaders()?
            .iter()
            .find(|record| record.binding_id == binding_id)
        {
            self.trusted(&record.hub)?;
        }
        Ok(syncer.add_source(
            binding_id,
            kind,
            Path::new(dir.trim()),
            prefix,
            &agreed.into(),
        )?)
    }

    /// The folder of a source as it is now.
    pub fn review_source(&self, source_id: &str) -> Result<Preview, Problem> {
        Ok(self.syncer()?.preview_source(source_id)?)
    }

    pub fn agree_source(&self, source_id: &str, agreed: Agreed) -> Result<(), Problem> {
        Ok(self.syncer()?.agree(source_id, &agreed.into())?)
    }

    pub fn decide_source_file(
        &self,
        source_id: &str,
        rel: &str,
        choice: Choice,
    ) -> Result<(), Problem> {
        Ok(self.syncer()?.decide(source_id, rel, choice)?)
    }

    pub fn pause_source(&self, source_id: &str, paused: bool) -> Result<(), Problem> {
        Ok(self.syncer()?.pause(source_id, paused)?)
    }

    pub fn check_source(&self, source_id: &str) -> Result<(), Problem> {
        Ok(self.syncer()?.check_now(source_id)?)
    }

    pub fn remove_source(&self, source_id: &str) -> Result<(), Problem> {
        Ok(self.syncer()?.remove_source(source_id)?)
    }

    /// Ends an uploading connection. `true` when the Hub revoked it already.
    pub fn disconnect_source(&self, binding_id: &str) -> Result<bool, Problem> {
        let ca = self.uploader_ca(binding_id)?;
        let revoked = self.syncer()?.disconnect(binding_id)?;
        self.drop_unused_ca(ca.as_deref());
        Ok(revoked)
    }

    /// Forgets an ended connection without the Hub knowing.
    pub fn abandon_source(&self, binding_id: &str) -> Result<(), Problem> {
        let ca = self.uploader_ca(binding_id)?;
        self.syncer()?.abandon(binding_id)?;
        self.drop_unused_ca(ca.as_deref());
        Ok(())
    }

    fn uploader_ca(&self, binding_id: &str) -> Result<Option<String>, Problem> {
        Ok(self
            .uploaders()?
            .into_iter()
            .find(|record| record.binding_id == binding_id)
            .and_then(|record| record.ca_file))
    }
}

/// The app's own patience, for [`Desktop::new`].
pub(crate) fn timing() -> Timing {
    Timing::default()
}
