//! Drafts sent from a folder a person chose on their machine (L11,
//! ADR 0013).
//!
//! The uploader learns how its files stand against the Hub ([`compare`])
//! and stores one file at a time as a draft ([`put`]). It never publishes
//! and never receives a text. Whatever someone else did meanwhile stays: a
//! new head, a draft changed on the Web, a document withdrawn or already
//! there make [`put`] refuse, and a person decides.
//!
//! Every call decides access again: an uploader whose owner is no longer an
//! editor is refused at its next request.

use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::{self, Action, Decision};
use rag_auth::projects::decision_error;
use rag_auth::{AuthError, Principal};
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::content::{Accept, check_content, normalize_path};
use crate::service::{
    self, DocumentView, DraftView, GitMark, HeadView, NewDocument, Origin, allow_write,
    denial_reason, deny, document_view, head_view, insert_draft, load_document, must_draft,
    store_blob, update_draft,
};
use crate::{DocError, DocResult, IfMatch};

/// Paths one [`compare`] answers for.
pub const MAX_COMPARED: usize = 500;

/// How a path stands on the Hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// No document has this path.
    Free,
    /// The person may write it.
    Document {
        document_id: String,
        head: Option<Box<HeadView>>,
        /// The person's newest unfinished draft of it.
        draft: Option<Box<DraftView>>,
    },
    /// Withdrawn documents never come back.
    Withdrawn,
    /// It exists, and this person may not write it.
    NotYours,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
    /// As asked.
    pub path: String,
    pub standing: Standing,
}

/// Where each path stands, for a person who may write in the project. No
/// text is returned, only ids and hashes.
pub fn compare(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    paths: &[String],
) -> DocResult<Vec<Compared>> {
    let action = Action::WriteDocument { document_id: None };
    match policy::authorize(conn, actor, project_id, action)? {
        Decision::Allow { .. } => {}
        decision => return Ok(Err(decision_error(decision).into())),
    }
    if paths.len() > MAX_COMPARED {
        return Ok(Err(DocError::Invalid("too_many_paths")));
    }
    let mut out = Vec::with_capacity(paths.len());
    for asked in paths {
        let (path, _) = match normalize_path(asked, None, Accept::DocumentsAndCode) {
            Ok(found) => found,
            Err(error) => return Ok(Err(error)),
        };
        out.push(Compared {
            standing: standing(conn, actor, project_id, &path)?,
            path: asked.clone(),
        });
    }
    Ok(Ok(out))
}

fn document_at(
    conn: &Connection,
    project_id: &str,
    path: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM documents WHERE project_id = ?1 AND path = ?2 COLLATE NOCASE",
        params![project_id, path],
        |row| row.get(0),
    )
    .optional()
}

fn standing(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    path: &str,
) -> rusqlite::Result<Standing> {
    let Some(document_id) = document_at(conn, project_id, path)? else {
        return Ok(Standing::Free);
    };
    let action = Action::WriteDocument {
        document_id: Some(&document_id),
    };
    if !policy::authorize(conn, actor, project_id, action)?.is_allowed() {
        return Ok(Standing::NotYours);
    }
    let Some(doc) = load_document(conn, project_id, &document_id)? else {
        return Ok(Standing::Free);
    };
    if doc.state != "active" {
        return Ok(Standing::Withdrawn);
    }
    let head = match &doc.head_revision_id {
        Some(id) => Some(Box::new(head_view(conn, id)?)),
        None => None,
    };
    let draft = match newest_draft(conn, &actor.user_id, &document_id)? {
        Some(id) => Some(Box::new(must_draft(conn, &id)?)),
        None => None,
    };
    Ok(Standing::Document {
        document_id,
        head,
        draft,
    })
}

fn newest_draft(
    conn: &Connection,
    user_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM drafts
         WHERE document_id = ?1 AND author_id = ?2 AND state IN ('open', 'publishing')
         ORDER BY updated_at DESC, id DESC LIMIT 1",
        params![document_id, user_id],
        |row| row.get(0),
    )
    .optional()
}

/// What a file is stored as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target<'a> {
    /// A new document at the path.
    New,
    /// A new draft of an existing document, on the head the uploader saw.
    Draft {
        document_id: &'a str,
        base_revision_id: Option<&'a str>,
    },
    /// The uploader's own draft, still as it left it.
    Save {
        document_id: &'a str,
        draft_id: &'a str,
        etag: &'a str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload<'a> {
    pub path: &'a str,
    pub content: &'a str,
    pub sha256: &'a str,
    pub git: Option<GitMark>,
    pub target: Target<'a>,
}

/// Stores one file as the caller's draft. Sending the same request again
/// after a lost reply returns the draft it made the first time. Audited as
/// the device `binding_id`, on behalf of `actor`.
pub fn put(
    tx: &Transaction<'_>,
    actor: &Principal,
    binding_id: &str,
    project_id: &str,
    upload: &Upload<'_>,
    request_id: Option<&str>,
) -> DocResult<(DocumentView, DraftView)> {
    let event = Event {
        request_id,
        actor: Some(actor),
        device_id: Some(binding_id),
        action: "sync.upload",
        project_id: Some(project_id),
        ..Event::default()
    };
    let (path, _) = match normalize_path(upload.path, None, Accept::DocumentsAndCode) {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    if let Some(mark) = &upload.git
        && !(matches!(mark.commit.len(), 40 | 64)
            && mark
                .commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return Ok(Err(DocError::Invalid("invalid_git_commit")));
    }
    // The uploader looked already; a changed or careless one is stopped here.
    if rag_core::secret::holds_secret(upload.content) {
        deny(tx, &event, "secret_detected")?;
        return Ok(Err(DocError::Unsafe("secret_detected")));
    }
    let origin = Origin {
        source: "sync".into(),
        git: upload.git.clone(),
    };
    let (document_id, draft) = match &upload.target {
        Target::New => {
            if let Some(document_id) = document_at(tx, project_id, &path)? {
                // Only a repeat of the caller's own first upload goes on.
                let action = Action::WriteDocument {
                    document_id: Some(&document_id),
                };
                if let Err(error) = allow_write(tx, actor, project_id, action, &event)? {
                    return Ok(Err(error));
                }
                let Some(doc) = load_document(tx, project_id, &document_id)? else {
                    return Ok(Err(AuthError::NotFound.into()));
                };
                let repeated = match newest_draft(tx, &actor.user_id, &document_id)? {
                    Some(id) if doc.state == "active" && doc.head_revision_id.is_none() => {
                        Some(must_draft(tx, &id)?)
                            .filter(|draft| draft.sha256.eq_ignore_ascii_case(upload.sha256))
                    }
                    _ => None,
                };
                return match repeated {
                    Some(draft) => Ok(Ok((document_view(tx, doc)?, draft))),
                    None => Ok(Err(DocError::Conflict("path_exists"))),
                };
            }
            let made = service::create(
                tx,
                actor,
                project_id,
                &NewDocument {
                    path: &path,
                    media_type: None,
                    content: upload.content,
                    sha256: Some(upload.sha256),
                    restricted: false,
                },
                Accept::DocumentsAndCode,
                &origin,
                request_id,
            )?;
            if let Ok((document, _)) = &made {
                let object_id = Some(document.id.as_str());
                audit::record(tx, &Event { object_id, ..event }, Outcome::Ok)?;
            }
            return Ok(made);
        }
        Target::Draft { document_id, .. } => (*document_id, None),
        Target::Save {
            document_id,
            draft_id,
            etag,
        } => (*document_id, Some((*draft_id, *etag))),
    };

    let event = Event {
        object_id: Some(document_id),
        ..event
    };
    let action = Action::WriteDocument {
        document_id: Some(document_id),
    };
    if let Err(error) = allow_write(tx, actor, project_id, action, &event)? {
        return Ok(Err(error));
    }
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    if !doc.path.eq_ignore_ascii_case(&path) {
        return Ok(Err(DocError::Conflict("path_mismatch")));
    }
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    let hash = match check_content(&doc.path, upload.content, Some(upload.sha256)) {
        Ok(hash) => hash,
        Err(error) => return Ok(Err(error)),
    };
    let base_changed = || {
        Ok(Err(DocError::BaseChanged {
            head_revision_id: doc.head_revision_id.clone(),
            etag: doc.etag.clone(),
        }))
    };

    let draft_id = match (draft, &upload.target) {
        (Some((draft_id, etag)), _) => {
            let draft = match service::load_draft(tx, draft_id)? {
                // An admin may open other people's drafts; an uploader saves
                // only its owner's.
                Some(draft) if draft.document_id == doc.id && draft.author_id == actor.user_id => {
                    draft
                }
                _ => {
                    deny(tx, &event, denial_reason(Decision::NotFound))?;
                    return Ok(Err(AuthError::NotFound.into()));
                }
            };
            match draft.state.as_str() {
                "open" => {}
                "publishing" => return Ok(Err(DocError::Conflict("publish_in_progress"))),
                _ => return Ok(Err(DocError::Conflict("draft_closed"))),
            }
            if draft.base_revision_id != doc.head_revision_id {
                return base_changed();
            }
            if draft.sha256 == hash && draft.etag != etag {
                // The reply to the same save was lost.
                return Ok(Ok((document_view(tx, doc)?, draft)));
            }
            if let Err(error) = IfMatch::Tags(vec![etag.to_owned()]).check(&draft.etag) {
                return Ok(Err(error));
            }
            store_blob(tx, &hash, upload.content)?;
            update_draft(tx, &draft, &hash, &origin)?;
            draft.id
        }
        (
            None,
            Target::Draft {
                base_revision_id, ..
            },
        ) => {
            if doc.head_revision_id.as_deref() != *base_revision_id {
                return base_changed();
            }
            if let Some(id) = newest_draft(tx, &actor.user_id, &doc.id)? {
                let draft = must_draft(tx, &id)?;
                if draft.sha256 == hash
                    && draft.state == "open"
                    && draft.base_revision_id == doc.head_revision_id
                {
                    return Ok(Ok((document_view(tx, doc)?, draft)));
                }
            }
            store_blob(tx, &hash, upload.content)?;
            insert_draft(
                tx,
                &doc.id,
                doc.head_revision_id.as_deref(),
                &actor.user_id,
                &hash,
                &origin,
            )?
        }
        (None, _) => return Ok(Err(DocError::Invalid("invalid_target"))),
    };
    audit::record(tx, &event, Outcome::Ok)?;
    let draft = must_draft(tx, &draft_id)?;
    Ok(Ok((document_view(tx, doc)?, draft)))
}
