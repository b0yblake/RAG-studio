-- 0003 · Documents, drafts, publishing, the keyword index and approved rule
-- relations (L03). Never edit a migration that has shipped: add a new
-- numbered file instead.

-- Documents -----------------------------------------------------------------

-- What a document holds and who created it. Paths are logical names
-- inside a project (e.g. business/payment.md), never server file paths.
ALTER TABLE documents ADD COLUMN media_type TEXT NOT NULL DEFAULT 'text/markdown'
    CHECK (media_type IN ('text/markdown', 'text/plain'));
ALTER TABLE documents ADD COLUMN created_by TEXT REFERENCES users(id);
ALTER TABLE documents ADD COLUMN withdrawn_at TEXT;
ALTER TABLE documents ADD COLUMN withdrawn_reason TEXT;

-- Windows clients map folders case-insensitively: one path per project
-- whatever its ASCII case.
CREATE UNIQUE INDEX documents_path_nocase ON documents(project_id, path COLLATE NOCASE);

-- A draft stays open until it is published or discarded. While a publish
-- job holds it, it is `publishing` and cannot be saved.
ALTER TABLE drafts ADD COLUMN state TEXT NOT NULL DEFAULT 'open'
    CHECK (state IN ('open', 'publishing', 'published', 'discarded'));
CREATE INDEX drafts_by_author ON drafts(author_id, state);

-- Publishing ----------------------------------------------------------------

-- What a job publishes, captured when it is accepted: later edits to the
-- draft cannot change it. `head_etag` is the document ETag the request was
-- made against; the job only activates if it is still current.
ALTER TABLE jobs ADD COLUMN document_id TEXT REFERENCES documents(id) ON DELETE CASCADE;
ALTER TABLE jobs ADD COLUMN draft_id TEXT REFERENCES drafts(id);
ALTER TABLE jobs ADD COLUMN blob_hash TEXT REFERENCES blobs(hash);
ALTER TABLE jobs ADD COLUMN base_revision_id TEXT REFERENCES revisions(id);
ALTER TABLE jobs ADD COLUMN source_revision_id TEXT REFERENCES revisions(id);
ALTER TABLE jobs ADD COLUMN head_etag TEXT;
ALTER TABLE jobs ADD COLUMN chunk_set_id TEXT REFERENCES chunk_sets(id);
CREATE INDEX jobs_by_document ON jobs(document_id, state);

-- `projects.active_snapshot_id` (0001) is the snapshot readers search. It
-- only ever moves to a complete snapshot, inside the transaction that
-- builds it.

-- Keyword index ---------------------------------------------------------------

-- Chunks are derived from (content, logical path, chunker version) and
-- reused by every snapshot and revision that has the same input, so a new
-- snapshot never re-indexes unchanged documents.
DROP TRIGGER chunks_fts_insert;
DROP TRIGGER chunks_fts_delete;
DROP TRIGGER chunks_fts_update;
DROP TABLE chunks_fts;
DROP TABLE chunks;

CREATE TABLE chunk_sets (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    blob_hash   TEXT NOT NULL REFERENCES blobs(hash),
    path        TEXT NOT NULL,
    chunker     TEXT NOT NULL,
    chunk_count INTEGER NOT NULL CHECK (chunk_count >= 0),
    created_at  TEXT NOT NULL,
    UNIQUE (project_id, blob_hash, path, chunker)
) STRICT;

-- `source_text` is verbatim (quoted as is); `index_text` adds the path and
-- the section headings for search and later embedding. Lines count from 1;
-- byte ranges are half-open, over the LF form and over the original bytes.
CREATE TABLE chunks (
    pk           INTEGER PRIMARY KEY,
    id           TEXT NOT NULL UNIQUE,
    chunk_set_id TEXT NOT NULL REFERENCES chunk_sets(id) ON DELETE CASCADE,
    ordinal      INTEGER NOT NULL CHECK (ordinal >= 0),
    line_start   INTEGER NOT NULL CHECK (line_start >= 1),
    line_end     INTEGER NOT NULL CHECK (line_end >= line_start),
    byte_start   INTEGER NOT NULL CHECK (byte_start >= 0),
    byte_end     INTEGER NOT NULL CHECK (byte_end > byte_start),
    orig_start   INTEGER NOT NULL CHECK (orig_start >= 0),
    orig_end     INTEGER NOT NULL CHECK (orig_end > orig_start),
    heading      TEXT NOT NULL DEFAULT '',
    section_path TEXT NOT NULL DEFAULT '',
    source_text  TEXT NOT NULL,
    index_text   TEXT NOT NULL,
    source_hash  TEXT NOT NULL,
    input_hash   TEXT NOT NULL,
    len_heading  INTEGER NOT NULL CHECK (len_heading >= 0),
    len_body     INTEGER NOT NULL CHECK (len_body >= 0),
    len_codes    INTEGER NOT NULL CHECK (len_codes >= 0),
    UNIQUE (chunk_set_id, ordinal)
) STRICT;
CREATE INDEX chunks_by_input ON chunks(input_hash);

-- Search keys, written by the indexer with rowid = chunks.pk: folded words
-- of the headings and path, folded words of the text (no accents, đ → d)
-- and literal technical codes (exact spelling, hex-encoded as one token).
CREATE VIRTUAL TABLE chunks_fts USING fts5(
    heading,
    body,
    codes,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER chunks_fts_delete AFTER DELETE ON chunks BEGIN
    DELETE FROM chunks_fts WHERE rowid = old.pk;
END;

-- Which revision (and chunk set) of each document a snapshot serves.
CREATE TABLE snapshot_entries (
    snapshot_id  TEXT NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
    document_id  TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision_id  TEXT NOT NULL REFERENCES revisions(id),
    chunk_set_id TEXT NOT NULL REFERENCES chunk_sets(id),
    PRIMARY KEY (snapshot_id, document_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX snapshot_entries_by_set ON snapshot_entries(chunk_set_id);

-- Approved rule relations (K03) -------------------------------------------------

-- A document that states rule `rule_id` for `scope`, valid on
-- [effective_from, effective_to) in UTC. `supersedes_id` names the rule
-- version it replaces; `rule_requires` the exception documents that must be
-- shown with it. Only an admin declares them: nothing is extracted from the
-- text. `migrated` marks unresolved data brought in from elsewhere.
CREATE TABLE rule_versions (
    id             TEXT PRIMARY KEY,
    project_id     TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    rule_id        TEXT NOT NULL,
    scope          TEXT NOT NULL,
    document_id    TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    effective_from TEXT NOT NULL,
    effective_to   TEXT,
    supersedes_id  TEXT REFERENCES rule_versions(id),
    origin         TEXT NOT NULL DEFAULT 'approved' CHECK (origin IN ('approved', 'migrated')),
    approved_by    TEXT NOT NULL REFERENCES users(id),
    approved_at    TEXT NOT NULL,
    CHECK (effective_to IS NULL OR effective_to > effective_from),
    UNIQUE (document_id, rule_id, scope)
) STRICT;
CREATE INDEX rule_versions_by_key ON rule_versions(project_id, rule_id, scope);
CREATE INDEX rule_versions_by_supersedes ON rule_versions(supersedes_id);

CREATE TABLE rule_requires (
    rule_version_id      TEXT NOT NULL REFERENCES rule_versions(id) ON DELETE CASCADE,
    required_document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    PRIMARY KEY (rule_version_id, required_document_id)
) STRICT, WITHOUT ROWID;
