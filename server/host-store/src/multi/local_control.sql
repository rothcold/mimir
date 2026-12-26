CREATE TABLE ma_routes (
    verifier TEXT PRIMARY KEY,
    account TEXT NOT NULL CHECK(account='local'),
    agent TEXT NOT NULL,
    generation TEXT NOT NULL,
    UNIQUE(account, agent)
);
CREATE TABLE ma_pairs (
    code TEXT PRIMARY KEY,
    verifier TEXT NOT NULL UNIQUE,
    account TEXT CHECK(account='local'),
    target TEXT,
    generation TEXT,
    expires BIGINT NOT NULL,
    state TEXT NOT NULL,
    candidate TEXT UNIQUE,
    payload TEXT NOT NULL
);
