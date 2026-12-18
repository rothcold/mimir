-- Per-workspace knowledge records. Git's formal branch remains the source of truth; these rows
-- are ownership, bindings, audit and derived links. Applied to every workspace schema.
CREATE TABLE host_knowledge_libraries (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('global','agent')),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    created_at bigint NOT NULL,
    -- The Agent identity bound now and the grant generation of that binding.
    binding uuid UNIQUE,
    bound_generation bigint,
    -- Grant generation an upgrade step created this library for (idempotent reruns).
    upgrade_generation bigint UNIQUE,
    CHECK (kind = 'agent' OR (binding IS NULL AND upgrade_generation IS NULL)),
    CHECK ((binding IS NULL) = (bound_generation IS NULL))
);
CREATE UNIQUE INDEX host_knowledge_one_global ON host_knowledge_libraries (kind) WHERE kind = 'global';
CREATE UNIQUE INDEX host_knowledge_one_binding ON host_knowledge_libraries ((true)) WHERE binding IS NOT NULL;

CREATE TABLE host_knowledge_agent (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    access boolean NOT NULL DEFAULT true,
    access_epoch bigint NOT NULL DEFAULT 0,
    key_request uuid,
    key_reason text CHECK (key_reason IN ('initial','regenerate')),
    key_generation bigint,
    key_state text NOT NULL DEFAULT 'none' CHECK (key_state IN ('none','waiting','registered','failed')),
    key_sent_at bigint,
    key_updated_at bigint,
    -- Consumer epoch whose adapter declared knowledge_v1 in hello (D9): only it gets key rows.
    declared_epoch bigint,
    CHECK ((key_request IS NULL) = (key_reason IS NULL))
);
INSERT INTO host_knowledge_agent DEFAULT VALUES;

-- The library choice of an approved pairing; applied only when that grant activates.
CREATE TABLE host_knowledge_pair_choices (
    pair uuid PRIMARY KEY,
    library uuid REFERENCES host_knowledge_libraries(id),
    created_at bigint NOT NULL
);

-- Idempotent device requests (save, import, decision, publish): a retry returns the original.
CREATE TABLE host_knowledge_requests (
    request uuid PRIMARY KEY,
    library uuid NOT NULL REFERENCES host_knowledge_libraries(id),
    input bytea NOT NULL CHECK (octet_length(input) = 32),
    commit_id text,
    pending uuid,
    created_at bigint NOT NULL
);

-- The identity that actually moved each ref. Commit author fields are display only.
CREATE TABLE host_knowledge_pushes (
    seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    library uuid NOT NULL REFERENCES host_knowledge_libraries(id),
    reference text NOT NULL,
    old_id text,
    new_id text,
    pusher text NOT NULL CHECK (pusher IN ('user','agent')),
    binding uuid,
    recorded_at bigint NOT NULL,
    CHECK ((pusher = 'agent') = (binding IS NOT NULL))
);
CREATE INDEX host_knowledge_pushes_commit ON host_knowledge_pushes (library, new_id);

CREATE TABLE host_knowledge_pending (
    id uuid PRIMARY KEY,
    library uuid NOT NULL REFERENCES host_knowledge_libraries(id),
    kind text NOT NULL CHECK (kind IN ('proposal','conflict')),
    origin text NOT NULL CHECK (origin IN ('user','agent')),
    binding uuid,
    reference text,
    base text NOT NULL,
    candidate text NOT NULL,
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open','draft','approved','rejected','published','dismissed','stale')),
    draft jsonb NOT NULL DEFAULT '{}',
    result text,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    CHECK ((origin = 'agent') = (binding IS NOT NULL))
);
CREATE INDEX host_knowledge_pending_open ON host_knowledge_pending (library, state);
-- One open item per kind, ref and candidate: a proposal and a staged conflict for the same
-- proposals ref are different items, and a closed item never blocks a new one.
CREATE UNIQUE INDEX host_knowledge_pending_ref ON host_knowledge_pending (library, kind, reference, candidate) WHERE reference IS NOT NULL AND state IN ('open','draft');

ALTER TABLE host_attachments
    DROP CONSTRAINT host_attachments_purpose_check,
    ADD CONSTRAINT host_attachments_purpose_check CHECK (purpose IN ('turn','avatar','backend_avatar','knowledge')),
    ADD COLUMN library uuid REFERENCES host_knowledge_libraries(id),
    ADD COLUMN created_at bigint,
    ADD COLUMN unlinked_at bigint,
    ADD CHECK ((purpose = 'knowledge') = (library IS NOT NULL)),
    ADD CHECK (purpose = 'knowledge' OR unlinked_at IS NULL);

-- Derived from the formal tree after every update; rebuilt after a restart or restore.
CREATE TABLE host_knowledge_links (
    library uuid NOT NULL REFERENCES host_knowledge_libraries(id),
    path text NOT NULL,
    attachment uuid NOT NULL REFERENCES host_attachments(id),
    commit_id text NOT NULL,
    PRIMARY KEY (library, path, attachment)
);
CREATE INDEX host_knowledge_links_attachment ON host_knowledge_links (attachment);
CREATE TABLE host_knowledge_link_state (
    library uuid PRIMARY KEY REFERENCES host_knowledge_libraries(id),
    commit_id text,
    ready boolean NOT NULL DEFAULT false
);
