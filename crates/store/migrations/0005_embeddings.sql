-- 0005 · Embedding models and document vectors (L07).
-- Never edit a migration that has shipped: add a new numbered file instead.

-- The 0001 placeholder had no project and nothing ever wrote to it.
DROP TABLE vectors;

-- Models the Hub operator imported. Files live under the data root
-- (`models/<id>/`); `manifest` is the verified manifest with the SHA-256 of
-- every file, checked again at each load. `fingerprint` covers what changes
-- a vector for the same text: model and tokenizer files, prefixes, pooling,
-- normalisation, dimensions and token limit. At most one model is active:
-- searches and embedding jobs only use the active one, so two models'
-- vectors never meet in one ranking.
CREATE TABLE embedding_models (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    fingerprint  TEXT NOT NULL UNIQUE,
    dimensions   INTEGER NOT NULL CHECK (dimensions > 0),
    manifest     TEXT NOT NULL CHECK (json_valid(manifest)),
    runtime      TEXT NOT NULL CHECK (json_valid(runtime)),
    state        TEXT NOT NULL CHECK (state IN ('verified', 'active', 'retired')),
    imported_by  TEXT,
    imported_at  TEXT NOT NULL,
    published_by TEXT,
    published_at TEXT,
    retired_at   TEXT
) STRICT;
CREATE UNIQUE INDEX embedding_models_one_active ON embedding_models(state)
    WHERE state = 'active';

-- Document vectors, reused by key: the project, the model, and the SHA-256
-- of the exact embedding input (pipeline identity and normalised text, see
-- `rag-models`). Vectors carry no revision, path or ACL: those stay with the
-- chunks and are decided at every request, so a permission or revision
-- change never needs a new vector. Little-endian f32, unit length.
CREATE TABLE embeddings (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    model_id   TEXT NOT NULL REFERENCES embedding_models(id),
    input_key  TEXT NOT NULL,
    dims       INTEGER NOT NULL CHECK (dims > 0),
    vector     BLOB NOT NULL,
    tokens     INTEGER NOT NULL CHECK (tokens >= 0),
    truncated  INTEGER NOT NULL CHECK (truncated IN (0, 1)),
    created_at TEXT NOT NULL,
    PRIMARY KEY (project_id, model_id, input_key),
    CHECK (length(vector) = dims * 4)
) STRICT;

-- Which vector a chunk uses under a model: the reuse key of its exact
-- embedding input (L07-T02). Several chunks, even of different documents,
-- share one vector when their input is the same. A chunk without a row
-- has no vector yet for that model (searched by keywords only).
CREATE TABLE chunk_embeddings (
    chunk_pk   INTEGER NOT NULL REFERENCES chunks(pk) ON DELETE CASCADE,
    model_id   TEXT NOT NULL REFERENCES embedding_models(id),
    project_id TEXT NOT NULL,
    input_key  TEXT NOT NULL,
    PRIMARY KEY (chunk_pk, model_id),
    FOREIGN KEY (project_id, model_id, input_key)
        REFERENCES embeddings(project_id, model_id, input_key) ON DELETE CASCADE
) STRICT;
CREATE INDEX chunk_embeddings_by_key ON chunk_embeddings(project_id, model_id, input_key);