ALTER TABLE host_integration ADD COLUMN consumer_seen bigint;
ALTER TABLE host_attachments ADD COLUMN upload_epoch bigint;
ALTER TABLE host_attachments ADD CHECK ((generation IS NULL) = (upload_epoch IS NULL));

CREATE TABLE host_identities (
    role text PRIMARY KEY CHECK (role IN ('owner','agent')),
    name text NOT NULL DEFAULT '',
    avatar uuid REFERENCES host_attachments(id),
    revision bigint NOT NULL DEFAULT 0
);
INSERT INTO host_identities(role) VALUES ('owner'), ('agent');

CREATE TABLE host_backend_profiles (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    backend text PRIMARY KEY,
    kind text NOT NULL,
    name text NOT NULL,
    avatar uuid REFERENCES host_attachments(id),
    updated_at bigint NOT NULL
);

CREATE TABLE host_profile_sync (
    singleton boolean PRIMARY KEY REFERENCES host_workspace(id) CHECK (singleton),
    id uuid UNIQUE NOT NULL,
    requester uuid NOT NULL,
    backend text NOT NULL,
    revision bigint NOT NULL,
    generation bigint NOT NULL,
    epoch bigint NOT NULL,
    deadline bigint NOT NULL,
    state text NOT NULL CHECK (state IN ('pending','sent','reported')),
    name text,
    avatar uuid REFERENCES host_attachments(id)
);
