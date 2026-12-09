-- Site-wide Git public keys. Users and Agents share one uniqueness rule on the key itself.
CREATE TABLE rothcold_host.knowledge_version (version integer PRIMARY KEY CHECK (version = 1));
INSERT INTO rothcold_host.knowledge_version VALUES (1);

CREATE TABLE rothcold_host.knowledge_keys (
    id uuid PRIMARY KEY,
    -- SHA-256 of the decoded key blob; comments are ignored.
    fingerprint bytea NOT NULL UNIQUE CHECK (octet_length(fingerprint) = 32),
    account uuid NOT NULL REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    owner text NOT NULL CHECK (owner IN ('user','agent')),
    algorithm text NOT NULL,
    blob bytea NOT NULL,
    comment text NOT NULL DEFAULT '',
    added_at bigint NOT NULL,
    request uuid NOT NULL,
    -- Agent keys: the grant generation and binding they were registered for.
    generation bigint,
    binding uuid,
    -- An Agent key is never deleted, only revoked, so it can never be registered again.
    revoked_at bigint,
    UNIQUE (account, request),
    CHECK ((owner = 'agent') = (generation IS NOT NULL AND binding IS NOT NULL)),
    CHECK (owner = 'agent' OR revoked_at IS NULL)
);
CREATE INDEX knowledge_keys_account ON rothcold_host.knowledge_keys (account);
