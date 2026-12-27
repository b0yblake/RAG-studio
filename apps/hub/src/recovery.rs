//! `rag-hub backup …` and `rag-hub restore …` (L14, ADR 0016). A backup is
//! made beside a running Hub; everything about restoring needs it stopped.

use std::path::PathBuf;

use clap::{Args, Subcommand};
use rag_backup::create::ModelUse;
use rag_backup::key::{self, BackupKey, RestoreKey};
use rag_backup::restore::{self, AccessFrom, Approval, Change, Report};
use rag_backup::{BackupError, access, create};
use rag_core::data_root::DataRoot;
use rag_hub::config::{ConfigError, DataRootArg};
use rag_hub::runtime::exit_code;

#[derive(Debug, Subcommand)]
pub enum BackupCommand {
    /// Make the two key files. Move the restore key away from this machine
    /// and away from the backups: whoever has it can read them, and without
    /// it no backup can be read.
    Keygen {
        /// New file for the key that makes backups. Stays on the Hub.
        #[arg(long)]
        backup_key: PathBuf,
        /// New file for the key that reads them.
        #[arg(long)]
        restore_key: PathBuf,
    },
    /// Back up the whole library. The Hub may be running.
    Create(BackupArgs),
    /// Write the current rights and withdrawals (rag-access.ragb), replacing
    /// the last ones. Run it often: a restore compares with this file.
    Access(BackupArgs),
}

#[derive(Debug, Args)]
pub struct BackupArgs {
    #[command(flatten)]
    data_root: DataRootArg,
    /// The backup key.
    #[arg(long)]
    key: PathBuf,
    /// Existing folder outside the data root, best on another machine.
    #[arg(long)]
    to: PathBuf,
}

#[derive(Debug, Subcommand)]
pub enum RestoreCommand {
    /// Bring a backup to an empty data root. Every session and device stops
    /// working; rights come back only as far as the newest known state
    /// confirms them.
    Apply {
        #[command(flatten)]
        data_root: DataRootArg,
        #[arg(long)]
        backup: PathBuf,
        /// The restore key.
        #[arg(long)]
        key: PathBuf,
        #[command(flatten)]
        from: FromArgs,
    },
    /// List the rights that wait for a person.
    Review {
        #[command(flatten)]
        data_root: DataRootArg,
    },
    /// Put waiting rights back in force.
    Approve {
        #[command(flatten)]
        data_root: DataRootArg,
        /// Every project and account that waits.
        #[arg(long, conflicts_with = "project")]
        all: bool,
        /// Or this project, by the id `review` shows. May be repeated.
        #[arg(long)]
        project: Vec<String>,
        /// Only this login now; the others go on waiting. May be repeated.
        #[arg(long)]
        only: Vec<String>,
        /// Never this login: it loses the right that waits. May be repeated.
        #[arg(long)]
        without: Vec<String>,
        /// No password was changed after the backup: trust the old ones.
        #[arg(long)]
        keep_passwords: bool,
    },
}

/// Where the rights taken away after the backup are known from. One of
/// them must be named: nothing is assumed.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct FromArgs {
    /// Data root of the old library, whole and with its Hub stopped.
    #[arg(long)]
    old_library: Option<PathBuf>,
    /// The newest rag-access.ragb.
    #[arg(long)]
    access: Option<PathBuf>,
    /// Neither exists any more: every right waits for a person.
    #[arg(long)]
    no_access_state: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum RecoveryError {
    #[error("{0}")]
    Config(#[from] ConfigError),
    #[error("{0}")]
    Backup(#[from] BackupError),
}

impl RecoveryError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Config(_) => exit_code::INVALID_CONFIG,
            Self::Backup(BackupError::Refused(_) | BackupError::Key(_)) => exit_code::USAGE,
            Self::Backup(_) => exit_code::FAILURE,
        }
    }
}

pub fn backup(command: BackupCommand) -> Result<(), RecoveryError> {
    match command {
        BackupCommand::Keygen {
            backup_key,
            restore_key,
        } => {
            let pair = key::generate()?;
            // The restore key first: a backup key without it makes backups
            // that nobody can read.
            pair.save(&restore_key)?;
            pair.backup_key().save(&backup_key)?;
            println!("key {}", pair.backup_key().id());
            println!("  backup key:  {}", backup_key.display());
            println!("  restore key: {}", restore_key.display());
            println!("move the restore key to a safe place away from this machine and the backups");
        }
        BackupCommand::Create(args) => {
            let (root, key) = args.open()?;
            let (path, report) = create::create(&root, &key, &args.to)?;
            println!("backup {}", path.display());
            println!(
                "  everything before {} · {} bytes · {} s",
                report.cut_at, report.bytes, report.seconds
            );
            println!("  sha256 {}", report.sha256);
            println!(
                "  {} documents, {} versions, {} drafts; {} stored texts checked, {} in use",
                report.counts.documents,
                report.counts.revisions,
                report.counts.drafts,
                report.blobs_checked,
                report.blobs_referenced
            );
        }
        BackupCommand::Access(args) => {
            let (root, key) = args.open()?;
            let (path, state) = access::export(&root, &key, &args.to)?;
            println!("access rights {} as of {}", path.display(), state.taken_at);
        }
    }
    Ok(())
}

impl BackupArgs {
    fn open(&self) -> Result<(DataRoot, BackupKey), RecoveryError> {
        Ok((self.data_root.resolve()?, BackupKey::load(&self.key)?))
    }
}

pub fn restore(command: RestoreCommand) -> Result<(), RecoveryError> {
    match command {
        RestoreCommand::Apply {
            data_root,
            backup,
            key,
            from,
        } => {
            let root = data_root.resolve()?;
            let key = RestoreKey::load(&key)?;
            let old = from
                .old_library
                .map(|path| {
                    DataRootArg {
                        data_root: Some(path),
                    }
                    .resolve()
                })
                .transpose()?;
            let source = match (&old, &from.access) {
                (Some(old), _) => AccessFrom::OldLibrary(old),
                (None, Some(path)) => AccessFrom::File(path),
                (None, None) => AccessFrom::Nothing,
            };
            print_report(&root, &restore::apply(&backup, &key, &root, source)?);
        }
        RestoreCommand::Review { data_root } => {
            print_waiting(&restore::waiting_rights(&data_root.resolve()?)?);
        }
        RestoreCommand::Approve {
            data_root,
            all,
            project,
            only,
            without,
            keep_passwords,
        } => {
            let done = restore::approve(
                &data_root.resolve()?,
                &Approval {
                    all,
                    projects: project,
                    only,
                    without,
                    keep_passwords,
                },
            )?;
            println!(
                "confirmed {} accounts and {} memberships; {} refused, {} still waiting",
                done.accounts.len(),
                done.memberships,
                done.refused,
                done.still_waiting
            );
            for login in &done.need_password {
                println!(
                    "  {login} needs a new password: rag-hub admin set-password --login {login}"
                );
            }
        }
    }
    Ok(())
}

fn print_changes(title: &str, changes: &[Change]) {
    if changes.is_empty() {
        return;
    }
    println!("{title}: {}", changes.len());
    for change in changes {
        match &change.project {
            Some(project) => println!("  {} · {project} · {}", change.kind, change.what),
            None => println!("  {} · {}", change.kind, change.what),
        }
    }
}

fn print_report(root: &DataRoot, report: &Report) {
    println!(
        "restored to {} in {} s",
        root.path().display(),
        report.seconds.total
    );
    println!("  everything before {} is back", report.cut_at);
    println!(
        "  {} documents, {} versions, {} drafts; {} stored texts checked",
        report.counts.documents,
        report.counts.revisions,
        report.counts.drafts,
        report.blobs_checked
    );
    println!(
        "  ended: {} sessions, {} devices, {} tokens, {} unfinished jobs",
        report.ended.sessions, report.ended.devices, report.ended.tokens, report.ended.jobs
    );
    match &report.access_as_of {
        Some(at) => println!(
            "  rights compared with the state of {at} ({})",
            report.access_source
        ),
        None => println!("  nothing to compare the rights with"),
    }
    print_changes("taken away again", &report.taken_away);
    print_changes("not in the backup, to be done again", &report.lost);
    if !report.models.is_empty() {
        println!("models to import again (not in the backup):");
        for ModelUse {
            id,
            name,
            kind,
            state,
        } in &report.models
        {
            println!("  {kind} {id} · {name} · {state}");
        }
    }
    if report.waiting_accounts + report.waiting_memberships > 0 {
        println!(
            "{} accounts and {} memberships wait for a person: rag-hub restore review, then approve",
            report.waiting_accounts, report.waiting_memberships
        );
    }
    println!(
        "report: {}",
        root.path().join(restore::REPORT_FILE).display()
    );
}

fn print_waiting(waiting: &restore::Waiting) {
    let Some(cut_at) = &waiting.cut_at else {
        println!("this library was never restored");
        return;
    };
    if waiting.accounts.is_empty() && waiting.projects.is_empty() {
        println!("nothing waits");
        return;
    }
    match &waiting.access_as_of {
        Some(at) => println!("rights as of {at}; the backup is of {cut_at}"),
        None => {
            println!("rights as of the backup, {cut_at}; what was taken away later is NOT known")
        }
    }
    for project in &waiting.projects {
        println!(
            "project {} · {} · {} documents served, {} withdrawn",
            project.id, project.name, project.documents, project.withdrawn
        );
        for (who, role) in &project.members {
            println!("  {who} · {role}");
        }
    }
    println!("accounts:");
    for (login, operator, password) in &waiting.accounts {
        println!(
            "  {login}{}{}",
            if *operator { " · operator" } else { "" },
            if *password {
                ""
            } else {
                " · needs a new password"
            }
        );
    }
}
