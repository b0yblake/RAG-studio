//! The permission service (PLAN 3.3). Deny by default: a decision needs an
//! active account, a project membership (direct or through a group) and,
//! for restricted documents, an explicit grant. Every call reads the
//! current state; nothing is cached, so a revocation applies to the next
//! request.

use rag_store::rusqlite::{self, Connection, OptionalExtension, params};

use crate::Principal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Reader,
    Editor,
    ProjectAdmin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reader => "reader",
            Self::Editor => "editor",
            Self::ProjectAdmin => "project_admin",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reader" => Some(Self::Reader),
            "editor" => Some(Self::Editor),
            "project_admin" => Some(Self::ProjectAdmin),
            _ => None,
        }
    }
}

/// What a principal wants to do inside one project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    ViewProject,
    RenameProject,
    ViewMembers,
    /// Add, change or remove another member. Never oneself.
    ManageMember {
        target_user_id: &'a str,
    },
    ReadDocument {
        document_id: &'a str,
    },
    /// `None` creates a new document.
    WriteDocument {
        document_id: Option<&'a str>,
    },
    ReadDraft {
        draft_id: &'a str,
    },
    WithdrawDocument {
        document_id: &'a str,
    },
    /// Declare which rule a document carries, what it supersedes and which
    /// exceptions must be shown with it (K03). Project admins only.
    ApproveRule {
        document_id: &'a str,
    },
    /// Open or close cloud channels for the project, revoke other people's
    /// device bindings in it (L05). Project admins only.
    ManageChannels,
    /// Ask for a sync of the project's index and read what each indexing run
    /// did (L08). Project admins only.
    ManageIndex,
    /// Share a document with cloud channels the project has opened (L05).
    /// Project admins only.
    ShareDocument {
        document_id: &'a str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow {
        role: Role,
    },
    /// Unknown, or the caller may not learn that it exists (HTTP 404).
    NotFound,
    /// Visible, but the action is not allowed for this role (HTTP 403).
    Forbidden,
    /// The account is no longer active (HTTP 401).
    Unauthenticated,
}

impl Decision {
    pub fn is_allowed(self) -> bool {
        matches!(self, Self::Allow { .. })
    }
}

/// Highest role of the user in the project, through direct and group
/// memberships. `None` when the project does not exist or the user has no
/// membership.
pub fn effective_role(
    conn: &Connection,
    user_id: &str,
    project_id: &str,
) -> rusqlite::Result<Option<Role>> {
    let mut stmt = conn.prepare_cached(
        "SELECT m.role FROM memberships m
         JOIN projects p ON p.id = m.project_id
         WHERE m.project_id = ?1
           AND (m.user_id = ?2
                OR m.group_id IN (SELECT group_id FROM group_members WHERE user_id = ?2))",
    )?;
    let roles = stmt.query_map(params![project_id, user_id], |row| row.get::<_, String>(0))?;
    let mut best = None;
    for role in roles {
        if let Some(role) = Role::parse(&role?) {
            best = best.max(Some(role));
        }
    }
    Ok(best)
}

fn account_active(conn: &Connection, user_id: &str) -> rusqlite::Result<bool> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM users WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(status.as_deref() == Some("active"))
}

struct DocumentRow {
    restricted: bool,
}

fn document_in_project(
    conn: &Connection,
    project_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<DocumentRow>> {
    conn.query_row(
        "SELECT restricted FROM documents WHERE id = ?1 AND project_id = ?2",
        params![document_id, project_id],
        |row| {
            Ok(DocumentRow {
                restricted: row.get::<_, i64>(0)? == 1,
            })
        },
    )
    .optional()
}

/// An active grant on the document for the user or one of their groups.
fn has_grant(
    conn: &Connection,
    project_id: &str,
    document_id: &str,
    user_id: &str,
    write: bool,
) -> rusqlite::Result<bool> {
    let permissions = if write {
        "('write')"
    } else {
        "('read', 'write')"
    };
    conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM grants
               WHERE project_id = ?1 AND document_id = ?2 AND revoked_at IS NULL
                 AND permission IN {permissions}
                 AND (user_id = ?3 OR group_id IN (SELECT group_id FROM group_members WHERE user_id = ?3)))"
        ),
        params![project_id, document_id, user_id],
        |row| row.get::<_, i64>(0),
    )
    .map(|found| found == 1)
}

/// Restricted documents of the project the user may read through an active
/// grant (direct or through a group). Search uses it to decide, before
/// ranking, which restricted documents are in scope; project admins see
/// every restricted document without a grant.
pub fn granted_documents(
    conn: &Connection,
    project_id: &str,
    user_id: &str,
) -> rusqlite::Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT document_id FROM grants
         WHERE project_id = ?1 AND document_id IS NOT NULL AND revoked_at IS NULL
           AND permission IN ('read', 'write')
           AND (user_id = ?2 OR group_id IN (SELECT group_id FROM group_members WHERE user_id = ?2))",
    )?;
    let ids = stmt.query_map(params![project_id, user_id], |row| row.get::<_, String>(0))?;
    ids.collect()
}

/// Whether the document is visible to this role: unrestricted documents to
/// every member, restricted ones to project admins and grantees.
fn can_see_document(
    conn: &Connection,
    role: Role,
    project_id: &str,
    document_id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<DocumentRow>> {
    let Some(doc) = document_in_project(conn, project_id, document_id)? else {
        return Ok(None);
    };
    if doc.restricted
        && role != Role::ProjectAdmin
        && !has_grant(conn, project_id, document_id, user_id, false)?
    {
        return Ok(None);
    }
    Ok(Some(doc))
}

/// Decides one action. Database errors propagate so the caller denies the
/// request (fail closed).
pub fn authorize(
    conn: &Connection,
    principal: &Principal,
    project_id: &str,
    action: Action<'_>,
) -> rusqlite::Result<Decision> {
    if !account_active(conn, &principal.user_id)? {
        return Ok(Decision::Unauthenticated);
    }
    let Some(role) = effective_role(conn, &principal.user_id, project_id)? else {
        return Ok(Decision::NotFound);
    };
    let me = principal.user_id.as_str();
    let allow = Decision::Allow { role };
    let admin_only = |role: Role| {
        if role == Role::ProjectAdmin {
            allow
        } else {
            Decision::Forbidden
        }
    };

    Ok(match action {
        Action::ViewProject => allow,
        Action::RenameProject
        | Action::ViewMembers
        | Action::ManageChannels
        | Action::ManageIndex => admin_only(role),
        Action::ManageMember { target_user_id } => {
            if role != Role::ProjectAdmin || target_user_id == me {
                Decision::Forbidden
            } else {
                allow
            }
        }
        Action::ReadDocument { document_id } => {
            match can_see_document(conn, role, project_id, document_id, me)? {
                Some(_) => allow,
                None => Decision::NotFound,
            }
        }
        Action::WithdrawDocument { document_id }
        | Action::ApproveRule { document_id }
        | Action::ShareDocument { document_id } => {
            match can_see_document(conn, role, project_id, document_id, me)? {
                Some(_) => admin_only(role),
                None => Decision::NotFound,
            }
        }
        Action::WriteDocument { document_id: None } => {
            if role >= Role::Editor {
                allow
            } else {
                Decision::Forbidden
            }
        }
        Action::WriteDocument {
            document_id: Some(document_id),
        } => match can_see_document(conn, role, project_id, document_id, me)? {
            None => Decision::NotFound,
            Some(_) if role == Role::ProjectAdmin => allow,
            Some(doc) if role == Role::Editor => {
                if !doc.restricted || has_grant(conn, project_id, document_id, me, true)? {
                    allow
                } else {
                    Decision::Forbidden
                }
            }
            Some(_) => Decision::Forbidden,
        },
        Action::ReadDraft { draft_id } => {
            let draft: Option<(String, String)> = conn
                .query_row(
                    "SELECT d.document_id, d.author_id FROM drafts d
                     JOIN documents doc ON doc.id = d.document_id
                     WHERE d.id = ?1 AND doc.project_id = ?2",
                    params![draft_id, project_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            match draft {
                None => Decision::NotFound,
                Some(_) if role == Role::ProjectAdmin => allow,
                Some((document_id, author)) if role == Role::Editor => {
                    let visible =
                        can_see_document(conn, role, project_id, &document_id, me)?.is_some();
                    if visible
                        && (author == me || has_grant(conn, project_id, &document_id, me, true)?)
                    {
                        allow
                    } else {
                        Decision::NotFound
                    }
                }
                // Readers may not learn that drafts exist.
                Some(_) => Decision::NotFound,
            }
        }
    })
}
