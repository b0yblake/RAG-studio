//! Command-line configuration shared by console and service modes.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use rag_core::data_root::{DataRoot, DataRootError};
use rag_core::net::DEFAULT_BIND;

use crate::runtime::{HubConfig, LanSettings, NetProfile};
use crate::site::{ProfileName, PublicOrigin, SiteError, parse_subnets};
use crate::tls::{self, TlsError, TlsFiles};

pub const DATA_ROOT_ENV: &str = "RAG_HUB_DATA_ROOT";

#[derive(Debug, Clone, Args)]
pub struct DataRootArg {
    /// Data root on a local fixed drive. Default: %ProgramData%\RAGStudio\Hub.
    #[arg(long, env = DATA_ROOT_ENV)]
    pub data_root: Option<PathBuf>,
}

impl DataRootArg {
    pub fn resolve(&self) -> Result<DataRoot, ConfigError> {
        let path = match &self.data_root {
            Some(path) => path.clone(),
            None => default_data_root()?,
        };
        Ok(DataRoot::validate_system(&path)?)
    }
}

#[derive(Debug, Clone, Args)]
pub struct HubArgs {
    #[command(flatten)]
    pub data_root: DataRootArg,

    /// Listen address. `dev` accepts loopback only.
    #[arg(long, default_value = DEFAULT_BIND)]
    pub bind: SocketAddr,

    /// Built Web app directory (contains index.html). Default: `web` next to
    /// the executable, when present.
    #[arg(long)]
    pub web_dir: Option<PathBuf>,

    /// `dev`: loopback HTTP. `lan`: HTTPS with the options below, for an
    /// approved network only.
    #[arg(long, value_enum, default_value = "dev")]
    pub profile: ProfileName,

    /// lan: server certificate chain (PEM), leaf first.
    #[arg(long)]
    pub tls_cert: Option<PathBuf>,

    /// lan: private key of the certificate (PEM).
    #[arg(long)]
    pub tls_key: Option<PathBuf>,

    /// lan: CA certificate(s) the chain must verify against (PEM).
    #[arg(long)]
    pub tls_ca: Option<PathBuf>,

    /// lan: origin clients use, e.g. https://rag.intra.example.
    #[arg(long)]
    pub public_origin: Option<String>,

    /// lan: subnet allowed to connect (CIDR); repeat for several.
    #[arg(long = "allow-subnet")]
    pub allow_subnets: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("%ProgramData% is not set; pass --data-root")]
    NoProgramData,
    #[error("invalid data root: {0}")]
    DataRoot(#[from] DataRootError),
    #[error("the lan profile needs {0}")]
    Missing(&'static str),
    #[error("{0} applies to the lan profile only")]
    LanOnly(&'static str),
    #[error(transparent)]
    Site(#[from] SiteError),
    #[error(transparent)]
    Tls(#[from] TlsError),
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
    fn net_profile(&self) -> Result<NetProfile, ConfigError> {
        match self.profile {
            ProfileName::Dev => {
                for (set, name) in [
                    (self.tls_cert.is_some(), "--tls-cert"),
                    (self.tls_key.is_some(), "--tls-key"),
                    (self.tls_ca.is_some(), "--tls-ca"),
                    (self.public_origin.is_some(), "--public-origin"),
                    (!self.allow_subnets.is_empty(), "--allow-subnet"),
                ] {
                    if set {
                        return Err(ConfigError::LanOnly(name));
                    }
                }
                Ok(NetProfile::Dev)
            }
            ProfileName::Lan => {
                let origin = PublicOrigin::parse(
                    self.public_origin
                        .as_deref()
                        .ok_or(ConfigError::Missing("--public-origin"))?,
                )?;
                let subnets = parse_subnets(&self.allow_subnets)?;
                let files = TlsFiles {
                    cert: self
                        .tls_cert
                        .as_deref()
                        .ok_or(ConfigError::Missing("--tls-cert"))?,
                    key: self
                        .tls_key
                        .as_deref()
                        .ok_or(ConfigError::Missing("--tls-key"))?,
                    ca: self
                        .tls_ca
                        .as_deref()
                        .ok_or(ConfigError::Missing("--tls-ca"))?,
                };
                let tls = tls::load(&files, origin.server_name())?;
                Ok(NetProfile::Lan(Arc::new(LanSettings {
                    tls,
                    origin,
                    subnets,
                })))
            }
        }
    }

    pub fn resolve(&self) -> Result<HubConfig, ConfigError> {
        let data_root = self.data_root.resolve()?;
        let net = self.net_profile()?;
        Ok(HubConfig {
            data_root,
            bind: self.bind,
            web_dir: self.web_dir.clone().or_else(default_web_dir),
            net,
        })
    }
}
