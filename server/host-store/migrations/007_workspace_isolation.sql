CREATE SCHEMA rothcold_host;
CREATE TABLE rothcold_host.schema_version (version integer PRIMARY KEY);
INSERT INTO rothcold_host.schema_version VALUES (7);

CREATE TABLE rothcold_host.accounts (
    id uuid PRIMARY KEY,
    username text NOT NULL UNIQUE,
    legacy_files boolean NOT NULL DEFAULT false
);
CREATE UNIQUE INDEX host_legacy_files ON rothcold_host.accounts (legacy_files) WHERE legacy_files;

CREATE TABLE rothcold_host.device_routes (
    id uuid PRIMARY KEY,
    account uuid NOT NULL REFERENCES rothcold_host.accounts (id),
    pin bytea NOT NULL CHECK (octet_length(pin) = 32),
    native_verifier bytea CHECK (octet_length(native_verifier) = 32),
    UNIQUE (pin, native_verifier)
);

CREATE TABLE rothcold_host.grant_routes (
    account uuid PRIMARY KEY REFERENCES rothcold_host.accounts (id),
    verifier bytea NOT NULL UNIQUE CHECK (octet_length(verifier) = 32)
);

CREATE TABLE rothcold_host.unknown_login (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    login_window bigint NOT NULL DEFAULT 0,
    login_attempts integer NOT NULL DEFAULT 0
);
INSERT INTO rothcold_host.unknown_login DEFAULT VALUES;
