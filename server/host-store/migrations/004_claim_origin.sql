ALTER TABLE host_turns ADD COLUMN claim_handle bytea CHECK (octet_length(claim_handle) = 32);
UPDATE host_turns t SET claim_handle=i.connection FROM host_integration i
WHERE t.claim_generation=i.generation AND t.claim_epoch=i.epoch AND i.connection IS NOT NULL;
