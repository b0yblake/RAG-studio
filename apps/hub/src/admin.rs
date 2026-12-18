//! Local console administration. Runs only while the Hub is stopped: it
//! takes the data root lock, which proves exclusive local access. There is
//! no default account and no default password (L02-T02).

use rag_auth::AuthError;
use rag_auth::accounts::{self, UserView};
use rag_core::data_root::DataRoot;
use rag_store::{DataRootLock, Store, StoreError};

use crate::runtime::{WRITER_STOP_TIMEOUT, exit_code};

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error("the Hub (or another admin command) holds this data root; stop it first")]
    Locked,
    #[error("store: {0}")]
    Store(StoreError),
    #[error("rejected: {0}")]
    Rejected(AuthError),
}

impl AdminError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Locked => exit_code::DATA_ROOT_LOCKED,
            Self::Store(_) => exit_code::FAILURE,
            Self::Rejected(_) => exit_code::USAGE,
        }
    }
}

impl From<StoreError> for AdminError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::DataRootLocked => Self::Locked,
            other => Self::Store(other),
        }
    }
}

/// Creates an active Hub operator. The password must meet the policy; only
/// its Argon2id hash is stored.
pub fn create_operator(
    root: &DataRoot,
    login: &str,
    display_name: &str,
    password: &str,
) -> Result<UserView, AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let phc = accounts::prepare_password(login, password).map_err(AdminError::Rejected)?;
    let (login, display_name) = (login.to_owned(), display_name.to_owned());
    let created = store.write(move |tx| {
        Ok(accounts::bootstrap_operator(
            tx,
            &login,
            &display_name,
            &phc,
        )?)
    })?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    created.map_err(AdminError::Rejected)
}
