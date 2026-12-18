//! Command-line configuration shared by console and service modes.

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Args;
use rag_core::data_root::{DataRoot, DataRootError};
use rag_core::net::DEFAULT_BIND;

use crate::runtime::HubConfig;

pub const DATA_ROOT_ENV: &str = "RAG_HUB_DATA_ROOT";

#[derive(Debug, Clone, Args)]
pub struct HubArgs {
    /// Data root on a local fixed drive. Default: %ProgramData%\RAGStudio\Hub.
    #[arg(long, env = DATA_ROOT_ENV)]
    pub data_root: Option<PathBuf>,

    /// Listen address. Loopback only until the LAN profile (L02).
    #[arg(long, default_value = DEFAULT_BIND)]
    pub bind: SocketAddr,

    /// Built Web app directory (contains index.html). Default: `web` next to
    /// the executable, when present.
    #[arg(long)]
    pub web_dir: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("%ProgramData% is not set; pass --data-root")]
    NoProgramData,
    #[error("invalid data root: {0}")]
    DataRoot(#[from] DataRootError),
}

pub fn default_data_root() -> Result<PathBuf, ConfigError> {
    let program_data = std::env::var_os("ProgramData").ok_or(ConfigError::NoProgramData)?;
    Ok(PathBuf::from(program_data).join("RAGStudio").join("Hub"))
}

fn default_web_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.join("web");
    dir.join("index.html").is_file().then_some(dir)
}

impl HubArgs {
    pub fn resolve(&self) -> Result<HubConfig, ConfigError> {
        let path = match &self.data_root {
            Some(path) => path.clone(),
            None => default_data_root()?,
        };
        let data_root = DataRoot::validate_system(&path)?;
        Ok(HubConfig {
            data_root,
            bind: self.bind,
            web_dir: self.web_dir.clone().or_else(default_web_dir),
        })
    }
}
