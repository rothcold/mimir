CREATE TABLE rothcold_host.agent_pairing_version (version integer PRIMARY KEY CHECK (version=1));
INSERT INTO rothcold_host.agent_pairing_version VALUES (1);

CREATE TABLE rothcold_host.agent_pairs (
    id uuid PRIMARY KEY,
    code_verifier bytea NOT NULL UNIQUE CHECK (octet_length(code_verifier)=32),
    device_verifier bytea NOT NULL UNIQUE CHECK (octet_length(device_verifier)=32),
    instance_name text NOT NULL,
    expires_at bigint NOT NULL,
    next_poll bigint NOT NULL,
    poll_interval bigint NOT NULL DEFAULT 5 CHECK (poll_interval BETWEEN 5 AND 60),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','approved','claimed','activated','denied','superseded')),
    account uuid REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    observed_generation bigint,
    approving_device uuid,
    candidate_verifier bytea UNIQUE CHECK (octet_length(candidate_verifier)=32),
    CHECK ((status='pending') = (account IS NULL)),
    CHECK ((status='claimed') = (candidate_verifier IS NOT NULL))
);
CREATE INDEX ON rothcold_host.agent_pairs (account);
CREATE INDEX ON rothcold_host.agent_pairs (expires_at);

CREATE TABLE rothcold_host.agent_pair_previews (
    pair uuid NOT NULL REFERENCES rothcold_host.agent_pairs(id) ON DELETE CASCADE,
    account uuid NOT NULL REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    device uuid NOT NULL,
    generation bigint NOT NULL,
    ticket uuid NOT NULL UNIQUE,
    PRIMARY KEY (pair,account,device)
);

CREATE TABLE rothcold_host.agent_pair_connections (
    account uuid PRIMARY KEY REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    generation bigint NOT NULL,
    instance_name text NOT NULL,
    ready_epoch bigint
);

CREATE TABLE rothcold_host.agent_pair_limits (
    bucket text PRIMARY KEY,
    expires_at bigint NOT NULL,
    attempts integer NOT NULL
);
