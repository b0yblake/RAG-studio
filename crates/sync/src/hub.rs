//! What the uploader asks the Hub, with its own credential: how the
//! approved files stand there, and to store one of them as a draft. There
//! is no call here that publishes, withdraws, deletes or reads a text.

use rag_bridge::hub::{Failure, Session, encode};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::git::Mark;

/// Paths the Hub answers for in one request.
const COMPARED: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub revision_id: String,
    pub sha256: String,
}

/// The person's own unfinished draft of a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub etag: String,
    pub sha256: String,
    #[serde(default)]
    pub base_revision_id: Option<String>,
    /// `open` or `publishing`.
    pub state: String,
}

/// How one path stands on the Hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "standing", rename_all = "snake_case")]
pub enum Standing {
    Free,
    Document {
        document_id: String,
        #[serde(default)]
        head: Option<Head>,
        #[serde(default)]
        draft: Option<Draft>,
    },
    Withdrawn,
    NotYours,
}

/// Where a text goes. The Hub refuses it when something else is there by
/// now, so what was decided a moment ago cannot overwrite anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    New,
    Draft {
        document_id: String,
        base: Option<String>,
    },
    Save {
        document_id: String,
        draft_id: String,
        etag: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload<'a> {
    pub path: &'a str,
    pub content: &'a str,
    pub sha256: &'a str,
    pub git: Option<&'a Mark>,
    pub target: &'a Target,
}

/// The draft a text became.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Stored {
    pub document_id: String,
    pub draft: Draft,
}

pub trait Hub {
    /// One answer for each path, in order.
    fn compare(&mut self, paths: &[&str]) -> Result<Vec<Standing>, Failure>;
    fn put(&mut self, upload: &Upload<'_>) -> Result<Stored, Failure>;
}

/// A Hub over the binding's credential.
pub struct Uplink<'a> {
    session: Session<'a>,
}

fn unreadable() -> Failure {
    Failure::coded("bad_reply", "the Hub sent an unreadable reply")
}

impl<'a> Uplink<'a> {
    pub fn new(session: Session<'a>) -> Self {
        Self { session }
    }

    fn post(
        &mut self,
        action: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Failure> {
        let path = format!(
            "/api/v1/projects/{}/sync/{action}",
            encode(&self.session.record().project_id)
        );
        self.session
            .read("POST", &path, Some(body.to_string().as_bytes()))
    }
}

#[derive(Deserialize)]
struct Compared {
    path: String,
    #[serde(flatten)]
    standing: Standing,
}

#[derive(Deserialize)]
struct CompareReply {
    files: Vec<Compared>,
}

impl Hub for Uplink<'_> {
    fn compare(&mut self, paths: &[&str]) -> Result<Vec<Standing>, Failure> {
        let mut all = Vec::with_capacity(paths.len());
        for part in paths.chunks(COMPARED) {
            let reply = self.post("compare", &json!({ "paths": part }))?;
            let reply: CompareReply = serde_json::from_value(reply).map_err(|_| unreadable())?;
            // An answer about another path would be acted on.
            if reply.files.len() != part.len()
                || reply
                    .files
                    .iter()
                    .zip(part)
                    .any(|(got, asked)| got.path != *asked)
            {
                return Err(unreadable());
            }
            all.extend(reply.files.into_iter().map(|file| file.standing));
        }
        Ok(all)
    }

    /// Sent again after a broken connection: the Hub answers a repeat with
    /// the draft the first one made.
    fn put(&mut self, upload: &Upload<'_>) -> Result<Stored, Failure> {
        let mut body = json!({
            "path": upload.path,
            "content": upload.content,
            "sha256": upload.sha256,
        });
        if let Some(mark) = upload.git {
            body["git"] = json!(mark);
        }
        match upload.target {
            Target::New => {}
            Target::Draft { document_id, base } => {
                body["document_id"] = json!(document_id);
                body["base_revision_id"] = json!(base);
            }
            Target::Save {
                document_id,
                draft_id,
                etag,
            } => {
                body["document_id"] = json!(document_id);
                body["draft"] = json!({ "id": draft_id, "etag": etag });
            }
        }
        let stored: Stored =
            serde_json::from_value(self.post("drafts", &body)?).map_err(|_| unreadable())?;
        if stored.draft.sha256 != upload.sha256 {
            return Err(unreadable());
        }
        Ok(stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standings_are_read_as_the_hub_writes_them() {
        let read = |text: &str| serde_json::from_str::<Compared>(text).map(|c| c.standing);
        assert_eq!(
            read(r#"{"path":"a.md","standing":"free"}"#).expect("free"),
            Standing::Free
        );
        assert_eq!(
            read(r#"{"path":"a.md","standing":"not_yours"}"#).expect("other"),
            Standing::NotYours
        );
        let full = r#"{"path":"a.md","standing":"document","document_id":"d",
            "head":{"revision_id":"r","sha256":"s"},
            "draft":{"id":"x","etag":"e","sha256":"t","base_revision_id":null,"state":"open"}}"#;
        let Standing::Document { head, draft, .. } = read(full).expect("document") else {
            panic!("not a document");
        };
        assert_eq!(head.expect("head").revision_id, "r");
        assert_eq!(draft.expect("draft").base_revision_id, None);
        // A standing this version does not know is not guessed.
        assert!(read(r#"{"path":"a.md","standing":"archived"}"#).is_err());
        assert!(read(r#"{"path":"a.md","standing":"document"}"#).is_err());
    }
}
