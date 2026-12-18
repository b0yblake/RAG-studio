-- 0001 · Core schema (PLAN 3.4).
-- Never edit a migration that has shipped: add a new numbered file instead.
-- The runner stores a SHA-256 of this text and refuses a mismatch.
-- Times are UTC ISO-8601 text. IDs are UUID text issued by the Hub.

CREATE TABLE projects (
    id                 TEXT PRIMARY KEY,
    name               TEXT NOT NULL,
    policy_rev         INTEGER NOT NULL DEFAULT 1 CHECK (policy_rev >= 1),
    active_snapshot_id TEXT REFERENCES snapshots(id),
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
) STRICT;

-- Identity and access ------------------------------------------------------

CREATE TABLE users (
    id           TEXT PRIMARY KEY,
    login        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name TEXT NOT NULL,
    status       TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    hub_operator INTEGER NOT NULL DEFAULT 0 CHECK (hub_operator IN (0, 1)),
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
) STRICT;

CREATE TABLE groups (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at TEXT NOT NULL
) STRICT;

CREATE TABLE group_members (
    group_id   TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY (group_id, user_id)
) STRICT;

CREATE TABLE memberships (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    user_id    TEXT REFERENCES users(id) ON DELETE CASCADE,
    group_id   TEXT REFERENCES groups(id) ON DELETE CASCADE,
    role       TEXT NOT NULL CHECK (role IN ('project_admin', 'editor', 'reader')),
    policy_rev INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    CHECK ((user_id IS NULL) <> (group_id IS NULL))
) STRICT;
CREATE UNIQUE INDEX memberships_by_user ON memberships(project_id, user_id) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX memberships_by_group ON memberships(project_id, group_id) WHERE group_id IS NOT NULL;

CREATE TABLE grants (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    document_id TEXT REFERENCES documents(id) ON DELETE CASCADE,
    user_id     TEXT REFERENCES users(id) ON DELETE CASCADE,
    group_id    TEXT REFERENCES groups(id) ON DELETE CASCADE,
    permission  TEXT NOT NULL CHECK (permission IN ('read', 'write')),
    policy_rev  INTEGER NOT NULL,
    created_at  TEXT NOT NULL,
    revoked_at  TEXT,
    CHECK ((user_id IS NULL) <> (group_id IS NULL))
) STRICT;
CREATE INDEX grants_by_project ON grants(project_id, document_id);

-- Only a verifier (hash) of each secret is stored, never the secret itself.
CREATE TABLE sessions (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash BLOB NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    revoked_at TEXT
) STRICT;

CREATE TABLE bindings (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id   TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    device_label TEXT NOT NULL,
    channel      TEXT NOT NULL CHECK (channel IN ('internal', 'claude_cloud', 'chatgpt')),
    scope        TEXT NOT NULL DEFAULT 'read' CHECK (scope = 'read'),
    status       TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'active', 'revoked')),
    created_at   TEXT NOT NULL,
    expires_at   TEXT,
    revoked_at   TEXT
) STRICT;

CREATE TABLE tokens (
    id         TEXT PRIMARY KEY,
    binding_id TEXT NOT NULL REFERENCES bindings(id) ON DELETE CASCADE,
    token_hash BLOB NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    revoked_at TEXT
) STRICT;

-- Documents and versions ---------------------------------------------------

CREATE TABLE blobs (
    hash       TEXT PRIMARY KEY CHECK (length(hash) = 64),
    size       INTEGER NOT NULL CHECK (size >= 0),
    content    BLOB NOT NULL,
    created_at TEXT NOT NULL,
    CHECK (length(content) = size)
) STRICT;
CREATE TRIGGER blobs_immutable BEFORE UPDATE ON blobs
BEGIN
    SELECT RAISE(ABORT, 'blob_immutable');
END;

CREATE TABLE documents (
    id               TEXT PRIMARY KEY,
    project_id       TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path             TEXT NOT NULL,
    classification   TEXT NOT NULL DEFAULT 'internal_only' CHECK (classification IN ('internal_only', 'cloud_allowed')),
    allowed_channels TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(allowed_channels) AND json_type(allowed_channels) = 'array'),
    head_revision_id TEXT REFERENCES revisions(id),
    etag             TEXT NOT NULL,
    state            TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'withdrawn')),
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    UNIQUE (project_id, path)
) STRICT;

CREATE TABLE revisions (
    id                 TEXT PRIMARY KEY,
    document_id        TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    parent_revision_id TEXT REFERENCES revisions(id),
    author_id          TEXT NOT NULL REFERENCES users(id),
    blob_hash          TEXT NOT NULL REFERENCES blobs(hash),
    state              TEXT NOT NULL CHECK (state IN ('published', 'superseded', 'withdrawn')),
    source             TEXT NOT NULL DEFAULT 'web',
    created_at         TEXT NOT NULL,
    published_at       TEXT
) STRICT;
CREATE INDEX revisions_by_document ON revisions(document_id);
-- A revision's content never changes once written; only its state moves.
CREATE TRIGGER revisions_immutable
BEFORE UPDATE OF id, document_id, parent_revision_id, author_id, blob_hash, source, created_at ON revisions
BEGIN
    SELECT RAISE(ABORT, 'revision_immutable');
END;

CREATE TABLE drafts (
    id               TEXT PRIMARY KEY,
    document_id      TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    base_revision_id TEXT REFERENCES revisions(id),
    author_id        TEXT NOT NULL REFERENCES users(id),
    blob_hash        TEXT NOT NULL REFERENCES blobs(hash),
    etag             TEXT NOT NULL,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
) STRICT;
CREATE INDEX drafts_by_document ON drafts(document_id);

-- Publishing pipeline ------------------------------------------------------

CREATE TABLE snapshots (
    id                 TEXT PRIMARY KEY,
    project_id         TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    parent_snapshot_id TEXT REFERENCES snapshots(id),
    state              TEXT NOT NULL CHECK (state IN ('building', 'active', 'retired', 'failed')),
    created_at         TEXT NOT NULL,
    activated_at       TEXT
) STRICT;
CREATE INDEX snapshots_by_project ON snapshots(project_id, state);

-- The idempotency key itself is never stored, only its hash.
CREATE TABLE jobs (
    id                   TEXT PRIMARY KEY,
    project_id           TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind                 TEXT NOT NULL,
    actor_id             TEXT NOT NULL,
    idempotency_key_hash TEXT NOT NULL,
    payload_hash         TEXT NOT NULL,
    state                TEXT NOT NULL CHECK (state IN ('queued', 'indexing', 'validating', 'published', 'conflict', 'failed', 'cancelled')),
    attempt              INTEGER NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    error_code           TEXT,
    result_revision_id   TEXT REFERENCES revisions(id),
    result_snapshot_id   TEXT REFERENCES snapshots(id),
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    UNIQUE (project_id, actor_id, idempotency_key_hash)
) STRICT;
CREATE INDEX jobs_by_state ON jobs(project_id, state);

CREATE TABLE outbox (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id       TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    project_id   TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    event_type   TEXT NOT NULL,
    payload      TEXT NOT NULL CHECK (json_valid(payload)),
    created_at   TEXT NOT NULL,
    delivered_at TEXT
) STRICT;

-- Retrieval ----------------------------------------------------------------

CREATE TABLE chunks (
    pk          INTEGER PRIMARY KEY,
    id          TEXT NOT NULL UNIQUE,
    snapshot_id TEXT NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision_id TEXT NOT NULL REFERENCES revisions(id),
    ordinal     INTEGER NOT NULL CHECK (ordinal >= 0),
    line_start  INTEGER NOT NULL CHECK (line_start >= 1),
    line_end    INTEGER NOT NULL CHECK (line_end >= line_start),
    heading     TEXT NOT NULL DEFAULT '',
    text        TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    created_at  TEXT NOT NULL
) STRICT;
CREATE INDEX chunks_by_snapshot ON chunks(snapshot_id, document_id);
CREATE INDEX chunks_by_fingerprint ON chunks(fingerprint);

-- External-content FTS5 index over chunks. Tokenizer choice is revisited
-- in L03 through a new migration if K02 needs it.
CREATE VIRTUAL TABLE chunks_fts USING fts5(
    heading,
    text,
    content = 'chunks',
    content_rowid = 'pk',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER chunks_fts_insert AFTER INSERT ON chunks BEGIN
    INSERT INTO chunks_fts(rowid, heading, text) VALUES (new.pk, new.heading, new.text);
END;
CREATE TRIGGER chunks_fts_delete AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, heading, text) VALUES ('delete', old.pk, old.heading, old.text);
END;
CREATE TRIGGER chunks_fts_update AFTER UPDATE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, heading, text) VALUES ('delete', old.pk, old.heading, old.text);
    INSERT INTO chunks_fts(rowid, heading, text) VALUES (new.pk, new.heading, new.text);
END;

-- Vectors are keyed by model configuration and input hash so they can be
-- reused across snapshots and sessions without re-embedding.
CREATE TABLE vectors (
    model_id   TEXT NOT NULL,
    input_hash TEXT NOT NULL,
    dims       INTEGER NOT NULL CHECK (dims > 0),
    vector     BLOB NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (model_id, input_hash),
    CHECK (length(vector) = dims * 4)
) STRICT;

-- Audit --------------------------------------------------------------------
-- Metadata only: no prompt, secret, source text or vector.
CREATE TABLE audit (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    at_utc      TEXT NOT NULL,
    request_id  TEXT,
    actor_kind  TEXT NOT NULL CHECK (actor_kind IN ('user', 'device', 'system', 'anonymous')),
    actor_id    TEXT,
    device_id   TEXT,
    action      TEXT NOT NULL,
    project_id  TEXT,
    object_id   TEXT,
    revision_id TEXT,
    result      TEXT NOT NULL CHECK (result IN ('ok', 'denied', 'error'))
) STRICT;
CREATE INDEX audit_by_time ON audit(at_utc);
CREATE TRIGGER audit_append_only BEFORE UPDATE ON audit
BEGIN
    SELECT RAISE(ABORT, 'audit_append_only');
END;
