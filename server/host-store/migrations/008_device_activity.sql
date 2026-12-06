-- Existing devices have no known last activity until they authenticate again.
ALTER TABLE rothcold_host.device_routes ADD COLUMN last_active_at bigint;
INSERT INTO rothcold_host.schema_version VALUES (8);
