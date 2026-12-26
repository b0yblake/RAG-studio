//! Drafts from a chosen folder over REST (L11, ADR 0013).
//!
//! Only a credential paired for this purpose is accepted: a person's
//! session edits on the Web, an AI client's credential only reads. The
//! replies carry ids, hashes and states, never a text.

use axum::extract::{FromRequestParts, Path, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Json, Response};
use rag_auth::AuthError;
use rag_auth::audit::Outcome;
use rag_auth::devices::{DeviceSession, Purpose};
use rag_core::api::error_code;
use rag_documents::DocError;
use rag_documents::service::{DraftView, GitMark, HeadView};
use rag_documents::upload::{self, Compared, Standing, Target, Upload};
use serde::{Deserialize, Serialize};

use crate::device_routes::{bearer, device_session, record_device};
use crate::routes::{ApiJson, Fail, denial_reason, read, respond, write};
use crate::server::{AppState, Ctx};

/// The uploader of one binding.
pub(crate) struct Uploader(DeviceSession);

impl FromRequestParts<AppState> for Uploader {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let Some(token) = bearer(&parts.headers) else {
            return Err(Ctx::from_parts(parts).error(
                StatusCode::UNAUTHORIZED,
                error_code::DEVICE_CREDENTIAL_REQUIRED,
                "only a folder paired for uploading sends drafts here",
            ));
        };
        device_session(parts, state, token, Purpose::Sync)
            .await
            .map(Self)
    }
}

impl Uploader {
    /// Another project answers "not found", as for a reading device.
    async fn check_project(
        &self,
        state: &AppState,
        ctx: &Ctx,
        action: &'static str,
        project_id: &str,
    ) -> Result<(), Fail> {
        if self.0.project_id == project_id {
            return Ok(());
        }
        self.denied(state, ctx, action, project_id, "binding_project")
            .await;
        Err(Fail::Auth(AuthError::NotFound))
    }

    async fn denied(
        &self,
        state: &AppState,
        ctx: &Ctx,
        action: &'static str,
        project_id: &str,
        reason: &'static str,
    ) {
        let project = Some(project_id);
        let outcome = Outcome::Denied;
        record_device(state, ctx, &self.0, action, project, outcome, Some(reason)).await;
    }
}

/// The version of a repository a text was sent from.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GitBody {
    pub(crate) commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) modified: Option<bool>,
}

impl From<GitMark> for GitBody {
    fn from(mark: GitMark) -> Self {
        Self {
            commit: mark.commit,
            modified: mark.modified,
        }
    }
}

#[derive(Serialize)]
struct HeadBody {
    revision_id: String,
    sha256: String,
}

impl From<HeadView> for HeadBody {
    fn from(head: HeadView) -> Self {
        Self {
            revision_id: head.revision_id,
            sha256: head.sha256,
        }
    }
}

#[derive(Serialize)]
struct DraftBody {
    id: String,
    etag: String,
    sha256: String,
    base_revision_id: Option<String>,
    /// `open` or `publishing`.
    state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    git: Option<GitBody>,
}

impl From<DraftView> for DraftBody {
    fn from(draft: DraftView) -> Self {
        Self {
            id: draft.id,
            etag: draft.etag,
            sha256: draft.sha256,
            base_revision_id: draft.base_revision_id,
            state: draft.state,
            git: draft.origin.git.map(GitBody::from),
        }
    }
}

#[derive(Serialize)]
struct FileBody {
    path: String,
    /// `free`, `document`, `withdrawn` or `not_yours`.
    standing: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    document_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    head: Option<HeadBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft: Option<DraftBody>,
}

impl From<Compared> for FileBody {
    fn from(file: Compared) -> Self {
        let (standing, document_id, head, draft) = match file.standing {
            Standing::Free => ("free", None, None, None),
            Standing::Withdrawn => ("withdrawn", None, None, None),
            Standing::NotYours => ("not_yours", None, None, None),
            Standing::Document {
                document_id,
                head,
                draft,
            } => ("document", Some(document_id), head, draft),
        };
        Self {
            path: file.path,
            standing,
            document_id,
            head: head.map(|head| HeadBody::from(*head)),
            draft: draft.map(|draft| DraftBody::from(*draft)),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompareBody {
    paths: Vec<String>,
}

#[derive(Serialize)]
struct CompareReply {
    files: Vec<FileBody>,
}

/// `POST P/sync/compare`: how the named paths stand. The device names only
/// files its person approved.
pub(crate) async fn compare(
    State(state): State<AppState>,
    ctx: Ctx,
    uploader: Uploader,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<CompareBody>,
) -> Response {
    let result = async {
        uploader
            .check_project(&state, &ctx, "sync.compare", &project_id)
            .await?;
        let (actor, project) = (uploader.0.principal.clone(), project_id.clone());
        let compared = read(&state, move |conn| {
            upload::compare(conn, &actor, &project, &body.paths)
        })
        .await?;
        match compared {
            Ok(files) => Ok(Json(CompareReply {
                files: files.into_iter().map(FileBody::from).collect(),
            })
            .into_response()),
            Err(error) => {
                if let DocError::Auth(auth) = &error {
                    let reason = denial_reason(auth);
                    uploader
                        .denied(&state, &ctx, "sync.compare", &project_id, reason)
                        .await;
                }
                Err(Fail::from(error))
            }
        }
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveBody {
    id: String,
    etag: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UploadBody {
    path: String,
    content: String,
    sha256: String,
    #[serde(default)]
    git: Option<GitBody>,
    /// Absent for a path that has no document yet.
    #[serde(default)]
    document_id: Option<String>,
    /// The head the device saw; the new draft starts from it.
    #[serde(default)]
    base_revision_id: Option<String>,
    /// The device's own draft to save into, as it left it.
    #[serde(default)]
    draft: Option<SaveBody>,
}

#[derive(Serialize)]
struct UploadReply {
    document_id: String,
    draft: DraftBody,
}

/// `POST P/sync/drafts`: stores one file as a draft. Never publishes.
pub(crate) async fn put_draft(
    State(state): State<AppState>,
    ctx: Ctx,
    uploader: Uploader,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<UploadBody>,
) -> Response {
    let result = async {
        uploader
            .check_project(&state, &ctx, "sync.upload", &project_id)
            .await?;
        let (actor, binding_id) = (uploader.0.principal.clone(), uploader.0.binding_id.clone());
        let request_id = ctx.request_id.clone();
        let (document, draft) = write(&state, move |tx| {
            let target = match (&body.document_id, &body.draft) {
                (None, None) => Target::New,
                (Some(document_id), None) => Target::Draft {
                    document_id,
                    base_revision_id: body.base_revision_id.as_deref(),
                },
                (Some(document_id), Some(draft)) => Target::Save {
                    document_id,
                    draft_id: &draft.id,
                    etag: &draft.etag,
                },
                (None, Some(_)) => return Ok(Err(DocError::Invalid("document_id_required"))),
            };
            upload::put(
                tx,
                &actor,
                &binding_id,
                &project_id,
                &Upload {
                    path: &body.path,
                    content: &body.content,
                    sha256: &body.sha256,
                    git: body.git.map(|git| GitMark {
                        commit: git.commit,
                        modified: git.modified,
                    }),
                    target,
                },
                Some(&request_id),
            )
        })
        .await??;
        Ok(Json(UploadReply {
            document_id: document.id,
            draft: draft.into(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}
