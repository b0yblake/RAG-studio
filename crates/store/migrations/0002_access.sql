-- 0002 · Accounts, sessions and access control (L02, ADR 0002).
-- Never edit a migration that has shipped: add a new numbered file instead.

-- Local accounts: Argon2id PHC string, never the password. Failed attempts
-- and the lock-out deadline survive a restart.
ALTER TABLE users ADD COLUMN password_hash TEXT;
ALTER TABLE users ADD COLUMN failed_logins INTEGER NOT NULL DEFAULT 0 CHECK (failed_logins >= 0);
ALTER TABLE users ADD COLUMN locked_until TEXT;

-- Web sessions: only SHA-256 verifiers of the session and CSRF secrets.
ALTER TABLE sessions ADD COLUMN csrf_hash BLOB;
ALTER TABLE sessions ADD COLUMN last_seen_at TEXT;
CREATE INDEX sessions_by_user ON sessions(user_id);

-- A restricted document is visible only to project admins and explicit
-- grantees (users or groups), on every channel.
ALTER TABLE documents ADD COLUMN restricted INTEGER NOT NULL DEFAULT 0 CHECK (restricted IN (0, 1));

-- Stable reason code for denied or failed actions; never a secret or query.
ALTER TABLE audit ADD COLUMN reason TEXT;

-- Lookups made on every authorisation.
CREATE INDEX memberships_by_user_id ON memberships(user_id);
CREATE INDEX group_members_by_user ON group_members(user_id);
CREATE INDEX grants_by_document ON grants(document_id, revoked_at);
