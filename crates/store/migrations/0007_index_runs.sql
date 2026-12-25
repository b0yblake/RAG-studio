-- 0007 · What every indexing run did, and lookups for the clean-up (L08).
-- Never edit a migration that has shipped: add a new numbered file instead.

-- One row per run: a publish, rollback or withdrawal of one document, a
-- requested sync of the whole project (these four share their id with the
-- job), or a change of the embedding model (`model`, no job). Counts only:
-- no text, no query. A chunk is `new` when its indexed input (path, section
-- path, text) was in no earlier chunk set of the project, else `reused`;
-- `removed` chunks were served before the run and are not after it. Vector
-- counts grow while the embedding worker fills in what is missing.
CREATE TABLE index_runs (
    seq             INTEGER PRIMARY KEY AUTOINCREMENT,
    id              TEXT NOT NULL UNIQUE,
    project_id      TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL CHECK (kind IN ('publish', 'rollback', 'withdraw', 'sync', 'model')),
    job_id          TEXT REFERENCES jobs(id) ON DELETE CASCADE,
    document_id     TEXT REFERENCES documents(id) ON DELETE CASCADE,
    -- The chunks a publish or rollback serves. Not a foreign key: the
    -- clean-up may delete the set, the counts stay.
    chunk_set_id    TEXT,
    model_id        TEXT REFERENCES embedding_models(id),
    chunks_total    INTEGER NOT NULL DEFAULT 0 CHECK (chunks_total >= 0),
    chunks_new      INTEGER NOT NULL DEFAULT 0 CHECK (chunks_new >= 0),
    chunks_reused   INTEGER NOT NULL DEFAULT 0 CHECK (chunks_reused >= 0),
    chunks_removed  INTEGER NOT NULL DEFAULT 0 CHECK (chunks_removed >= 0),
    vectors_created INTEGER NOT NULL DEFAULT 0 CHECK (vectors_created >= 0),
    vectors_reused  INTEGER NOT NULL DEFAULT 0 CHECK (vectors_reused >= 0),
    vector_failures INTEGER NOT NULL DEFAULT 0 CHECK (vector_failures >= 0),
    vector_error    TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    CHECK ((kind = 'model') = (job_id IS NULL))
) STRICT;
CREATE INDEX index_runs_by_project ON index_runs(project_id, seq);
CREATE INDEX index_runs_by_set ON index_runs(chunk_set_id);

-- The clean-up asks which snapshot replaced one, and which jobs still name
-- a chunk set.
CREATE INDEX snapshots_by_parent ON snapshots(parent_snapshot_id);
CREATE INDEX jobs_by_chunk_set ON jobs(chunk_set_id);
