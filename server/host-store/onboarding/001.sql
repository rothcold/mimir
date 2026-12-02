-- This schema is installed only by the isolated Hosted onboarding runtime.
CREATE TABLE rothcold_onboarding.schema_version (version integer PRIMARY KEY);
INSERT INTO rothcold_onboarding.schema_version VALUES (1);

CREATE TABLE rothcold_onboarding.email_challenges (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 32),
    email text NOT NULL,
    account uuid REFERENCES rothcold_host.accounts (id) ON DELETE CASCADE,
    username text,
    salt bytea,
    verifier bytea,
    code bytea NOT NULL CHECK (octet_length(code) = 32),
    expires_at bigint NOT NULL,
    resend_at bigint NOT NULL,
    sends int NOT NULL DEFAULT 1 CHECK (sends BETWEEN 1 AND 3),
    attempts int NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 5),
    CHECK ((account IS NULL AND username IS NOT NULL AND salt IS NOT NULL AND verifier IS NOT NULL)
        OR (account IS NOT NULL AND username IS NULL AND salt IS NULL AND verifier IS NULL)),
    CHECK (octet_length(salt) = 16 AND octet_length(verifier) = 32)
);

CREATE TABLE rothcold_onboarding.oauth_intents (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 32),
    nonce bytea NOT NULL CHECK (octet_length(nonce) = 32),
    expires_at bigint NOT NULL
);

CREATE TABLE rothcold_onboarding.github_proofs (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 32),
    nonce bytea NOT NULL CHECK (octet_length(nonce) = 32),
    github_id bigint NOT NULL CHECK (github_id > 0),
    attempts int NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 8),
    expires_at bigint NOT NULL
);

CREATE TABLE rothcold_onboarding.account_identities (
    account uuid PRIMARY KEY REFERENCES rothcold_host.accounts (id) ON DELETE CASCADE,
    email text,
    email_key text GENERATED ALWAYS AS (lower(email COLLATE "C")) STORED UNIQUE,
    github_id bigint UNIQUE CHECK (github_id > 0),
    CHECK (email IS NOT NULL OR github_id IS NOT NULL)
);

CREATE TABLE rothcold_onboarding.rate_limits (
    bucket bytea PRIMARY KEY CHECK (octet_length(bucket) = 32),
    expires_at bigint NOT NULL,
    attempts int NOT NULL CHECK (attempts >= 1)
);

CREATE INDEX email_challenges_expiry ON rothcold_onboarding.email_challenges(expires_at);
CREATE INDEX oauth_intents_expiry ON rothcold_onboarding.oauth_intents(expires_at);
CREATE INDEX github_proofs_expiry ON rothcold_onboarding.github_proofs(expires_at);
CREATE INDEX rate_limits_expiry ON rothcold_onboarding.rate_limits(expires_at);
