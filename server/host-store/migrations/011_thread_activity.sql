ALTER TABLE host_threads ADD COLUMN activity_seq bigint;

-- The two legacy sequences cannot be compared directly. A late final follows
-- all turns whose replies have already arrived, not just its original turn.
WITH creations AS (
    SELECT c.id, c.seq, min(t.seq) AS first_turn
    FROM host_threads c LEFT JOIN host_turns t ON t.chat = c.id
    GROUP BY c.id, c.seq
), anchors AS (
    SELECT *, coalesce(max(first_turn) OVER (ORDER BY seq), 0) AS anchor
    FROM creations
), events (chat, anchor, kind, source_seq) AS (
    SELECT chat, seq, 0, seq FROM host_turns
    UNION ALL
    SELECT t.chat, max(t.seq) OVER (ORDER BY n.seq), 1, n.seq
    FROM host_inbox n JOIN host_turns t ON t.id = n.request
    UNION ALL
    SELECT id, anchor, 2, seq FROM anchors WHERE first_turn IS NULL
), latest AS (
    SELECT DISTINCT ON (chat) chat, anchor, kind, source_seq
    FROM events ORDER BY chat, anchor DESC, kind DESC, source_seq DESC
), ranked AS (
    SELECT chat, row_number() OVER (ORDER BY anchor, kind, source_seq) AS activity_seq
    FROM latest
)
UPDATE host_threads c SET activity_seq = r.activity_seq FROM ranked r WHERE c.id = r.chat;

ALTER TABLE host_threads ALTER COLUMN activity_seq SET NOT NULL, ADD UNIQUE (activity_seq);
