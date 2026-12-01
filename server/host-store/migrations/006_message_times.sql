-- Add nullable columns before setting defaults: existing and imported history has no known time.
ALTER TABLE host_turns ADD COLUMN sent_at bigint, ADD COLUMN answered_at bigint;
ALTER TABLE host_updates ADD COLUMN recorded_at bigint;
ALTER TABLE host_turns ALTER COLUMN sent_at SET DEFAULT floor(extract(epoch FROM clock_timestamp()))::bigint;
ALTER TABLE host_updates ALTER COLUMN recorded_at SET DEFAULT floor(extract(epoch FROM clock_timestamp()))::bigint;
