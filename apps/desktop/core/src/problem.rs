//! What went wrong, for the window: a code it has words for, and the
//! technical message for the person who helps.

use rag_bridge::hub::{EXIT_NETWORK, EXIT_PAIR_AGAIN, Failure};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

impl Problem {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
        }
    }

    /// Something on this machine: a file, a program, the settings.
    pub fn local(message: impl Into<String>) -> Self {
        Self::new("local", message)
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        let code = failure.code.unwrap_or_else(|| {
            match failure.exit {
                EXIT_PAIR_AGAIN => "pair_again",
                EXIT_NETWORK => "hub_unavailable",
                _ => "local",
            }
            .to_owned()
        });
        Self {
            code,
            message: failure.message,
        }
    }
}
