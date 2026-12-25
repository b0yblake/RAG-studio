-- 0006 · Rerankers (L07-T04, ADR 0010).
-- Never edit a migration that has shipped: add a new numbered file instead.

-- Rerankers the Hub operator imported: cross-encoders that read a question
-- with one passage and score how well the passage answers it. Same rules as
-- `embedding_models` (0005): files under the data root (`models/<id>/`),
-- the verified manifest kept here and checked at each load, at most one
-- active. A reranker stores nothing about documents, so publishing or
-- retiring one never changes a vector. `fingerprint` covers what changes a
-- score or its meaning: files, token limit and the two thresholds.
CREATE TABLE rerankers (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    fingerprint  TEXT NOT NULL UNIQUE,
    manifest     TEXT NOT NULL CHECK (json_valid(manifest)),
    runtime      TEXT NOT NULL CHECK (json_valid(runtime)),
    state        TEXT NOT NULL CHECK (state IN ('verified', 'active', 'retired')),
    imported_by  TEXT,
    imported_at  TEXT NOT NULL,
    published_by TEXT,
    published_at TEXT,
    retired_at   TEXT
) STRICT;
CREATE UNIQUE INDEX rerankers_one_active ON rerankers(state)
    WHERE state = 'active';
