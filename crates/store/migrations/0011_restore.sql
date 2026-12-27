-- 0011 · Which library this is, and what a restored one waits for (L14,
-- ADR 0016). Never edit a migration that has shipped: add a new numbered
-- file instead.

-- `id` names the library for good. `lineage` changes at every restore: a
-- backup or an access file made before a restore says nothing about the
-- library that came out of it.
CREATE TABLE library (
    one     INTEGER PRIMARY KEY CHECK (one = 1),
    id      TEXT NOT NULL,
    lineage TEXT NOT NULL
) STRICT;
INSERT INTO library (one, id, lineage) VALUES (1, lower(hex(randomblob(16))), '');
UPDATE library SET lineage = id;

-- One row per restore. `access_source` is where the rights taken away since
-- the backup came from: the old library itself, an access file, or nowhere.
CREATE TABLE restores (
    id            TEXT PRIMARY KEY,
    backup_id     TEXT NOT NULL,
    cut_at        TEXT NOT NULL,
    restored_at   TEXT NOT NULL,
    access_source TEXT NOT NULL CHECK (access_source IN ('library', 'access_file', 'none')),
    access_as_of  TEXT,
    CHECK ((access_source = 'none') = (access_as_of IS NULL))
) STRICT;

-- Rights a restore set aside until a person confirms them. While they are
-- here the account is disabled without a password and the membership does
-- not exist, so nothing that decides access can use them. `password_known`
-- is 0 when nobody can say whether the password was changed since the
-- backup.
CREATE TABLE held_accounts (
    user_id        TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    password_hash  TEXT,
    password_known INTEGER NOT NULL CHECK (password_known IN (0, 1))
) STRICT;
CREATE TABLE held_memberships (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    user_id    TEXT REFERENCES users(id) ON DELETE CASCADE,
    group_id   TEXT REFERENCES groups(id) ON DELETE CASCADE,
    role       TEXT NOT NULL CHECK (role IN ('project_admin', 'editor', 'reader')),
    created_at TEXT NOT NULL,
    CHECK ((user_id IS NULL) <> (group_id IS NULL))
) STRICT;
