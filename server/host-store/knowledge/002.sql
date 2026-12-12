-- D12: one UTC day counter per account, independent of grants, keys and library IDs.
CREATE TABLE rothcold_host.knowledge_downloads (
    account uuid PRIMARY KEY REFERENCES rothcold_host.accounts(id) ON DELETE CASCADE,
    utc_day bigint NOT NULL,
    bytes bigint NOT NULL CHECK (bytes >= 0)
);
ALTER TABLE rothcold_host.knowledge_version DROP CONSTRAINT knowledge_version_version_check;
UPDATE rothcold_host.knowledge_version SET version = 2;
ALTER TABLE rothcold_host.knowledge_version ADD CHECK (version = 2);
