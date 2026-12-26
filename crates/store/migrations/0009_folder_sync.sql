-- 0009 · Drafts sent from a chosen folder (L11, ADR 0013).
-- Never edit a migration that has shipped: add a new numbered file instead.

-- What a pairing and its binding are for. `read` is what an AI client uses:
-- status, search and chunks. `sync` lets the desktop app send drafts of the
-- files a person approved, and reads no document. The two never mix: a
-- credential made for one is refused for the other. Uploading is a matter
-- inside the company, so a `sync` binding has no cloud channel.
ALTER TABLE pairings ADD COLUMN purpose TEXT NOT NULL DEFAULT 'read'
    CHECK (purpose = 'read' OR (purpose = 'sync' AND channel = 'internal'));
ALTER TABLE bindings ADD COLUMN purpose TEXT NOT NULL DEFAULT 'read'
    CHECK (purpose = 'read' OR (purpose = 'sync' AND channel = 'internal' AND oauth_client IS NULL));

-- Where the text of a draft came from. From a folder in a Git repository it
-- carries the commit that was checked out and whether the file differed from
-- it (NULL when unknown). Saving on the Web makes it a Web draft again: the
-- text is then no longer the one of that commit.
ALTER TABLE drafts ADD COLUMN source TEXT NOT NULL DEFAULT 'web'
    CHECK (source IN ('web', 'sync'));
ALTER TABLE drafts ADD COLUMN git_commit TEXT
    CHECK (git_commit IS NULL OR (source = 'sync' AND length(git_commit) IN (40, 64)));
ALTER TABLE drafts ADD COLUMN git_modified INTEGER
    CHECK (git_modified IS NULL OR (git_commit IS NOT NULL AND git_modified IN (0, 1)));

-- The same mark on what was published, fixed like the rest of a revision.
ALTER TABLE revisions ADD COLUMN git_commit TEXT
    CHECK (git_commit IS NULL OR length(git_commit) IN (40, 64));
ALTER TABLE revisions ADD COLUMN git_modified INTEGER
    CHECK (git_modified IS NULL OR (git_commit IS NOT NULL AND git_modified IN (0, 1)));
CREATE TRIGGER revisions_git_immutable
BEFORE UPDATE OF git_commit, git_modified ON revisions
BEGIN
    SELECT RAISE(ABORT, 'revision_immutable');
END;
