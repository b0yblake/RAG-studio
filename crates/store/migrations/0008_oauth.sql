-- 0008 · MCP over HTTPS with OAuth (L09, ADR 0003).
-- Never edit a migration that has shipped: add a new numbered file instead.

-- Which Hub account a person at the identity provider is. Linked by a Hub
-- operator, never guessed from an e-mail address or a name in a token.
CREATE TABLE oauth_identities (
    issuer    TEXT NOT NULL,
    subject   TEXT NOT NULL,
    user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    linked_by TEXT NOT NULL,
    linked_at TEXT NOT NULL,
    PRIMARY KEY (issuer, subject),
    UNIQUE (issuer, user_id)
) STRICT;

-- An AI client that signs in with OAuth uses the same bindings as a paired
-- device: one person, one project, one channel, revocable alone. It names
-- the client the person allowed and has no rows in `tokens`: the identity
-- provider issues its access tokens and the Hub stores none.
ALTER TABLE bindings ADD COLUMN oauth_client TEXT;
CREATE UNIQUE INDEX bindings_one_per_client
    ON bindings(user_id, project_id, oauth_client)
    WHERE oauth_client IS NOT NULL AND status = 'active';
