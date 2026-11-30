CREATE TABLE host_categories (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    id text PRIMARY KEY,
    name text NOT NULL,
    archived boolean NOT NULL DEFAULT false,
    CHECK (id <> 'general' OR NOT archived)
);
CREATE UNIQUE INDEX host_categories_unique_name ON host_categories (lower(name));
INSERT INTO host_categories (id,name) VALUES ('general','General');

CREATE TABLE host_threads (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    id uuid PRIMARY KEY,
    channel text NOT NULL REFERENCES host_categories(id),
    original_channel text NOT NULL REFERENCES host_categories(id),
    title text NOT NULL,
    archived boolean NOT NULL DEFAULT false
);

CREATE SEQUENCE host_revision AS bigint;
CREATE TABLE host_turns (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    id uuid PRIMARY KEY,
    chat uuid NOT NULL REFERENCES host_threads(id),
    text text NOT NULL,
    state text NOT NULL CHECK (state IN ('queued','reserved','accepted','unknown','released','answered')),
    answer text,
    revision bigint NOT NULL DEFAULT nextval('host_revision'),
    origin text NOT NULL CHECK (origin IN ('start','send','push')),
    origin_channel text REFERENCES host_categories(id),
    claim_id uuid UNIQUE,
    claim_generation bigint,
    claim_epoch bigint,
    CHECK ((claim_id IS NULL) = (claim_generation IS NULL)),
    CHECK ((claim_id IS NULL) = (claim_epoch IS NULL)),
    CHECK ((state = 'answered') = (answer IS NOT NULL))
);
CREATE INDEX host_turns_chat_seq ON host_turns (chat, seq);
CREATE INDEX host_turns_chat_revision ON host_turns (chat, revision);
CREATE UNIQUE INDEX host_turns_one_claim ON host_turns (chat) WHERE state IN ('reserved','accepted','unknown');
CREATE INDEX host_turns_queue ON host_turns (seq) WHERE state='queued';

CREATE TABLE host_attachments (
    id uuid PRIMARY KEY,
    device uuid,
    generation bigint,
    purpose text NOT NULL CHECK (purpose IN ('turn','avatar','backend_avatar')),
    filename text NOT NULL,
    mime text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('file','image','audio','video')),
    size bigint NOT NULL CHECK (size > 0 AND size <= 26214400),
    turn uuid REFERENCES host_turns(id),
    position smallint CHECK (position BETWEEN 0 AND 7),
    UNIQUE(turn,position),
    CHECK ((device IS NULL) <> (generation IS NULL)),
    CHECK ((turn IS NULL) = (position IS NULL)),
    CHECK (turn IS NULL OR purpose='turn')
);

CREATE TABLE host_updates (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    turn uuid NOT NULL REFERENCES host_turns(id),
    id text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('progress','commentary')),
    text text NOT NULL,
    PRIMARY KEY (turn,id)
);
CREATE INDEX host_updates_turn_seq ON host_updates (turn,seq);

CREATE TABLE host_inbox (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    request uuid PRIMARY KEY REFERENCES host_turns(id),
    unread boolean NOT NULL DEFAULT true,
    preview text NOT NULL
);

CREATE TABLE host_title_jobs (
    chat uuid PRIMARY KEY REFERENCES host_threads(id),
    opener text NOT NULL,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','claimed','done')),
    job_id uuid UNIQUE,
    generation bigint,
    epoch bigint,
    deadline bigint
);
