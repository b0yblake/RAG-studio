//! REST for documents and drafts (L03, PLAN 4.2). Same session, Origin,
//! CSRF and audit rules as the account routes; every request decides
//! access again in the store.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use rag_core::api;
use rag_documents::profiles::{self, Kind};
use rag_documents::publish::{self, JobView, PublishRequest};
use rag_documents::service::{self, DocumentView, DraftView, NewDocument, Origin};
use rag_documents::{DocError, IfMatch, history};
use serde::{Deserialize, Serialize};

use crate::knowledge_routes::{RowProfile, row_knowledge};
use crate::routes::{
    ApiJson, Auth, Fail, clock, denial_reason, read, record_denial, respond, write,
};
use crate::server::{AppState, Ctx};
use crate::upload_routes::GitBody;

/// Room for a 512 KiB document inside a JSON string (escaped line breaks
/// and quotes). The content limit itself is checked after decoding.
pub(crate) const DOCUMENT_BODY_BYTES: usize = 2 * 1024 * 1024;

// --------------------------------------------------------------- bodies ----

#[derive(Debug, Serialize)]
struct HeadBody {
    revision_id: String,
    author_id: String,
    sha256: String,
    size: i64,
    published_at: Option<String>,
    #[serde(flatten)]
    origin: OriginBody,
    /// The earlier revision whose text this one brought back.
    #[serde(skip_serializing_if = "Option::is_none")]
    restored_from: Option<String>,
}

/// Where a text came from: `web`, `sync` (a folder, L11) or `rollback`,
/// and the commit it was sent from.
#[derive(Debug, Serialize)]
pub(crate) struct OriginBody {
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    git: Option<GitBody>,
}

impl From<Origin> for OriginBody {
    fn from(origin: Origin) -> Self {
        Self {
            source: origin.source,
            git: origin.git.map(GitBody::from),
        }
    }
}

#[derive(Debug, Serialize)]
struct DocumentBody {
    id: String,
    project_id: String,
    path: String,
    media_type: &'static str,
    restricted: bool,
    kind: Option<String>,
    state: String,
    etag: String,
    head: Option<HeadBody>,
    created_at: String,
    updated_at: String,
}

impl From<DocumentView> for DocumentBody {
    fn from(view: DocumentView) -> Self {
        Self {
            id: view.id,
            project_id: view.project_id,
            path: view.path,
            media_type: view.media_type.as_str(),
            restricted: view.restricted,
            kind: view.kind,
            state: view.state,
            etag: view.etag,
            head: view.head.map(|head| HeadBody {
                revision_id: head.revision_id,
                author_id: head.author_id,
                sha256: head.sha256,
                size: head.size,
                published_at: head.published_at,
                origin: head.origin.into(),
                restored_from: head.restored_from,
            }),
            created_at: view.created_at,
            updated_at: view.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct DraftBody {
    id: String,
    document_id: String,
    base_revision_id: Option<String>,
    author_id: String,
    sha256: String,
    size: i64,
    etag: String,
    state: String,
    created_at: String,
    updated_at: String,
    #[serde(flatten)]
    origin: OriginBody,
    /// The earlier revision whose text this is, unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    restored_from: Option<String>,
}

impl From<DraftView> for DraftBody {
    fn from(view: DraftView) -> Self {
        Self {
            id: view.id,
            document_id: view.document_id,
            base_revision_id: view.base_revision_id,
            author_id: view.author_id,
            sha256: view.sha256,
            size: view.size,
            etag: view.etag,
            state: view.state,
            created_at: view.created_at,
            updated_at: view.updated_at,
            origin: view.origin.into(),
            restored_from: view.restored_from,
        }
    }
}

#[derive(Serialize)]
struct CreatedReply {
    document: DocumentBody,
    draft: DraftBody,
}

#[derive(Serialize)]
struct DocumentReply {
    document: DocumentBody,
    /// Text of the published head; `null` before the first publication and
    /// for withdrawn documents.
    content: Option<String>,
}

#[derive(Serialize)]
struct DraftReply {
    draft: DraftBody,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct NewDocumentBody {
    path: String,
    #[serde(default)]
    media_type: Option<String>,
    content: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    restricted: bool,
    /// The template it was started from: such a document needs an approved
    /// profile before it is published (L12).
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct NewDraftBody {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    /// Take the text of this earlier revision instead of `content` (L12).
    #[serde(default)]
    from_revision_id: Option<String>,
    /// ETag of the caller's unfinished draft, which this one replaces.
    #[serde(default)]
    discard_draft: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct SaveDraftBody {
    content: String,
    #[serde(default)]
    sha256: Option<String>,
}

pub(crate) fn with_etag(mut response: Response, etag: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(&format!("\"{etag}\"")) {
        response.headers_mut().insert(header::ETAG, value);
    }
    response
}

pub(crate) fn if_match(headers: &HeaderMap) -> IfMatch {
    // A header that is not visible ASCII cannot name one of our tags.
    match headers.get(header::IF_MATCH).map(HeaderValue::to_str) {
        None => IfMatch::Missing,
        Some(Ok(value)) => IfMatch::parse(Some(value)),
        Some(Err(_)) => IfMatch::Tags(Vec::new()),
    }
}

// ------------------------------------------------------------- handlers ----

pub(crate) async fn create_document(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<NewDocumentBody>,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let kind = match body.kind.as_deref().map(Kind::parse) {
            None => None,
            Some(Some(kind)) => Some(kind),
            Some(None) => return Err(DocError::Invalid("invalid_kind").into()),
        };
        let (mut document, draft) = write(&state, move |tx| {
            let made = service::create_document(
                tx,
                &actor,
                &project_id,
                &NewDocument {
                    path: &body.path,
                    media_type: body.media_type.as_deref(),
                    content: &body.content,
                    sha256: body.sha256.as_deref(),
                    restricted: body.restricted,
                },
                Some(&request_id),
            )?;
            if let (Ok((document, _)), Some(kind)) = (&made, kind) {
                profiles::declare_kind(tx, &document.id, kind)?;
            }
            Ok(made)
        })
        .await??;
        document.kind = kind.map(|kind| kind.as_str().to_owned());
        let etag = draft.etag.clone();
        let reply = CreatedReply {
            document: document.into(),
            draft: draft.into(),
        };
        Ok(with_etag(
            (StatusCode::CREATED, Json(reply)).into_response(),
            &etag,
        ))
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn get_document(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p, d) = (
            session.principal.clone(),
            project_id.clone(),
            document_id.clone(),
        );
        match read(&state, move |conn| {
            service::get_document(conn, &actor, &p, &d)
        })
        .await?
        {
            Ok(opened) => {
                let etag = opened.view.etag.clone();
                let reply = DocumentReply {
                    document: opened.view.into(),
                    content: opened.content,
                };
                Ok(with_etag(Json(reply).into_response(), &etag))
            }
            Err(error) => {
                Err(denied(&state, &ctx, &session, "document.view", &project_id, error).await)
            }
        }
    }
    .await;
    respond(&ctx, result)
}

#[derive(Serialize)]
struct MyDraftBody {
    draft: DraftBody,
    job: Option<JobBody>,
}

#[derive(Serialize)]
struct ListedBody {
    #[serde(flatten)]
    document: DocumentBody,
    head_author_name: Option<String>,
    can_write: bool,
    can_withdraw: bool,
    /// What its profile says and how it stands now; `null` without one.
    profile: Option<RowProfile>,
    /// Cloud channels it is shared with; only told to project admins.
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<Vec<String>>,
    /// The caller's own unfinished draft, if any.
    my_draft: Option<MyDraftBody>,
}

#[derive(Serialize)]
struct LibraryReply {
    project_id: String,
    role: &'static str,
    can_create: bool,
    documents: Vec<ListedBody>,
}

/// `GET P/documents` (L04-T01): the documents the caller may see, with
/// what the caller may do on each. The reply carries an ETag of its bytes;
/// a client that polls sends it back in `If-None-Match` and gets 304 while
/// nothing it may see has changed. Access is decided on every call, 304
/// included.
pub(crate) async fn list_documents(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let result = async {
        let (actor, p) = (session.principal.clone(), project_id.clone());
        let fixed = state.test_clock();
        let (library, mut known) = match read(&state, move |conn| {
            let library = match service::list_documents(conn, &actor, &p)? {
                Ok(library) => library,
                Err(error) => return Ok(Err(error)),
            };
            let now = clock(conn, fixed)?;
            let known = row_knowledge(conn, &actor, &p, &now, &library)?;
            Ok(Ok((library, known)))
        })
        .await?
        {
            Ok(found) => found,
            Err(error) => {
                return Err(
                    denied(&state, &ctx, &session, "document.list", &project_id, error).await,
                );
            }
        };
        let reply = LibraryReply {
            project_id: project_id.clone(),
            role: library.role.as_str(),
            can_create: library.can_create,
            documents: library
                .documents
                .into_iter()
                .map(|row| ListedBody {
                    profile: known.profiles.remove(&row.view.id),
                    channels: known.channels.remove(&row.view.id),
                    document: row.view.into(),
                    head_author_name: row.head_author_name,
                    can_write: row.can_write,
                    can_withdraw: row.can_withdraw,
                    my_draft: row.my_draft.map(|mine| MyDraftBody {
                        draft: mine.draft.into(),
                        job: mine.job.map(JobBody::from),
                    }),
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&reply).map_err(|error| Fail::Store(error.to_string()))?;
        let etag = format!("L{}", &rag_documents::sha256_hex(&bytes)[..32]);
        let unchanged = headers
            .get(header::IF_NONE_MATCH)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim() == format!("\"{etag}\""));
        let response = if unchanged {
            StatusCode::NOT_MODIFIED.into_response()
        } else {
            ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
        };
        Ok(with_etag(response, &etag))
    }
    .await;
    respond(&ctx, result)
}

/// The exact published bytes, as a download that browsers never render.
pub(crate) async fn get_source(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p, d) = (
            session.principal.clone(),
            project_id.clone(),
            document_id.clone(),
        );
        match read(&state, move |conn| {
            service::get_source(conn, &actor, &p, &d)
        })
        .await?
        {
            Ok(source) => Ok(source_response(source)),
            Err(error) => Err(denied(
                &state,
                &ctx,
                &session,
                "document.source",
                &project_id,
                error,
            )
            .await),
        }
    }
    .await;
    respond(&ctx, result)
}

/// The exact bytes of the revision a search hit cites (its `source_url`).
/// The head is open to readers; older revisions to writers only, readers
/// get 409 `revision_superseded` and search again.
pub(crate) async fn get_revision_source(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id, revision_id)): Path<(String, String, String)>,
) -> Response {
    let result = async {
        let (actor, p, d) = (
            session.principal.clone(),
            project_id.clone(),
            document_id.clone(),
        );
        match read(&state, move |conn| {
            service::get_revision_source(conn, &actor, &p, &d, &revision_id)
        })
        .await?
        {
            Ok(source) => Ok(source_response(source)),
            Err(error) => Err(denied(
                &state,
                &ctx,
                &session,
                "document.source",
                &project_id,
                error,
            )
            .await),
        }
    }
    .await;
    respond(&ctx, result)
}

/// A download that browsers never render, with the revision and hash.
fn source_response(source: service::Source) -> Response {
    let mut response = (StatusCode::OK, source.bytes).into_response();
    let headers = response.headers_mut();
    let content_type = format!("{}; charset=utf-8", source.media_type.as_str());
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&content_disposition(&source.file_name)) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    for (name, value) in [
        ("x-rag-revision", &source.revision_id),
        ("x-rag-sha256", &source.sha256),
    ] {
        if let Ok(value) = HeaderValue::from_str(value) {
            headers.insert(name, value);
        }
    }
    with_etag(response, &source.etag)
}

pub(crate) async fn create_draft(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<NewDraftBody>,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        if body.from_revision_id.is_some() && (body.content.is_some() || body.sha256.is_some()) {
            return Err(DocError::Invalid("content_or_revision").into());
        }
        let draft = write(&state, move |tx| {
            if let Some(revision_id) = &body.from_revision_id {
                return history::restore_draft(
                    tx,
                    &actor,
                    &project_id,
                    &document_id,
                    revision_id,
                    body.discard_draft.as_deref(),
                    Some(&request_id),
                );
            }
            service::create_draft(
                tx,
                &actor,
                &project_id,
                &document_id,
                body.content.as_deref(),
                body.sha256.as_deref(),
                Some(&request_id),
            )
        })
        .await??;
        let etag = draft.etag.clone();
        let reply = DraftReply {
            draft: draft.into(),
            content: None,
        };
        Ok(with_etag(
            (StatusCode::CREATED, Json(reply)).into_response(),
            &etag,
        ))
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn get_draft(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, draft_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p, d) = (
            session.principal.clone(),
            project_id.clone(),
            draft_id.clone(),
        );
        match read(&state, move |conn| service::get_draft(conn, &actor, &p, &d)).await? {
            Ok(opened) => {
                let etag = opened.view.etag.clone();
                let reply = DraftReply {
                    draft: opened.view.into(),
                    content: opened.content,
                };
                Ok(with_etag(Json(reply).into_response(), &etag))
            }
            Err(error) => {
                Err(denied(&state, &ctx, &session, "draft.view", &project_id, error).await)
            }
        }
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn save_draft(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, draft_id)): Path<(String, String)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<SaveDraftBody>,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let condition = if_match(&headers);
        let draft = write(&state, move |tx| {
            service::save_draft(
                tx,
                &actor,
                &project_id,
                &draft_id,
                &condition,
                &body.content,
                body.sha256.as_deref(),
                Some(&request_id),
            )
        })
        .await??;
        let etag = draft.etag.clone();
        let reply = DraftReply {
            draft: draft.into(),
            content: None,
        };
        Ok(with_etag(Json(reply).into_response(), &etag))
    }
    .await;
    respond(&ctx, result)
}

#[derive(Debug, Serialize)]
struct JobBody {
    id: String,
    kind: String,
    state: String,
    document_id: Option<String>,
    draft_id: Option<String>,
    base_revision_id: Option<String>,
    revision_id: Option<String>,
    snapshot_id: Option<String>,
    error_code: Option<String>,
    attempt: i64,
    created_at: String,
    updated_at: String,
}

impl From<JobView> for JobBody {
    fn from(view: JobView) -> Self {
        Self {
            id: view.id,
            kind: view.kind,
            state: view.state,
            document_id: view.document_id,
            draft_id: view.draft_id,
            base_revision_id: view.base_revision_id,
            revision_id: view.revision_id,
            snapshot_id: view.snapshot_id,
            error_code: view.error_code,
            attempt: view.attempt,
            created_at: view.created_at,
            updated_at: view.updated_at,
        }
    }
}

#[derive(Serialize)]
struct JobReply {
    job: JobBody,
    /// True when an earlier request with the same key created this job.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    replayed: bool,
}

#[derive(Deserialize)]
pub(crate) struct PublishBody {
    draft_id: String,
    #[serde(default)]
    base_revision_id: Option<String>,
}

pub(crate) fn idempotency_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get(api::IDEMPOTENCY_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// 202 with the job and where to follow it: `path` is the route that
/// shows it.
pub(crate) fn accepted(
    path: &'static str,
    project_id: &str,
    job: JobView,
    replayed: bool,
) -> Response {
    let location = path
        .replace("{project_id}", project_id)
        .replace("{job_id}", &job.id);
    let mut response = (
        StatusCode::ACCEPTED,
        Json(JobReply {
            job: job.into(),
            replayed,
        }),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
}

/// `POST P/documents/{id}/publish`: `If-Match` names the document's
/// current ETag, `Idempotency-Key` makes retries safe.
pub(crate) async fn publish(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<PublishBody>,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let (condition, key) = (if_match(&headers), idempotency_key(&headers));
        let project = project_id.clone();
        let accepted_job = write(&state, move |tx| {
            publish::request_publish(
                tx,
                &actor,
                &project,
                &PublishRequest {
                    document_id: &document_id,
                    draft_id: &body.draft_id,
                    base_revision_id: body.base_revision_id.as_deref(),
                    if_match: &condition,
                    idempotency_key: key.as_deref(),
                },
                Some(&request_id),
            )
        })
        .await??;
        state.wake_worker();
        Ok(accepted(
            api::JOB_PATH,
            &project_id,
            accepted_job.job,
            accepted_job.replayed,
        ))
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn get_job(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, job_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p) = (session.principal.clone(), project_id.clone());
        match read(&state, move |conn| {
            publish::get_job(conn, &actor, &p, &job_id)
        })
        .await?
        {
            Ok(job) => Ok(Json(JobReply {
                job: job.into(),
                replayed: false,
            })
            .into_response()),
            Err(error) => Err(denied(&state, &ctx, &session, "job.view", &project_id, error).await),
        }
    }
    .await;
    respond(&ctx, result)
}

/// `POST P/jobs/{job_id}/cancel`: the job as it is now, `cancelled`; 409
/// when it already finished.
pub(crate) async fn cancel_job(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, job_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p) = (session.principal.clone(), project_id.clone());
        let request_id = ctx.request_id.clone();
        match write(&state, move |tx| {
            publish::cancel_job(tx, &actor, &p, &job_id, Some(&request_id))
        })
        .await?
        {
            Ok(job) => Ok(Json(JobReply {
                job: job.into(),
                replayed: false,
            })
            .into_response()),
            Err(error) => {
                Err(denied(&state, &ctx, &session, "job.cancel", &project_id, error).await)
            }
        }
    }
    .await;
    respond(&ctx, result)
}

/// Read denials are audited outside the read; writes audit their own.
pub(crate) async fn denied(
    state: &AppState,
    ctx: &Ctx,
    session: &rag_auth::sessions::ActiveSession,
    action: &'static str,
    project_id: &str,
    error: DocError,
) -> Fail {
    if let DocError::Auth(auth) = &error {
        record_denial(
            state,
            ctx,
            Some(&session.principal),
            action,
            Some(project_id),
            denial_reason(auth),
        )
        .await;
    }
    Fail::Doc(error)
}

/// `attachment` with an ASCII fallback name and the UTF-8 name (RFC 6266,
/// RFC 8187), so Vietnamese file names survive the download.
fn content_disposition(file_name: &str) -> String {
    let ascii: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in file_name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use super::content_disposition;

    #[test]
    fn download_names_are_safe_and_keep_unicode() {
        assert_eq!(
            content_disposition("payment.md"),
            "attachment; filename=\"payment.md\"; filename*=UTF-8''payment.md"
        );
        assert_eq!(
            content_disposition("đối soát \"x\".md"),
            "attachment; filename=\"__i_so_t__x_.md\"; filename*=UTF-8''%C4%91%E1%BB%91i%20so%C3%A1t%20%22x%22.md"
        );
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WithdrawBody {
    reason: String,
}

#[derive(Serialize)]
struct WithdrawReply {
    document: DocumentBody,
    /// The cleanup job that builds a snapshot without the document; reads
    /// are already blocked before it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    job: Option<JobBody>,
}

/// `POST P/documents/{id}/withdraw` (PLAN 4.2): project admins, with a
/// reason and `If-Match` of the document. Reads stop at once; a withdrawn
/// document never comes back.
pub(crate) async fn withdraw(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<WithdrawBody>,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let condition = if_match(&headers);
        let (document, job) = write(&state, move |tx| {
            publish::withdraw(
                tx,
                &actor,
                &project_id,
                &document_id,
                &condition,
                &body.reason,
                Some(&request_id),
            )
        })
        .await??;
        if job.is_some() {
            state.wake_worker();
        }
        let etag = document.etag.clone();
        let response = Json(WithdrawReply {
            document: document.into(),
            job: job.map(JobBody::from),
        })
        .into_response();
        Ok(with_etag(response, &etag))
    }
    .await;
    respond(&ctx, result)
}
