-- Additive, nullable display metadata. Existing v1 clients and grants remain valid.
ALTER TABLE rothcold_host.agent_pair_connections
    ADD COLUMN IF NOT EXISTS polled_at bigint,
    ADD COLUMN IF NOT EXISTS source_ip inet;
