-- Workspace-local. Shared by SQLite and PostgreSQL. All writes run under the
-- workspace writer lock; cursors always compare integers, not their wire text.
CREATE TABLE ma_state (
    singleton BIGINT PRIMARY KEY CHECK (singleton = 1),
    enabled BIGINT NOT NULL DEFAULT 0 CHECK (enabled IN (0,1)),
    seq BIGINT NOT NULL DEFAULT 0,
    default_agent TEXT,
    preference_revision TEXT NOT NULL DEFAULT '0'
);
INSERT INTO ma_state(singleton) VALUES (1);
CREATE TABLE ma_agents (
    id TEXT PRIMARY KEY, seq BIGINT NOT NULL UNIQUE, username_key TEXT UNIQUE,
    generation TEXT NOT NULL, payload TEXT NOT NULL,
    seen BIGINT, catalog_at BIGINT, bio_due BIGINT, bio_job TEXT, bio_base TEXT, bio_start BIGINT
);
CREATE TABLE ma_conversations (
    id TEXT PRIMARY KEY, seq BIGINT NOT NULL UNIQUE,
    dm TEXT UNIQUE REFERENCES ma_agents(id), payload TEXT NOT NULL
);
CREATE TABLE ma_participants (
    chat TEXT NOT NULL REFERENCES ma_conversations(id), agent TEXT NOT NULL REFERENCES ma_agents(id),
    PRIMARY KEY(chat, agent)
);
CREATE INDEX ma_agent_chats ON ma_participants(agent,chat);
CREATE TABLE ma_rounds (
    id TEXT PRIMARY KEY, chat TEXT NOT NULL REFERENCES ma_conversations(id),
    seq BIGINT NOT NULL UNIQUE, root TEXT NOT NULL, depth BIGINT NOT NULL,
    payload TEXT NOT NULL, UNIQUE(id,chat)
);
CREATE INDEX ma_chat_rounds ON ma_rounds(chat,seq);
CREATE INDEX ma_delegation_tree ON ma_rounds(root);
CREATE TABLE ma_deliveries (
    id TEXT PRIMARY KEY, round_id TEXT NOT NULL, chat TEXT NOT NULL,
    agent TEXT NOT NULL REFERENCES ma_agents(id), generation TEXT NOT NULL,
    seq BIGINT NOT NULL UNIQUE, state TEXT NOT NULL CHECK(state IN
    ('queued','reserved','accepted','unknown','answered','declined','failed','released','cancelled')),
    payload TEXT NOT NULL, FOREIGN KEY(round_id,chat) REFERENCES ma_rounds(id,chat),
    UNIQUE(round_id,agent)
);
CREATE INDEX ma_queue ON ma_deliveries(agent,chat,seq);
CREATE INDEX ma_pending ON ma_deliveries(agent,state,seq);
CREATE UNIQUE INDEX ma_one_claim ON ma_deliveries(chat,agent) WHERE state IN ('reserved','accepted','unknown');
CREATE TABLE ma_entries (
    id TEXT NOT NULL, chat TEXT NOT NULL, round_id TEXT NOT NULL,
    position BIGINT NOT NULL, seq BIGINT NOT NULL UNIQUE, payload TEXT NOT NULL,
    PRIMARY KEY(round_id,id,position), FOREIGN KEY(round_id,chat) REFERENCES ma_rounds(id,chat)
);
CREATE INDEX ma_timeline ON ma_entries(chat,position,seq);
CREATE INDEX ma_changes ON ma_entries(chat,seq);
CREATE TABLE ma_updates (
    delivery TEXT NOT NULL REFERENCES ma_deliveries(id), id TEXT NOT NULL,
    seq BIGINT NOT NULL UNIQUE, payload TEXT NOT NULL, PRIMARY KEY(delivery,id)
);
CREATE TABLE ma_notices (
    delivery TEXT PRIMARY KEY REFERENCES ma_deliveries(id), chat TEXT NOT NULL,
    seq BIGINT NOT NULL UNIQUE, unread BIGINT NOT NULL CHECK(unread IN (0,1)), payload TEXT NOT NULL
);
CREATE INDEX ma_chat_notices ON ma_notices(chat,unread);
CREATE TABLE ma_handoffs (
    id TEXT PRIMARY KEY, dm TEXT NOT NULL REFERENCES ma_conversations(id),
    seq BIGINT NOT NULL UNIQUE, payload TEXT NOT NULL, confirmation TEXT
);
CREATE INDEX ma_dm_proposals ON ma_handoffs(dm,seq);
