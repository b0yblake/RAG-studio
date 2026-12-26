//! REST for what people know about a document (L12, ADR 0014): its profile,
//! the decision on a proposed one, and its published revisions. For signed-in
//! people only; no device or AI credential is accepted here.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Json, Response};
use rag_auth::policy::Role;
use rag_auth::{Principal, devices};
use rag_documents::history::{self, RevisionRow};
use rag_documents::profiles::{
    self, Decision, Kind, Named, NewProfile, Person, ProfileView, Report, Summary,
};
use rag_documents::service::Library;
use rag_documents::{DocError, DocResult};
use rag_search::effect::{self, Standing};
use rag_search::scope::{self, Channel};
use rag_store::rusqlite::{self, Connection};
use serde::{Deserialize, Serialize};

use crate::docs_routes::{OriginBody, denied, if_match, with_etag};
use crate::routes::{ApiJson, Auth, Fail, clock, read, respond, write};
use crate::server::{AppState, Ctx};

// ------------------------------------------------------------- standing ----

/// How a published document that carries a rule stands at `now` for this
/// person, by document id.
fn standings(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    now: &str,
) -> rusqlite::Result<HashMap<String, Standing>> {
    let Ok(scope) = scope::scope(conn, actor, project_id, Channel::Internal, now)? else {
        return Ok(HashMap::new());
    };
    let served: HashSet<&str> = scope.docs.iter().map(|d| d.document_id.as_str()).collect();
    effect::standings(conn, project_id, now, &served)
}

/// The word for a standing. A replacement the person may not see is not
/// mentioned.
fn standing_word(standing: &Standing, visible: impl Fn(&str) -> bool) -> &'static str {
    match standing {
        Standing::InEffect => "in_effect",
        Standing::Scheduled => "scheduled",
        Standing::Expired => "expired",
        Standing::Replaced { by } if visible(by) => "replaced",
        Standing::Replaced { .. } | Standing::Withheld => "withheld",
    }
}

#[derive(Debug, Serialize)]
struct PersonBody {
    id: String,
    name: String,
    /// Still an active member of the project.
    active: bool,
}

impl From<Person> for PersonBody {
    fn from(person: Person) -> Self {
        Self {
            id: person.user_id,
            name: person.name,
            active: person.active,
        }
    }
}

/// What a row of the library says about the profile of its document.
#[derive(Debug, Serialize)]
pub(crate) struct RowProfile {
    code: String,
    scope: String,
    owner: PersonBody,
    effective_from: String,
    effective_to: Option<String>,
    approved: bool,
    /// A proposal waits for a decision (told to writers only).
    pending: bool,
    /// Set for a published document with an approved profile.
    standing: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct Known {
    pub(crate) profiles: HashMap<String, RowProfile>,
    /// For project admins.
    pub(crate) channels: HashMap<String, Vec<String>>,
}

/// Adds profiles and standings to the rows a person may see.
pub(crate) fn row_knowledge(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    now: &str,
    library: &Library,
) -> rusqlite::Result<Known> {
    let mut known = Known::default();
    if library.role == Role::ProjectAdmin {
        known.channels = devices::shared_documents(conn, project_id)?;
    }
    let mut profiles = profiles::standings(conn, project_id)?;
    if profiles.is_empty() {
        return Ok(known);
    }
    let standings = standings(conn, actor, project_id, now)?;
    let listed: HashSet<&str> = library
        .documents
        .iter()
        .map(|row| row.view.id.as_str())
        .collect();
    for row in &library.documents {
        let Some(found) = profiles.remove(&row.view.id) else {
            continue;
        };
        let pending = found.pending.is_some() && row.can_write;
        let approved = found.approved.is_some();
        let said: Option<Summary> = found
            .approved
            .or_else(|| found.pending.filter(|_| row.can_write));
        let Some(said) = said else { continue };
        let served = row.view.state == "active" && row.view.head.is_some() && approved;
        known.profiles.insert(
            row.view.id.clone(),
            RowProfile {
                code: said.code,
                scope: said.scope,
                owner: said.owner.into(),
                effective_from: said.effective_from,
                effective_to: said.effective_to,
                approved,
                pending,
                standing: standings
                    .get(&row.view.id)
                    .filter(|_| served)
                    .map(|standing| standing_word(standing, |id| listed.contains(id))),
            },
        );
    }
    Ok(known)
}

// -------------------------------------------------------------- profile ----

#[derive(Debug, Serialize)]
struct NamedBody {
    id: String,
    path: String,
}

impl From<Named> for NamedBody {
    fn from(named: Named) -> Self {
        Self {
            id: named.document_id,
            path: named.path,
        }
    }
}

#[derive(Debug, Serialize)]
struct CheckedBody {
    #[serde(flatten)]
    document: NamedBody,
    revision_id: String,
    /// Whether that revision is still the published one.
    current: bool,
}

#[derive(Debug, Serialize)]
struct ProfileBody {
    id: String,
    kind: String,
    code: String,
    scope: String,
    owner: PersonBody,
    source: String,
    tests: String,
    effective_from: String,
    effective_to: Option<String>,
    supersedes: Option<NamedBody>,
    requires: Vec<NamedBody>,
    checked: Vec<CheckedBody>,
    state: String,
    proposed_by: String,
    proposed_at: String,
    decided_by: Option<String>,
    decided_at: Option<String>,
    reason: Option<String>,
}

impl From<ProfileView> for ProfileBody {
    fn from(view: ProfileView) -> Self {
        Self {
            id: view.id,
            kind: view.kind,
            code: view.code,
            scope: view.scope,
            owner: view.owner.into(),
            source: view.source,
            tests: view.tests,
            effective_from: view.effective_from,
            effective_to: view.effective_to,
            supersedes: view.supersedes.map(NamedBody::from),
            requires: view.requires.into_iter().map(NamedBody::from).collect(),
            checked: view
                .checked
                .into_iter()
                .map(|source| CheckedBody {
                    document: source.document.into(),
                    revision_id: source.revision_id,
                    current: source.current,
                })
                .collect(),
            state: view.state,
            proposed_by: view.proposed_by,
            proposed_at: view.proposed_at,
            decided_by: view.decided_by,
            decided_at: view.decided_at,
            reason: view.reason,
        }
    }
}

#[derive(Debug, Serialize)]
struct ReplacementBody {
    #[serde(flatten)]
    document: NamedBody,
    from: String,
    published: bool,
}

#[derive(Debug, Serialize)]
struct ProfileReply {
    document_id: String,
    path: String,
    etag: String,
    kind: Option<String>,
    approved: Option<ProfileBody>,
    proposed: Option<ProfileBody>,
    history: Vec<ProfileBody>,
    /// How the published text stands now, with an approved profile.
    standing: Option<&'static str>,
    replaced_by: Option<ReplacementBody>,
    required_by: Vec<NamedBody>,
    can_propose: bool,
    can_decide: bool,
}

/// A report with the standing of the document, decided by the same rules as
/// a search of the same person at the same moment.
fn with_standing(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    now: &str,
    report: Report,
) -> rusqlite::Result<ProfileReply> {
    let standing = if report.approved.is_some() {
        standings(conn, actor, project_id, now)?
            .get(&report.document_id)
            .map(|standing| {
                standing_word(standing, |id| {
                    report
                        .replaced_by
                        .as_ref()
                        .is_some_and(|by| by.document.document_id == id)
                })
            })
    } else {
        None
    };
    let published: bool = conn.query_row(
        "SELECT head_revision_id IS NOT NULL AND state = 'active' FROM documents WHERE id = ?1",
        [&report.document_id],
        |row| row.get(0),
    )?;
    Ok(ProfileReply {
        standing: standing.filter(|_| published),
        document_id: report.document_id,
        path: report.path,
        etag: report.etag,
        kind: report.kind,
        approved: report.approved.map(ProfileBody::from),
        proposed: report.proposed.map(ProfileBody::from),
        history: report.history.into_iter().map(ProfileBody::from).collect(),
        replaced_by: report.replaced_by.map(|by| ReplacementBody {
            document: by.document.into(),
            from: by.from,
            published: by.published,
        }),
        required_by: report
            .required_by
            .into_iter()
            .map(NamedBody::from)
            .collect(),
        can_propose: report.can_propose,
        can_decide: report.can_decide,
    })
}

fn standing_of(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    fixed: Option<String>,
    report: DocResult<Report>,
) -> DocResult<ProfileReply> {
    match report? {
        Ok(report) => {
            let now = clock(conn, fixed)?;
            Ok(Ok(with_standing(conn, actor, project_id, &now, report)?))
        }
        Err(error) => Ok(Err(error)),
    }
}

fn profile_response(reply: ProfileReply) -> Response {
    let etag = reply.etag.clone();
    with_etag(Json(reply).into_response(), &etag)
}

/// `GET P/documents/{id}/profile`.
pub(crate) async fn get_profile(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p, fixed) = (
            session.principal.clone(),
            project_id.clone(),
            state.test_clock(),
        );
        match read(&state, move |conn| {
            let report = profiles::report(conn, &actor, &p, &document_id);
            standing_of(conn, &actor, &p, fixed, report)
        })
        .await?
        {
            Ok(reply) => Ok(profile_response(reply)),
            Err(error) => {
                Err(denied(&state, &ctx, &session, "profile.view", &project_id, error).await)
            }
        }
    }
    .await;
    respond(&ctx, result)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewProfileBody {
    kind: String,
    code: String,
    scope: String,
    #[serde(default)]
    owner_id: Option<String>,
    source: String,
    #[serde(default)]
    tests: String,
    effective_from: String,
    #[serde(default)]
    effective_to: Option<String>,
    /// Ids of documents.
    #[serde(default)]
    supersedes: Option<String>,
    #[serde(default)]
    requires: Vec<String>,
    #[serde(default)]
    checked: Vec<String>,
}

/// `PUT P/documents/{id}/profile`: a proposal, with `If-Match` naming the
/// profile and proposal the person saw.
pub(crate) async fn propose_profile(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<NewProfileBody>,
) -> Response {
    let result = async {
        let Some(kind) = Kind::parse(&body.kind) else {
            return Err(Fail::from(DocError::Invalid("invalid_kind")));
        };
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let (condition, fixed) = (if_match(&headers), state.test_clock());
        let reply = write(&state, move |tx| {
            let report = profiles::propose(
                tx,
                &actor,
                &project_id,
                &document_id,
                &condition,
                &NewProfile {
                    kind,
                    code: &body.code,
                    scope: &body.scope,
                    owner_id: body.owner_id.as_deref(),
                    source: &body.source,
                    tests: &body.tests,
                    effective_from: &body.effective_from,
                    effective_to: body.effective_to.as_deref(),
                    supersedes: body.supersedes.as_deref(),
                    requires: &body.requires,
                    checked: &body.checked,
                },
                Some(&request_id),
            );
            standing_of(tx, &actor, &project_id, fixed, report)
        })
        .await??;
        Ok(profile_response(reply))
    }
    .await;
    respond(&ctx, result)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DecisionBody {
    /// `approve`, `reject` or `cancel`.
    decision: String,
    #[serde(default)]
    reason: String,
}

/// `POST P/documents/{id}/profile/decision`, with `If-Match` naming the
/// proposal the person saw.
pub(crate) async fn decide_profile(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<DecisionBody>,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let (condition, fixed) = (if_match(&headers), state.test_clock());
        let reply = write(&state, move |tx| {
            let decision = match body.decision.as_str() {
                "approve" => Decision::Approve,
                "reject" => Decision::Reject {
                    reason: &body.reason,
                },
                "cancel" => Decision::Cancel,
                _ => return Ok(Err(DocError::Invalid("invalid_decision"))),
            };
            let report = profiles::decide(
                tx,
                &actor,
                &project_id,
                &document_id,
                &condition,
                decision,
                Some(&request_id),
            );
            standing_of(tx, &actor, &project_id, fixed, report)
        })
        .await??;
        Ok(profile_response(reply))
    }
    .await;
    respond(&ctx, result)
}

// -------------------------------------------------------------- history ----

#[derive(Debug, Serialize)]
struct RevisionBody {
    revision_id: String,
    number: i64,
    state: String,
    author_name: String,
    publisher_name: Option<String>,
    published_at: Option<String>,
    size: i64,
    #[serde(flatten)]
    origin: OriginBody,
    #[serde(skip_serializing_if = "Option::is_none")]
    restored_from: Option<String>,
}

impl From<RevisionRow> for RevisionBody {
    fn from(row: RevisionRow) -> Self {
        Self {
            revision_id: row.revision_id,
            number: row.number,
            state: row.state,
            author_name: row.author_name,
            publisher_name: row.publisher_name,
            published_at: row.published_at,
            size: row.size,
            origin: row.origin.into(),
            restored_from: row.restored_from,
        }
    }
}

#[derive(Debug, Serialize)]
struct HistoryReply {
    document_id: String,
    path: String,
    state: String,
    head_revision_id: Option<String>,
    /// Newest first.
    revisions: Vec<RevisionBody>,
    total: i64,
}

/// `GET P/documents/{id}/revisions`: who wrote and who published what, for
/// people who may write the document.
pub(crate) async fn list_revisions(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, p) = (session.principal.clone(), project_id.clone());
        match read(&state, move |conn| {
            history::list_revisions(conn, &actor, &p, &document_id)
        })
        .await?
        {
            Ok(found) => {
                let etag = found.etag;
                let reply = HistoryReply {
                    document_id: found.document_id,
                    path: found.path,
                    state: found.state,
                    head_revision_id: found.head_revision_id,
                    revisions: found
                        .revisions
                        .into_iter()
                        .map(RevisionBody::from)
                        .collect(),
                    total: found.total,
                };
                Ok(with_etag(Json(reply).into_response(), &etag))
            }
            Err(error) => Err(denied(
                &state,
                &ctx,
                &session,
                "document.history",
                &project_id,
                error,
            )
            .await),
        }
    }
    .await;
    respond(&ctx, result)
}
