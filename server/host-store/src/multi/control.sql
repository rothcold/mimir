CREATE TABLE rothcold_host.ma_routes (
    verifier TEXT PRIMARY KEY,
    account UUID NOT NULL REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    agent TEXT NOT NULL,
    generation TEXT NOT NULL,
    UNIQUE(account, agent)
);
CREATE TABLE rothcold_host.ma_pairs (
    code TEXT PRIMARY KEY,
    verifier TEXT NOT NULL UNIQUE,
    account UUID REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    target TEXT,
    generation TEXT,
    expires BIGINT NOT NULL,
    state TEXT NOT NULL,
    candidate TEXT UNIQUE,
    payload TEXT NOT NULL
);
