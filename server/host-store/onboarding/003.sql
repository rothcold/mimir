-- Single-use invites gate new accounts when the operator requires them. Only code hashes are kept.
ALTER TABLE rothcold_onboarding.email_challenges
    ADD COLUMN invite bytea CHECK (octet_length(invite) = 32);

CREATE TABLE rothcold_onboarding.invites (
    id uuid PRIMARY KEY,
    code bytea NOT NULL UNIQUE CHECK (octet_length(code) = 32),
    hint text NOT NULL CHECK (length(hint) = 4),
    -- NULL: created by the operator.
    issuer uuid REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    created_at bigint NOT NULL,
    expires_at bigint NOT NULL CHECK (expires_at > created_at),
    redeemed_at bigint,
    redeemed_by uuid REFERENCES rothcold_host.accounts(id) ON DELETE SET NULL,
    CHECK (redeemed_by IS NULL OR redeemed_at IS NOT NULL)
);
CREATE INDEX invites_issuer ON rothcold_onboarding.invites(issuer);
CREATE INDEX invites_expiry ON rothcold_onboarding.invites(expires_at) WHERE redeemed_at IS NULL;

CREATE TABLE rothcold_onboarding.invite_allowances (
    account uuid PRIMARY KEY REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    allowance integer NOT NULL CHECK (allowance BETWEEN 0 AND 1000)
);

INSERT INTO rothcold_onboarding.schema_version VALUES (3);
