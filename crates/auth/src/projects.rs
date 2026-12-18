//! Projects and memberships. Project IDs are UUIDs issued by the Hub and
//! never change; renaming touches only the name. Nobody raises their own
//! rights: operators cannot make themselves admin of a project they create,
//! and project admins cannot change their own membership.

use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::accounts::{self, is_active_operator};
use crate::audit::{self, Event, Outcome};
use crate::policy::{self, Action, Decision, Role};
use crate::{AuthError, DbResult, NOW, Principal, new_id};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub policy_rev: i64,
    /// The caller's effective role.
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberView {
    pub user_id: String,
    pub login: String,
    pub display_name: String,
    pub role: Role,
    pub status: String,
}

pub fn normalize_name(name: &str) -> Result<String, AuthError> {
    let name = name.trim();
    let len = name.chars().count();
    if !(1..=100).contains(&len) || name.chars().any(char::is_control) {
        return Err(AuthError::Invalid("invalid_project_name"));
    }
    Ok(name.to_owned())
}

/// Maps a negative decision to the business error the client sees.
pub fn decision_error(decision: Decision) -> AuthError {
    match decision {
        Decision::Unauthenticated => AuthError::Unauthenticated,
        Decision::NotFound => AuthError::NotFound,
        Decision::Forbidden | Decision::Allow { .. } => AuthError::Forbidden("role_required"),
    }
}

fn denial_reason(decision: Decision) -> &'static str {
    match decision {
        Decision::Unauthenticated => "inactive_account",
        Decision::NotFound => "not_visible",
        Decision::Forbidden | Decision::Allow { .. } => "role_required",
    }
}

/// Raises the project's policy revision; returns the new value.
fn bump_policy(tx: &Transaction<'_>, project_id: &str) -> rusqlite::Result<i64> {
    tx.query_row(
        &format!("UPDATE projects SET policy_rev = policy_rev + 1, updated_at = {NOW} WHERE id = ?1 RETURNING policy_rev"),
        [project_id],
        |row| row.get(0),
    )
}

pub fn policy_rev(conn: &Connection, project_id: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT policy_rev FROM projects WHERE id = ?1",
        [project_id],
        |row| row.get(0),
    )
    .optional()
}

/// Checks `action` and records a denial in the audit. `Ok(Ok(role))` when
/// allowed.
fn authorize_write(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    action: Action<'_>,
    event: &Event<'_>,
) -> DbResult<Role> {
    match policy::authorize(tx, actor, project_id, action)? {
        Decision::Allow { role } => Ok(Ok(role)),
        decision => {
            audit::record(
                tx,
                &Event {
                    reason: Some(denial_reason(decision)),
                    ..event.clone()
                },
                Outcome::Denied,
            )?;
            Ok(Err(decision_error(decision)))
        }
    }
}

/// An operator creates a project and names its first admin, who must be
/// another active account.
pub fn create_project(
    tx: &Transaction<'_>,
    actor: &Principal,
    name: &str,
    admin_user_id: &str,
    request_id: Option<&str>,
) -> DbResult<ProjectView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "project.create",
        ..Event::default()
    };
    if !is_active_operator(tx, &actor.user_id)? {
        audit::record(
            tx,
            &Event {
                reason: Some("operator_required"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Forbidden("operator_required")));
    }
    if admin_user_id == actor.user_id {
        audit::record(
            tx,
            &Event {
                reason: Some("self_grant"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Forbidden("self_grant")));
    }
    let name = match normalize_name(name) {
        Ok(name) => name,
        Err(error) => return Ok(Err(error)),
    };
    let admin_active: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1 AND status = 'active')",
        [admin_user_id],
        |row| row.get::<_, i64>(0).map(|v| v == 1),
    )?;
    if !admin_active {
        return Ok(Err(AuthError::Invalid("unknown_user")));
    }
    let id = new_id();
    tx.execute(
        &format!("INSERT INTO projects (id, name, policy_rev, created_at, updated_at) VALUES (?1, ?2, 1, {NOW}, {NOW})"),
        params![id, name],
    )?;
    tx.execute(
        &format!("INSERT INTO memberships (id, project_id, user_id, role, policy_rev, created_at) VALUES (?1, ?2, ?3, 'project_admin', 1, {NOW})"),
        params![new_id(), id, admin_user_id],
    )?;
    audit::record(
        tx,
        &Event {
            project_id: Some(&id),
            object_id: Some(admin_user_id),
            ..event
        },
        Outcome::Ok,
    )?;
    // The operator is not a member: the view carries the admin's role only
    // to describe what was created.
    Ok(Ok(ProjectView {
        id,
        name,
        policy_rev: 1,
        role: Role::ProjectAdmin,
    }))
}

pub fn rename_project(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    name: &str,
    request_id: Option<&str>,
) -> DbResult<ProjectView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "project.rename",
        project_id: Some(project_id),
        ..Event::default()
    };
    let role = match authorize_write(tx, actor, project_id, Action::RenameProject, &event)? {
        Ok(role) => role,
        Err(error) => return Ok(Err(error)),
    };
    let name = match normalize_name(name) {
        Ok(name) => name,
        Err(error) => return Ok(Err(error)),
    };
    let policy_rev: i64 = tx.query_row(
        &format!(
            "UPDATE projects SET name = ?2, updated_at = {NOW} WHERE id = ?1 RETURNING policy_rev"
        ),
        params![project_id, name],
        |row| row.get(0),
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(ProjectView {
        id: project_id.to_owned(),
        name,
        policy_rev,
        role,
    }))
}

/// Projects where the caller is a member, directly or through a group.
/// Nothing about other projects, not even a count.
pub fn list_projects(conn: &Connection, actor: &Principal) -> rusqlite::Result<Vec<ProjectView>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, p.policy_rev, m.role
         FROM projects p
         JOIN memberships m ON m.project_id = p.id
         JOIN users u ON u.id = ?1 AND u.status = 'active'
         WHERE m.user_id = ?1
            OR m.group_id IN (SELECT group_id FROM group_members WHERE user_id = ?1)
         ORDER BY p.name COLLATE NOCASE, p.id",
    )?;
    let rows = stmt.query_map([&actor.user_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    let mut projects: Vec<ProjectView> = Vec::new();
    for row in rows {
        let (id, name, policy_rev, role) = row?;
        let Some(role) = Role::parse(&role) else {
            continue;
        };
        match projects.last_mut() {
            Some(last) if last.id == id => last.role = last.role.max(role),
            _ => projects.push(ProjectView {
                id,
                name,
                policy_rev,
                role,
            }),
        }
    }
    Ok(projects)
}

pub fn get_project(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
) -> rusqlite::Result<Result<ProjectView, AuthError>> {
    let role = match policy::authorize(conn, actor, project_id, Action::ViewProject)? {
        Decision::Allow { role } => role,
        decision => return Ok(Err(decision_error(decision))),
    };
    let (name, policy_rev) = conn.query_row(
        "SELECT name, policy_rev FROM projects WHERE id = ?1",
        [project_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )?;
    Ok(Ok(ProjectView {
        id: project_id.to_owned(),
        name,
        policy_rev,
        role,
    }))
}

/// Direct user members. Group memberships are managed outside the Web UI
/// in L02 and listed later.
pub fn list_members(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
) -> rusqlite::Result<Result<Vec<MemberView>, AuthError>> {
    match policy::authorize(conn, actor, project_id, Action::ViewMembers)? {
        Decision::Allow { .. } => {}
        decision => return Ok(Err(decision_error(decision))),
    }
    let mut stmt = conn.prepare(
        "SELECT u.id, u.login, u.display_name, m.role, u.status
         FROM memberships m JOIN users u ON u.id = m.user_id
         WHERE m.project_id = ?1
         ORDER BY u.login",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut members = Vec::new();
    for row in rows {
        let (user_id, login, display_name, role, status) = row?;
        if let Some(role) = Role::parse(&role) {
            members.push(MemberView {
                user_id,
                login,
                display_name,
                role,
                status,
            });
        }
    }
    Ok(Ok(members))
}

fn direct_role(
    tx: &Transaction<'_>,
    project_id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<Role>> {
    let role: Option<String> = tx
        .query_row(
            "SELECT role FROM memberships WHERE project_id = ?1 AND user_id = ?2",
            params![project_id, user_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(role.as_deref().and_then(Role::parse))
}

/// Admin memberships left if `user_id`'s direct membership were removed or
/// demoted: other direct admins plus admin groups with an active member.
fn other_admins(tx: &Transaction<'_>, project_id: &str, user_id: &str) -> rusqlite::Result<i64> {
    tx.query_row(
        "SELECT
           (SELECT count(*) FROM memberships m JOIN users u ON u.id = m.user_id
             WHERE m.project_id = ?1 AND m.role = 'project_admin' AND m.user_id <> ?2 AND u.status = 'active')
         + (SELECT count(*) FROM memberships m
             WHERE m.project_id = ?1 AND m.role = 'project_admin' AND m.group_id IS NOT NULL
               AND EXISTS (SELECT 1 FROM group_members gm JOIN users u ON u.id = gm.user_id
                           WHERE gm.group_id = m.group_id AND u.status = 'active' AND u.id <> ?2))",
        params![project_id, user_id],
        |row| row.get(0),
    )
}

/// Adds an active account as a direct member. Only project admins, never
/// for themselves.
pub fn add_member(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    login: &str,
    role: Role,
    request_id: Option<&str>,
) -> DbResult<MemberView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "member.add",
        project_id: Some(project_id),
        ..Event::default()
    };
    // Admin check first, so non-admins learn nothing about accounts.
    if let Err(error) = authorize_write(tx, actor, project_id, Action::ViewMembers, &event)? {
        return Ok(Err(error));
    }
    let target: Option<(String, String, String, String)> = match accounts::normalize_login(login) {
        Ok(login) => tx
            .query_row(
                "SELECT id, login, display_name, status FROM users WHERE login = ?1 AND status = 'active'",
                [&login],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?,
        Err(_) => None,
    };
    let Some((user_id, login, display_name, status)) = target else {
        audit::record(
            tx,
            &Event {
                reason: Some("unknown_user"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Invalid("unknown_user")));
    };
    let event = Event {
        object_id: Some(&user_id),
        ..event
    };
    if let Err(error) = authorize_write(
        tx,
        actor,
        project_id,
        Action::ManageMember {
            target_user_id: &user_id,
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    if direct_role(tx, project_id, &user_id)?.is_some() {
        audit::record(
            tx,
            &Event {
                reason: Some("already_member"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Conflict("already_member")));
    }
    let rev = bump_policy(tx, project_id)?;
    tx.execute(
        &format!("INSERT INTO memberships (id, project_id, user_id, role, policy_rev, created_at) VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"),
        params![new_id(), project_id, user_id, role.as_str(), rev],
    )?;
    audit::record(
        tx,
        &Event {
            reason: Some(role.as_str()),
            ..event
        },
        Outcome::Ok,
    )?;
    Ok(Ok(MemberView {
        user_id,
        login,
        display_name,
        role,
        status,
    }))
}

/// Changes the role of a direct member. A project keeps at least one admin.
pub fn set_member_role(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    user_id: &str,
    role: Role,
    request_id: Option<&str>,
) -> DbResult<Role> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "member.role",
        project_id: Some(project_id),
        object_id: Some(user_id),
        ..Event::default()
    };
    if let Err(error) = authorize_write(
        tx,
        actor,
        project_id,
        Action::ManageMember {
            target_user_id: user_id,
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let Some(current) = direct_role(tx, project_id, user_id)? else {
        return Ok(Err(AuthError::NotFound));
    };
    if current == role {
        return Ok(Ok(role));
    }
    if current == Role::ProjectAdmin && other_admins(tx, project_id, user_id)? == 0 {
        audit::record(
            tx,
            &Event {
                reason: Some("last_admin"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Conflict("last_admin")));
    }
    let rev = bump_policy(tx, project_id)?;
    tx.execute(
        "UPDATE memberships SET role = ?3, policy_rev = ?4 WHERE project_id = ?1 AND user_id = ?2",
        params![project_id, user_id, role.as_str(), rev],
    )?;
    audit::record(
        tx,
        &Event {
            reason: Some(role.as_str()),
            ..event
        },
        Outcome::Ok,
    )?;
    Ok(Ok(role))
}

/// Removes a direct member. The next request of that user no longer sees
/// the project.
pub fn remove_member(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    user_id: &str,
    request_id: Option<&str>,
) -> DbResult<()> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "member.remove",
        project_id: Some(project_id),
        object_id: Some(user_id),
        ..Event::default()
    };
    if let Err(error) = authorize_write(
        tx,
        actor,
        project_id,
        Action::ManageMember {
            target_user_id: user_id,
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let Some(current) = direct_role(tx, project_id, user_id)? else {
        return Ok(Err(AuthError::NotFound));
    };
    if current == Role::ProjectAdmin && other_admins(tx, project_id, user_id)? == 0 {
        audit::record(
            tx,
            &Event {
                reason: Some("last_admin"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Conflict("last_admin")));
    }
    bump_policy(tx, project_id)?;
    tx.execute(
        "DELETE FROM memberships WHERE project_id = ?1 AND user_id = ?2",
        params![project_id, user_id],
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(()))
}
