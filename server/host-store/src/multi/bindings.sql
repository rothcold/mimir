CREATE TABLE ma_bindings (
    agent TEXT PRIMARY KEY REFERENCES ma_agents(id),
    generation TEXT NOT NULL,
    verifier TEXT NOT NULL UNIQUE,
    features TEXT NOT NULL,
    connection TEXT,
    push_connection TEXT,
    push_expires BIGINT
);
CREATE TABLE ma_title_jobs (
    chat TEXT PRIMARY KEY REFERENCES ma_conversations(id),
    agent TEXT NOT NULL REFERENCES ma_agents(id),
    generation TEXT NOT NULL,
    job TEXT NOT NULL UNIQUE,
    opener TEXT NOT NULL,
    original_title TEXT NOT NULL,
    claimed BIGINT NOT NULL DEFAULT 0
);
