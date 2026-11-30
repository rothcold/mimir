CREATE TABLE host_workspace (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    cursor_key bytea CHECK (octet_length(cursor_key) = 32),
    login_window bigint NOT NULL DEFAULT 0,
    login_attempts integer NOT NULL DEFAULT 0
);
INSERT INTO host_workspace DEFAULT VALUES;

CREATE TABLE host_account (
    singleton boolean PRIMARY KEY REFERENCES host_workspace(id) CHECK (singleton),
    username text NOT NULL,
    salt bytea NOT NULL CHECK (octet_length(salt) = 16),
    verifier bytea NOT NULL CHECK (octet_length(verifier) = 32),
    epoch bigint NOT NULL DEFAULT 1
);

CREATE TABLE host_devices (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    id uuid PRIMARY KEY,
    pin bytea NOT NULL CHECK (octet_length(pin) = 32),
    connector text NOT NULL CHECK (connector IN ('native','browser')),
    verifier bytea NOT NULL CHECK (octet_length(verifier) = 32),
    name text NOT NULL,
    created_at bigint NOT NULL,
    expires_at bigint NOT NULL CHECK (expires_at > created_at),
    UNIQUE (pin, connector, verifier)
);

CREATE TABLE host_integration (
    singleton boolean PRIMARY KEY REFERENCES host_workspace(id) CHECK (singleton),
    generation bigint NOT NULL DEFAULT 0,
    epoch bigint NOT NULL DEFAULT 0,
    verifier bytea CHECK (octet_length(verifier) = 32),
    connection bytea CHECK (octet_length(connection) = 32),
    last_seen bigint
);
INSERT INTO host_integration VALUES (true);

CREATE TABLE host_push_handles (
    verifier bytea PRIMARY KEY CHECK (octet_length(verifier) = 32),
    expires_at bigint NOT NULL
);
