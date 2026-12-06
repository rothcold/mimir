-- Keep password recovery separate from signup and authenticated mailbox changes.
CREATE TABLE rothcold_onboarding.password_recoveries (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 32),
    email text NOT NULL,
    account uuid REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    epoch bigint,
    code bytea NOT NULL CHECK (octet_length(code) = 32),
    expires_at bigint NOT NULL,
    resend_at bigint NOT NULL,
    sends integer NOT NULL DEFAULT 1 CHECK (sends BETWEEN 1 AND 3),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 5),
    CHECK ((account IS NULL) = (epoch IS NULL))
);
CREATE INDEX password_recoveries_expiry ON rothcold_onboarding.password_recoveries(expires_at);
INSERT INTO rothcold_onboarding.schema_version VALUES (2);
