-- 0004 · Device pairing and read-only AI credentials (L05, ADR 0007).
-- Never edit a migration that has shipped: add a new numbered file instead.
-- Times written by this step are UTC `YYYY-MM-DDTHH:MM:SSZ`, taken from the
-- Hub clock of the request, so expiry comparisons are plain text ones.

-- Cloud channels a project admin opened for the project. A document reaches
-- a cloud channel only when the project and the document both list it
-- (ADR 0001 item 4). Default: none.
ALTER TABLE projects ADD COLUMN cloud_channels TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(cloud_channels) AND json_type(cloud_channels) = 'array');

-- One-time pairing codes issued from the Connections screen. Only SHA-256
-- verifiers of the code and of the device's claim secret are kept.
-- issued -> claimed (device entered the code) -> confirmed (the person
-- confirmed the device on the Web) -> completed (the device took its
-- credential). cancelled and expired are final.
CREATE TABLE pairings (
    id             TEXT PRIMARY KEY,
    user_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id     TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    channel        TEXT NOT NULL CHECK (channel IN ('internal', 'claude_cloud')),
    device_label   TEXT NOT NULL,
    code_hash      BLOB NOT NULL UNIQUE,
    state          TEXT NOT NULL DEFAULT 'issued'
                   CHECK (state IN ('issued', 'claimed', 'confirmed', 'completed', 'cancelled', 'expired')),
    claim_hash     BLOB,
    device_name    TEXT,
    claim_peer     TEXT,
    failed_redeems INTEGER NOT NULL DEFAULT 0 CHECK (failed_redeems >= 0),
    binding_id     TEXT REFERENCES bindings(id),
    created_at     TEXT NOT NULL,
    expires_at     TEXT NOT NULL,
    claimed_at     TEXT,
    confirmed_at   TEXT,
    closed_at      TEXT,
    -- A code not yet claimed has no claim secret; a claimed one always has
    -- one. Cancelled and expired pairings may or may not have been claimed.
    CHECK (state <> 'issued' OR claim_hash IS NULL),
    CHECK (state NOT IN ('claimed', 'confirmed', 'completed') OR claim_hash IS NOT NULL)
) STRICT;
CREATE INDEX pairings_by_user ON pairings(user_id, created_at);

-- A binding is one person, one device, one project, one channel.
ALTER TABLE bindings ADD COLUMN device_name TEXT;
ALTER TABLE bindings ADD COLUMN last_used_at TEXT;
ALTER TABLE bindings ADD COLUMN revoke_reason TEXT;
CREATE INDEX bindings_by_user ON bindings(user_id, status);
CREATE INDEX bindings_by_project ON bindings(project_id, status);

-- Access tokens are short-lived. Refresh tokens rotate on every use; a used
-- refresh token presented again revokes its binding (reuse detection).
ALTER TABLE tokens ADD COLUMN kind TEXT NOT NULL DEFAULT 'access'
    CHECK (kind IN ('access', 'refresh'));
ALTER TABLE tokens ADD COLUMN used_at TEXT;
CREATE INDEX tokens_by_binding ON tokens(binding_id, kind);
