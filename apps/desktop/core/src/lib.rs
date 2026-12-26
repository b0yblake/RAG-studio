//! What the RAG Studio desktop app does on a client machine (L10, ADR 0012),
//! without a window: the Hubs the person trusts, this device's bindings,
//! the folders connected to Claude Code and a check of each connection.
//!
//! The library stays on the Hub. This crate reads a project's index status
//! with the binding's read-only credential and never fetches a document or
//! keeps a person's password or session: editing and publishing happen in
//! the person's browser. It lists a folder only when the person makes it a
//! source of drafts ([`sources`], L11), with another credential. Everything it does to a
//! binding is done by `rag-bridge`, so the app, the command line and
//! `rag-mcp.exe` share one store and one set of rules. It gives nobody more
//! rights: the Hub checks every read, whichever program asks.

pub mod open;
pub mod pairing;
pub mod problem;
pub mod settings;
pub mod sources;
pub mod verify;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rag_bridge::connect::{
    self, CLAUDE_CHANNEL, ClaudeCli, ClaudeExe, DEFAULT_NAME, Disconnect, Target,
};
use rag_bridge::http::Endpoint;
use rag_bridge::hub::{Failure, Session, client_for, encode};
use rag_bridge::store::{BindingRecord, Home, Purpose, valid_binding_id};
use rag_sync::{Syncer, Timing};
use serde::Serialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use open::Opener;
use pairing::{PairInput, PairState, Pairing};
pub use problem::Problem;
use settings::{Link, Settings, SettingsStore, TrustedHub, read_ca};
use verify::Verified;

/// `product` of `/api/v1/version`: anything else is not a RAG Studio Hub.
const HUB_PRODUCT: &str = "RAG Studio Hub";
const MAX_CODE_BYTES: usize = 64;

/// The Hub as its public endpoints describe it, or why it is not reachable.
/// The shape the shared `HubDetails` component shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HubHealth {
    Online { build: Value, readiness: Value },
    Offline { problem: Problem },
}

/// A Hub the person is about to trust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HubReport {
    pub url: String,
    /// SHA-256 of each certificate in the CA file; empty when Windows
    /// already trusts the Hub's CA.
    pub fingerprints: Vec<String>,
    pub health: HubHealth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folder {
    pub dir: String,
    /// The name it was registered under in Claude Code.
    pub name: String,
    pub exists: bool,
}

/// One binding, for the window. No secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BindingView {
    pub binding_id: String,
    pub hub: String,
    /// Whether the Hub is on the person's trusted list.
    pub hub_trusted: bool,
    pub project_id: String,
    pub project_name: Option<String>,
    pub channel: String,
    pub device_label: String,
    pub expires_at: String,
    pub folders: Vec<Folder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overview {
    pub version: &'static str,
    pub hubs: Vec<TrustedHub>,
    pub bindings: Vec<BindingView>,
    pub close_to_tray: bool,
    /// Whether a Claude Code CLI was found on this machine.
    pub claude_found: bool,
    /// This computer's name, to suggest as the device name when pairing.
    pub computer: Option<String>,
}

/// ChatGPT does not connect through this machine: only what the Hub says
/// about its HTTPS endpoint is known here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ChatGptState {
    /// The Hub has MCP over HTTPS turned off.
    Off,
    /// The endpoint is there; whether ChatGPT works with it is unverified.
    On {
        resource: String,
    },
    Unknown {
        problem: Problem,
    },
}

type FindClaude = Box<dyn Fn() -> Option<Box<dyn ClaudeCli>> + Send + Sync>;

/// The programs this app starts.
pub struct Tools {
    pub claude: FindClaude,
    pub mcp_exe: PathBuf,
    pub opener: Box<dyn Opener>,
}

impl Tools {
    /// `rag-mcp.exe` next to this program, the Claude Code CLI of the
    /// account, the default browser.
    pub fn system() -> Result<Self, Problem> {
        Ok(Self {
            claude: Box::new(|| {
                connect::find_claude(
                    None,
                    std::env::var_os("PATH"),
                    std::env::var_os("USERPROFILE").map(PathBuf::from),
                )
                .ok()
                .flatten()
                .map(|path| Box::new(ClaudeExe::windowless(path)) as Box<dyn ClaudeCli>)
            }),
            mcp_exe: PathBuf::from(connect::mcp_exe(None)?),
            opener: Box::new(open::SystemBrowser),
        })
    }
}

pub struct Desktop {
    settings: SettingsStore,
    bridge: Home,
    tools: Tools,
    pairing: Pairing,
    timing: Timing,
    sync: OnceLock<Result<Syncer, Problem>>,
}

/// A Hub address as typed by a person, in its canonical form. Stricter than
/// the bridge about the host, because the address is also opened in the
/// browser.
fn hub_url(typed: &str) -> Result<String, Problem> {
    let bad = |message: String| Problem::new("bad_hub_address", message);
    let endpoint = Endpoint::parse(typed.trim()).map_err(bad)?;
    let plain = endpoint
        .host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    if !plain {
        return Err(bad("the Hub address has an unexpected character".into()));
    }
    Ok(endpoint.url())
}

fn health(hub: &str, ca_file: Option<&str>) -> HubHealth {
    let read = |path: &str| -> Result<Value, Problem> {
        // One attempt: the window asks again by itself.
        let reply = client_for(hub, ca_file, None)?
            .send("GET", path, &[], None)
            .map_err(|error| Failure::network(&error))?;
        reply
            .json()
            .ok_or_else(|| Problem::new("not_a_hub", "the reply is not from a RAG Studio Hub"))
    };
    let looked = read("/api/v1/version").and_then(|build| {
        if build["product"] != HUB_PRODUCT {
            return Err(Problem::new(
                "not_a_hub",
                "the address answers, but not as a RAG Studio Hub",
            ));
        }
        Ok((build, read("/readyz")?))
    });
    match looked {
        Ok((build, readiness)) => HubHealth::Online { build, readiness },
        Err(problem) => HubHealth::Offline { problem },
    }
}

fn not_trusted(hub: &str) -> Problem {
    Problem::new(
        "hub_not_trusted",
        format!("{hub} is not a Hub you trust on this machine"),
    )
}

impl Desktop {
    pub fn new(settings: SettingsStore, bridge: Home, tools: Tools) -> Self {
        Self {
            settings,
            bridge,
            tools,
            pairing: Pairing::default(),
            timing: sources::timing(),
            sync: OnceLock::new(),
        }
    }

    /// Looks at sources with another patience than the app's (tests).
    #[must_use]
    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    pub fn dir(&self) -> &Path {
        self.settings.dir()
    }

    // -------------------------------------------------------- overview ----

    /// Everything known on this machine; asks no Hub.
    pub fn overview(&self) -> Result<Overview, Problem> {
        let settings = self.settings.load()?;
        let bindings = self
            .bridge
            .load()
            .map_err(Problem::local)?
            .into_iter()
            .map(|record| view(record, &settings))
            .collect();
        Ok(Overview {
            version: env!("CARGO_PKG_VERSION"),
            bindings,
            close_to_tray: settings.close_to_tray,
            hubs: settings.hubs,
            claude_found: (self.tools.claude)().is_some(),
            computer: std::env::var("COMPUTERNAME")
                .ok()
                .filter(|name| !name.is_empty()),
        })
    }

    pub fn close_to_tray(&self) -> bool {
        self.settings
            .load()
            .is_ok_and(|settings| settings.close_to_tray)
    }

    pub fn set_close_to_tray(&self, on: bool) -> Result<(), Problem> {
        self.settings.change(|settings| settings.close_to_tray = on)
    }

    // ------------------------------------------------------------ hubs ----

    fn trusted(&self, hub: &str) -> Result<TrustedHub, Problem> {
        self.settings
            .load()?
            .hubs
            .into_iter()
            .find(|known| known.url == hub)
            .ok_or_else(|| not_trusted(hub))
    }

    /// Looks at a Hub before the person trusts it. Changes nothing.
    pub fn check_hub(&self, address: &str, ca_file: Option<&str>) -> Result<HubReport, Problem> {
        let url = hub_url(address)?;
        let fingerprints = match ca_file {
            Some(path) => read_ca(path)?.1,
            None => Vec::new(),
        };
        let health = health(&url, ca_file);
        Ok(HubReport {
            url,
            fingerprints,
            health,
        })
    }

    /// Adds a Hub that answers over a connection this machine trusts, or
    /// replaces the CA of one already there.
    pub fn trust_hub(&self, address: &str, ca_file: Option<&str>) -> Result<HubReport, Problem> {
        let url = hub_url(address)?;
        let (copy, fingerprints) = match ca_file {
            Some(path) => {
                let (pem, fingerprints) = read_ca(path)?;
                (Some(self.settings.keep_ca(&pem)?), fingerprints)
            }
            None => (None, Vec::new()),
        };
        let health = health(&url, copy.as_deref());
        if let HubHealth::Offline { problem } = health {
            self.drop_unused_ca(copy.as_deref());
            return Err(problem);
        }
        let before = self.settings.change(|settings| {
            let before = settings.hubs.iter().find(|known| known.url == url).cloned();
            settings.hubs.retain(|known| known.url != url);
            settings.hubs.push(TrustedHub {
                url: url.clone(),
                ca_file: copy.clone(),
            });
            before.and_then(|known| known.ca_file)
        })?;
        if let Some(before) = before.filter(|before| Some(before) != copy.as_ref()) {
            self.move_bindings_to_ca(&url, &before, copy.as_deref())?;
            self.drop_unused_ca(Some(&before));
        }
        Ok(HubReport {
            url,
            fingerprints,
            health,
        })
    }

    /// The Hub's CA was replaced: this device's bindings there that trusted
    /// our previous copy trust the new one. A binding made with another
    /// file (`rag-bridge pair --ca-file`) keeps it.
    fn move_bindings_to_ca(
        &self,
        hub: &str,
        before: &str,
        after: Option<&str>,
    ) -> Result<(), Problem> {
        let uploads = Home::at(self.dir().join("sync"));
        for home in [&self.bridge, &uploads] {
            for record in home.load().map_err(Problem::local)? {
                if record.hub == hub && record.ca_file.as_deref() == Some(before) {
                    home.update(&record.binding_id, |stored| {
                        stored.ca_file = after.map(str::to_owned);
                    })
                    .map_err(Problem::local)?;
                }
            }
        }
        Ok(())
    }

    /// Our copy of a CA file goes when neither a trusted Hub nor a binding
    /// uses it.
    fn drop_unused_ca(&self, copy: Option<&str>) {
        let Some(copy) = copy else { return };
        let (Ok(settings), Ok(bindings), Ok(uploaders)) =
            (self.settings.load(), self.bridge.load(), self.uploaders())
        else {
            return;
        };
        let used = settings
            .hubs
            .iter()
            .any(|h| h.ca_file.as_deref() == Some(copy))
            || bindings
                .iter()
                .chain(&uploaders)
                .any(|b| b.ca_file.as_deref() == Some(copy));
        if !used {
            self.settings.drop_ca(copy);
        }
    }

    /// Takes a Hub off the list; refused while this device has a binding
    /// there, so that revoking never becomes impossible from the app.
    pub fn forget_hub(&self, hub: &str) -> Result<(), Problem> {
        let known = self.trusted(hub)?;
        if self
            .bridge
            .load()
            .map_err(Problem::local)?
            .iter()
            .chain(&self.uploaders()?)
            .any(|b| b.hub == hub)
        {
            return Err(Problem::new(
                "hub_in_use",
                "this device still has a connection there; revoke it first",
            ));
        }
        self.settings
            .change(|settings| settings.hubs.retain(|known| known.url != hub))?;
        self.drop_unused_ca(known.ca_file.as_deref());
        Ok(())
    }

    pub fn hub_health(&self, hub: &str) -> Result<HubHealth, Problem> {
        let hub = self.trusted(hub)?;
        Ok(health(&hub.url, hub.ca_file.as_deref()))
    }

    /// Opens the Hub's Web pages in the browser. Only a trusted Hub, only
    /// its front page: no address comes from a document or a reply.
    pub fn open_web(&self, hub: &str) -> Result<(), Problem> {
        let hub = self.trusted(hub)?;
        self.tools
            .opener
            .open(&format!("{}/", hub.url))
            .map_err(|message| Problem::new("browser_failed", message))
    }

    // -------------------------------------------------------- bindings ----

    fn binding(&self, binding_id: &str) -> Result<BindingRecord, Problem> {
        if !valid_binding_id(binding_id) {
            return Err(Problem::local("bad binding id"));
        }
        self.bridge
            .load()
            .map_err(Problem::local)?
            .into_iter()
            .find(|b| b.binding_id == binding_id)
            .ok_or_else(|| Problem::new("pair_again", "this connection is not on this machine"))
    }

    /// The project's index as the binding may read it, from its Hub, now.
    pub fn project_status(&self, binding_id: &str) -> Result<Value, Problem> {
        let record = self.binding(binding_id)?;
        self.trusted(&record.hub)?;
        let mut session = Session::open(&self.bridge, record)?;
        let path = format!(
            "/api/v1/projects/{}/status",
            encode(&session.record().project_id)
        );
        Ok(session.read("GET", &path, None)?)
    }

    /// Starts pairing this device with one project of a trusted Hub, on the
    /// Claude Code channel. The answer comes through [`Self::pair_state`].
    pub fn start_pairing(
        &self,
        hub: &str,
        project_id: &str,
        device_name: &str,
        code: &str,
    ) -> Result<(), Problem> {
        let home = self.bridge.dir().to_path_buf();
        let purpose = Purpose::Read;
        self.pair(
            home,
            purpose,
            CLAUDE_CHANNEL,
            hub,
            project_id,
            device_name,
            code,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "what the wizard collected")]
    fn pair(
        &self,
        home: PathBuf,
        purpose: Purpose,
        channel: &str,
        hub: &str,
        project_id: &str,
        device_name: &str,
        code: &str,
    ) -> Result<(), Problem> {
        let hub = self.trusted(hub)?;
        let code = Zeroizing::new(code.trim().to_owned());
        let (project_id, device_name) = (project_id.trim(), device_name.trim());
        if code.is_empty() || code.len() > MAX_CODE_BYTES {
            return Err(Problem::new("bad_code", "type the pairing code"));
        }
        if !valid_binding_id(project_id) {
            return Err(Problem::new(
                "bad_project_id",
                "the project id is the one shown on the Hub's pairing page",
            ));
        }
        if device_name.is_empty() {
            return Err(Problem::new("bad_device_name", "name this device"));
        }
        self.pairing.start(
            home,
            PairInput {
                hub: hub.url,
                ca_file: hub.ca_file,
                project_id: project_id.to_owned(),
                device_name: device_name.to_owned(),
                channel: channel.to_owned(),
                purpose,
                code,
            },
        )
    }

    pub fn pair_state(&self) -> PairState {
        self.pairing.state()
    }

    pub fn cancel_pairing(&self) {
        self.pairing.cancel();
    }

    // --------------------------------------------------------- folders ----

    fn target<T>(
        &self,
        binding_id: &str,
        dir: &str,
        name: &str,
        run: impl FnOnce(&Target<'_>, Option<&dyn ClaudeCli>) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        if !connect::valid_name(name) {
            return Err(Problem::new(
                "bad_name",
                "use letters, digits, '-' and '_' only (at most 64)",
            ));
        }
        let binding = self.binding(binding_id)?;
        let dir = connect::folder(Some(Path::new(dir.trim())))
            .map_err(|failure| Problem::new("folder_missing", failure.message))?;
        let exe = self.tools.mcp_exe.to_string_lossy().into_owned();
        let claude = (self.tools.claude)();
        run(
            &Target {
                binding: &binding,
                dir: &dir,
                name,
                exe: &exe,
            },
            claude.as_deref(),
        )
    }

    /// What connecting the folder would do. Opens the folder itself to get
    /// its real path; lists nothing in it and changes nothing.
    pub fn preview(&self, binding_id: &str, dir: &str, name: &str) -> Result<Value, Problem> {
        self.target(binding_id, dir, name, |target, claude| {
            Ok(connect::preview(target, claude.map(|cli| cli.path())))
        })
    }

    /// Approves the folder and registers `rag-mcp.exe` with Claude Code for
    /// it, or shows the command when no CLI is installed.
    pub fn connect(&self, binding_id: &str, dir: &str, name: &str) -> Result<Value, Problem> {
        self.target(binding_id, dir, name, |target, claude| {
            let settings = self.settings.load()?;
            if target.binding.roots.iter().any(|root| root == target.dir) {
                let known = link_name(&settings, binding_id, target.dir);
                if known != name {
                    return Err(Problem::new(
                        "folder_connected",
                        format!("this folder is already connected as \"{known}\""),
                    ));
                }
            }
            let done = match claude {
                Some(cli) => connect::apply(&self.bridge, target, cli)?,
                None => connect::approve_only(&self.bridge, target)?,
            };
            self.settings.change(|settings| {
                settings
                    .links
                    .retain(|l| !(l.binding_id == binding_id && l.dir == target.dir));
                settings.links.push(Link {
                    binding_id: binding_id.to_owned(),
                    dir: target.dir.to_owned(),
                    name: name.to_owned(),
                });
            })?;
            Ok(done)
        })
    }

    /// Asks the Hub through `rag-mcp.exe`, as Claude Code would from that
    /// folder.
    pub fn verify(&self, binding_id: &str, dir: &str) -> Result<Verified, Problem> {
        let binding = self.binding(binding_id)?;
        verify::verify(
            &self.tools.mcp_exe,
            self.bridge.dir(),
            &binding,
            dir,
            verify::DEADLINE,
        )
    }

    fn release(&self, record: &BindingRecord, dir: &str, keep: bool) -> Result<Value, Problem> {
        let settings = self.settings.load()?;
        let name = link_name(&settings, &record.binding_id, dir);
        // A folder that was deleted has no entry the CLI could be asked
        // about; the binding still lets go of it.
        let claude = if Path::new(dir).is_dir() {
            (self.tools.claude)()
        } else {
            None
        };
        let exe = self.tools.mcp_exe.to_string_lossy().into_owned();
        let done = connect::disconnect(
            &self.bridge,
            &Disconnect {
                binding_id: &record.binding_id,
                dir,
                name: &name,
                exe: &exe,
                keep_binding: keep,
            },
            claude.as_deref(),
            &mut |record| self.revoke_at_hub(record),
        )?;
        self.settings.change(|settings| {
            settings
                .links
                .retain(|l| !(l.binding_id == record.binding_id && l.dir == dir));
        })?;
        Ok(done)
    }

    fn revoke_at_hub(&self, record: &BindingRecord) -> Result<connect::Revoked, Failure> {
        let mut session = Session::open(&self.bridge, record.clone())?;
        connect::revoked_from(session.revoke())
    }

    /// Takes one folder off a binding; the last folder also revokes the
    /// binding at the Hub and forgets its credential.
    pub fn disconnect(&self, binding_id: &str, dir: &str) -> Result<Value, Problem> {
        let record = self.binding(binding_id)?;
        if !record.roots.iter().any(|root| root == dir) {
            return Err(Problem::new(
                "folder_not_approved",
                "this folder is not connected through this connection",
            ));
        }
        let done = self.release(&record, dir, false)?;
        self.drop_unused_ca(record.ca_file.as_deref());
        Ok(done)
    }

    /// Ends a binding: every folder, the credential at the Hub, then here.
    /// Other devices and other bindings are not touched.
    pub fn revoke(&self, binding_id: &str) -> Result<Value, Problem> {
        let record = self.binding(binding_id)?;
        let mut entries = Vec::new();
        for dir in &record.roots {
            entries.push(json!({
                "dir": dir,
                "entry": self.release(&record, dir, true)?["entry"],
            }));
        }
        let hub = match self.revoke_at_hub(&record)? {
            connect::Revoked::Now => "revoked".to_owned(),
            connect::Revoked::Already(code) => format!("already_unusable ({code})"),
        };
        self.bridge.remove(binding_id).map_err(Problem::local)?;
        self.drop_unused_ca(record.ca_file.as_deref());
        Ok(json!({ "status": "revoked", "hub": hub, "folders": entries }))
    }

    // --------------------------------------------------------- ChatGPT ----

    /// What the Hub publishes about MCP over HTTPS for a project. Needs no
    /// folder, no key and no credential of this device.
    pub fn chatgpt_state(&self, hub: &str, project_id: &str) -> Result<ChatGptState, Problem> {
        let hub = self.trusted(hub)?;
        let project_id = project_id.trim();
        if !valid_binding_id(project_id) {
            return Err(Problem::new(
                "bad_project_id",
                "the project id is the one shown on the Hub's pages",
            ));
        }
        let path = format!("/.well-known/oauth-protected-resource/mcp/projects/{project_id}");
        let reply = client_for(&hub.url, hub.ca_file.as_deref(), None)?
            .send("GET", &path, &[], None)
            .map_err(|error| Failure::network(&error));
        Ok(match reply {
            Err(failure) => ChatGptState::Unknown {
                problem: failure.into(),
            },
            Ok(reply) if reply.error_code().as_deref() == Some("mcp_off") => ChatGptState::Off,
            Ok(reply) => match reply.json().and_then(|body| {
                (reply.status == 200)
                    .then(|| body["resource"].as_str().map(str::to_owned))
                    .flatten()
            }) {
                Some(resource) => ChatGptState::On { resource },
                None => ChatGptState::Unknown {
                    problem: Failure::from_reply(&reply).into(),
                },
            },
        })
    }
}

fn link_name(settings: &Settings, binding_id: &str, dir: &str) -> String {
    settings
        .links
        .iter()
        .find(|l| l.binding_id == binding_id && l.dir == dir)
        .map_or_else(|| DEFAULT_NAME.to_owned(), |l| l.name.clone())
}

fn view(record: BindingRecord, settings: &Settings) -> BindingView {
    BindingView {
        hub_trusted: settings.hubs.iter().any(|hub| hub.url == record.hub),
        folders: record
            .roots
            .iter()
            .map(|dir| Folder {
                name: link_name(settings, &record.binding_id, dir),
                exists: Path::new(dir).is_dir(),
                dir: dir.clone(),
            })
            .collect(),
        binding_id: record.binding_id,
        hub: record.hub,
        project_id: record.project_id,
        project_name: record.project_name,
        channel: record.channel,
        device_label: record.device_label,
        expires_at: record.refresh_expires_at,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use super::*;

    const B1: &str = "0b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11";
    const B2: &str = "1b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a12";
    const HUB: &str = "https://hub.lab.internal:8443";

    struct Opened(Arc<Mutex<Vec<String>>>);

    impl Opener for Opened {
        fn open(&self, url: &str) -> Result<(), String> {
            self.0.lock().expect("lock").push(url.to_owned());
            Ok(())
        }
    }

    struct Lab {
        dir: tempfile::TempDir,
        desktop: Desktop,
        opened: Arc<Mutex<Vec<String>>>,
    }

    impl Lab {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tmp");
            let opened = Arc::default();
            let desktop = Desktop::new(
                SettingsStore::at(dir.path().join("desktop")),
                Home::at(dir.path().join("bridge")),
                Tools {
                    claude: Box::new(|| None),
                    mcp_exe: PathBuf::from("rag-mcp-not-there.exe"),
                    opener: Box::new(Opened(Arc::clone(&opened))),
                },
            );
            Self {
                dir,
                desktop,
                opened,
            }
        }

        /// As if the person had trusted the Hub earlier.
        fn trust(&self, hub: &str) {
            self.desktop
                .settings
                .change(|s| {
                    s.hubs.push(TrustedHub {
                        url: hub.into(),
                        ca_file: None,
                    });
                })
                .expect("trust");
        }

        fn bind(&self, id: &str, project: &str, name: &str, dirs: &[&str]) {
            self.desktop
                .bridge
                .upsert(&BindingRecord {
                    project_id: project.into(),
                    project_name: Some(name.into()),
                    roots: dirs.iter().map(|d| (*d).to_owned()).collect(),
                    ..record_of(id)
                })
                .expect("bind");
        }
    }

    fn record_of(id: &str) -> BindingRecord {
        BindingRecord {
            purpose: Purpose::Read,
            binding_id: id.into(),
            hub: HUB.into(),
            project_id: "p1".into(),
            project_name: None,
            channel: CLAUDE_CHANNEL.into(),
            device_name: "A-PC".into(),
            device_label: "Laptop A".into(),
            ca_file: None,
            resolve: None,
            access_expires_at: "2026-12-26T11:00:00Z".into(),
            refresh_expires_at: "2027-01-25T10:00:00Z".into(),
            roots: Vec::new(),
        }
    }

    #[test]
    fn a_hub_address_is_https_or_this_machine_and_nothing_else() {
        assert_eq!(
            hub_url(" https://Hub.lab:443/ ").expect("ok"),
            "https://Hub.lab"
        );
        assert_eq!(
            hub_url("http://127.0.0.1:8640").expect("loopback"),
            "http://127.0.0.1:8640"
        );
        for bad in [
            "",
            "hub.lab",
            "http://hub.lab",
            "file:///c:/windows",
            "https://hub.lab/login?next=x",
            "https://user@hub.lab",
            "https://hub.lab\"&calc",
            "https://hub.lab\\share",
            "https://hub%2elab",
        ] {
            assert_eq!(hub_url(bad).expect_err(bad).code, "bad_hub_address");
        }
    }

    #[test]
    fn only_a_trusted_hub_is_opened_asked_or_paired_with() {
        let lab = Lab::new();
        let code = |result: Result<(), Problem>| result.expect_err("refused").code;
        assert_eq!(code(lab.desktop.open_web(HUB)), "hub_not_trusted");
        assert_eq!(
            code(lab.desktop.hub_health(HUB).map(drop)),
            "hub_not_trusted"
        );
        assert_eq!(
            code(lab.desktop.start_pairing(HUB, B1, "A-PC", "ABCDE-12345")),
            "hub_not_trusted"
        );
        lab.bind(B1, "p1", "P1", &[]);
        assert_eq!(
            code(lab.desktop.project_status(B1).map(drop)),
            "hub_not_trusted"
        );
        assert!(!lab.desktop.overview().expect("o").bindings[0].hub_trusted);
        lab.trust(HUB);
        // Trust in one Hub is not trust in the next.
        let other = "https://other.example";
        assert_eq!(code(lab.desktop.open_web(other)), "hub_not_trusted");
        assert_eq!(
            code(lab.desktop.start_pairing(other, B1, "A-PC", "ABCDE-12345")),
            "hub_not_trusted"
        );
        lab.desktop.open_web(HUB).expect("open");
        assert_eq!(
            *lab.opened.lock().expect("lock"),
            vec!["https://hub.lab.internal:8443/".to_owned()]
        );
        assert!(lab.desktop.overview().expect("o").bindings[0].hub_trusted);
    }

    #[test]
    fn an_untrusted_or_silent_address_is_not_added() {
        let lab = Lab::new();
        // Nothing listens on a port that was just released.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        let refused = lab
            .desktop
            .trust_hub(&format!("http://127.0.0.1:{port}"), None)
            .expect_err("silent");
        assert_eq!(refused.code, "hub_unreachable");
        assert!(lab.desktop.overview().expect("o").hubs.is_empty());
    }

    #[test]
    fn pairing_input_is_checked_before_anything_is_sent() {
        let lab = Lab::new();
        lab.trust(HUB);
        for (project, device, code, expected) in [
            (B1, "A-PC", " ", "bad_code"),
            (B1, "A-PC", &*"X".repeat(65), "bad_code"),
            ("../x", "A-PC", "ABCDE-12345", "bad_project_id"),
            (B1, "  ", "ABCDE-12345", "bad_device_name"),
        ] {
            let problem = lab
                .desktop
                .start_pairing(HUB, project, device, code)
                .expect_err(expected);
            assert_eq!(problem.code, expected);
        }
        assert_eq!(lab.desktop.pair_state(), PairState::Idle);
    }

    #[test]
    fn folders_with_the_same_name_keep_their_own_project() {
        let lab = Lab::new();
        let (one, two) = (lab.dir.path().join("a/app"), lab.dir.path().join("b/app"));
        std::fs::create_dir_all(&one).expect("mkdir");
        std::fs::create_dir_all(&two).expect("mkdir");
        lab.bind(B1, "p1", "Thanh toán", &[]);
        lab.bind(B2, "p2", "Thanh toán", &[]);
        let preview = |id: &str, dir: &Path| {
            lab.desktop
                .preview(id, &dir.to_string_lossy(), DEFAULT_NAME)
                .expect("preview")
        };
        let (first, second) = (preview(B1, &one), preview(B2, &two));
        assert_eq!(
            (&first["project_id"], &second["project_id"]),
            (&json!("p1"), &json!("p2"))
        );
        assert_ne!(first["dir"], second["dir"]);
        // Previewing approved nothing.
        assert!(
            lab.desktop
                .overview()
                .expect("o")
                .bindings
                .iter()
                .all(|b| b.folders.is_empty())
        );
        for (id, dir) in [(B1, &one), (B2, &two)] {
            let dir = connect::folder(Some(dir)).expect("dir");
            lab.desktop
                .bridge
                .update(id, |r| r.roots.push(dir))
                .expect("update");
        }
        let shown = lab.desktop.overview().expect("o").bindings;
        assert_eq!(shown.len(), 2);
        for (binding, project, dir) in [(&shown[0], "p1", &one), (&shown[1], "p2", &two)] {
            assert_eq!(binding.project_id, project);
            assert_eq!(binding.folders.len(), 1);
            assert_eq!(
                binding.folders[0].dir,
                connect::folder(Some(dir)).expect("dir")
            );
            assert!(binding.folders[0].exists);
        }
    }

    #[test]
    fn an_ai_connection_is_no_source_and_an_uploader_keeps_its_hub() {
        let lab = Lab::new();
        lab.trust(HUB);
        let project = lab.dir.path().join("kho");
        std::fs::create_dir_all(project.join("docs/rag")).expect("mkdir");
        std::fs::write(project.join("docs/rag/a.md"), "# A\n").expect("write");
        let dir = connect::folder(Some(&project)).expect("dir");
        lab.bind(B1, "p1", "P1", &[&dir]);
        lab.desktop.start_sync();
        assert!(lab.desktop.sources().expect("sources").is_empty());
        assert!(!lab.dir.path().join("desktop/sync").exists());
        let agreed = |files: &[&str]| sources::Agreed {
            branch: None,
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            instructions_read: true,
        };
        // The AI's credential is not one to send with.
        let refused = lab.desktop.add_source(
            B1,
            rag_sync::SourceKind::Docs,
            &dir,
            None,
            agreed(&["docs/rag/a.md"]),
        );
        assert_eq!(refused.expect_err("no uploader").code, "pair_again");
        lab.desktop.bridge.remove(B1).expect("remove");

        // An uploader is another kind of credential in another place.
        let record = BindingRecord {
            purpose: Purpose::Sync,
            channel: "internal".into(),
            ..record_of(B2)
        };
        let uploads = Home::at(lab.dir.path().join("desktop/sync"));
        uploads.upsert(&record).expect("uploader");
        assert!(lab.desktop.overview().expect("o").bindings.is_empty());
        let shown = lab.desktop.sources().expect("sources");
        assert_eq!((shown.len(), shown[0].sources.len()), (1, 0));
        assert_eq!(
            lab.desktop.forget_hub(HUB).expect_err("in use").code,
            "hub_in_use"
        );
    }

    #[test]
    fn a_hub_with_a_binding_here_stays_on_the_list() {
        let lab = Lab::new();
        lab.trust(HUB);
        lab.bind(B1, "p1", "P1", &[]);
        assert_eq!(
            lab.desktop.forget_hub(HUB).expect_err("in use").code,
            "hub_in_use"
        );
        lab.desktop.bridge.remove(B1).expect("remove");
        lab.desktop.forget_hub(HUB).expect("forget");
        assert!(lab.desktop.overview().expect("o").hubs.is_empty());
        assert_eq!(
            lab.desktop.forget_hub(HUB).expect_err("gone").code,
            "hub_not_trusted"
        );
    }

    #[test]
    fn a_new_ca_reaches_the_bindings_that_used_our_copy_only() {
        let lab = Lab::new();
        lab.bind(B1, "p1", "P1", &[]);
        lab.bind(B2, "p2", "P2", &[]);
        for (id, ca) in [(B1, "ours-old.pem"), (B2, "elsewhere.pem")] {
            lab.desktop
                .bridge
                .update(id, |r| r.ca_file = Some(ca.into()))
                .expect("update");
        }
        lab.desktop
            .move_bindings_to_ca(HUB, "ours-old.pem", Some("ours-new.pem"))
            .expect("move");
        let files: Vec<_> = lab
            .desktop
            .bridge
            .load()
            .expect("load")
            .into_iter()
            .map(|b| b.ca_file.expect("ca"))
            .collect();
        assert_eq!(files, ["ours-new.pem", "elsewhere.pem"]);
    }

    #[test]
    fn checking_a_connection_needs_the_program_and_the_folder() {
        let lab = Lab::new();
        lab.bind(B1, "p1", "P1", &[]);
        let dir = lab.dir.path().to_string_lossy().into_owned();
        assert_eq!(
            lab.desktop.verify(B1, &dir).expect_err("no exe").code,
            "mcp_exe_missing"
        );
        assert_eq!(
            lab.desktop.verify(B2, &dir).expect_err("no binding").code,
            "pair_again"
        );
        assert_eq!(
            lab.desktop
                .connect(B1, &dir, "bad name")
                .expect_err("name")
                .code,
            "bad_name"
        );
        assert_eq!(
            lab.desktop
                .connect(B1, &dir, DEFAULT_NAME)
                .expect_err("no exe")
                .code,
            "mcp_exe_missing"
        );
        assert_eq!(
            lab.desktop
                .disconnect(B1, "C:\\not-connected")
                .expect_err("not connected")
                .code,
            "folder_not_approved"
        );
    }
}
