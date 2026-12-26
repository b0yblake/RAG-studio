-- 0010 · Profiles of documents, and drafts made from an earlier revision
-- (L12, ADR 0014). Never edit a migration that has shipped: add a new
-- numbered file instead.

-- What a document is, when a person said so (by starting it from a template,
-- or through an approved profile). A document with a kind is published only
-- with an approved profile; one without a kind works as before.
ALTER TABLE documents ADD COLUMN kind TEXT
    CHECK (kind IS NULL OR kind IN ('business', 'api', 'adr', 'bug', 'uat'));

-- The profile of a document: who answers for it, where it comes from and
-- when it is in effect. A writer proposes one, a project admin approves it.
-- Rows are kept: a new proposal or approval closes the one before. The rule
-- version that search uses (`rule_versions`) is written on approval only.
-- `code` is the rule id of that version. Times are UTC, [from, to).
CREATE TABLE profiles (
    id             TEXT PRIMARY KEY,
    document_id    TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    kind           TEXT NOT NULL CHECK (kind IN ('business', 'api', 'adr', 'bug', 'uat')),
    code           TEXT NOT NULL,
    scope          TEXT NOT NULL,
    owner_id       TEXT NOT NULL REFERENCES users(id),
    source         TEXT NOT NULL,
    tests          TEXT NOT NULL,
    effective_from TEXT NOT NULL,
    effective_to   TEXT,
    state          TEXT NOT NULL CHECK (state IN ('proposed', 'approved', 'replaced', 'rejected', 'cancelled')),
    proposed_by    TEXT NOT NULL REFERENCES users(id),
    proposed_at    TEXT NOT NULL,
    decided_by     TEXT REFERENCES users(id),
    decided_at     TEXT,
    reason         TEXT,
    CHECK (effective_to IS NULL OR effective_to > effective_from),
    CHECK ((state = 'proposed') = (decided_by IS NULL)),
    CHECK ((decided_by IS NULL) = (decided_at IS NULL)),
    CHECK (state <> 'rejected' OR reason IS NOT NULL)
) STRICT;
CREATE INDEX profiles_by_document ON profiles(document_id, proposed_at);
CREATE UNIQUE INDEX profiles_one_proposed ON profiles(document_id) WHERE state = 'proposed';
CREATE UNIQUE INDEX profiles_one_approved ON profiles(document_id) WHERE state = 'approved';
-- What was proposed never changes; only its state moves.
CREATE TRIGGER profiles_immutable
BEFORE UPDATE OF id, document_id, kind, code, scope, owner_id, source, tests, effective_from,
                 effective_to, proposed_by, proposed_at ON profiles
BEGIN
    SELECT RAISE(ABORT, 'profile_immutable');
END;

-- Other documents a profile names. `supersedes`: the one it replaces;
-- `requires`: an exception that must be shown with it; `checked`: a source
-- it was checked against, at the revision that was published then.
CREATE TABLE profile_links (
    profile_id  TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    relation    TEXT NOT NULL CHECK (relation IN ('supersedes', 'requires', 'checked')),
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision_id TEXT REFERENCES revisions(id),
    PRIMARY KEY (profile_id, relation, document_id),
    CHECK ((relation = 'checked') = (revision_id IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX profile_links_one_supersedes ON profile_links(profile_id)
    WHERE relation = 'supersedes';

-- The earlier revision a text was taken from, unchanged. A draft loses the
-- mark when its text is edited; a revision keeps it like its content.
ALTER TABLE drafts ADD COLUMN restored_from TEXT REFERENCES revisions(id);
ALTER TABLE revisions ADD COLUMN restored_from TEXT REFERENCES revisions(id);
CREATE TRIGGER revisions_restored_from_immutable
BEFORE UPDATE OF restored_from ON revisions
BEGIN
    SELECT RAISE(ABORT, 'revision_immutable');
END;
