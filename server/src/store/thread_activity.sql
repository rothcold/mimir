ALTER TABLE chats ADD COLUMN activity_seq INTEGER NOT NULL DEFAULT 0;

-- The three legacy rowid streams are independent. Place a reply after its
-- turn and all turns referenced by earlier replies, even for a late final.
WITH creation AS (
    SELECT c.id, c.rowid AS created, min(t.rowid) AS first_turn,
           max(min(t.rowid)) OVER (ORDER BY c.rowid) AS anchor
    FROM chats c LEFT JOIN turns t ON t.chat = c.id
    GROUP BY c.rowid
), events(chat, anchor, kind, position) AS (
    SELECT chat, rowid, 0, rowid FROM turns
    UNION ALL
    SELECT t.chat, max(t.rowid) OVER (ORDER BY n.rowid), 1, n.rowid
    FROM notifications n JOIN turns t ON t.id = n.request
    UNION ALL
    SELECT id, coalesce(anchor, 0), 2, created FROM creation WHERE first_turn IS NULL
), ranked AS (
    SELECT chat, row_number() OVER (ORDER BY anchor, kind, position) AS seq FROM events
), latest AS (
    SELECT chat, max(seq) AS seq FROM ranked GROUP BY chat
)
UPDATE chats SET activity_seq = (SELECT seq FROM latest WHERE chat = chats.id);
