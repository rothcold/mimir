-- PostgreSQL links to staged bytes. Install after the portable MA workspace tables.
CREATE TABLE ma_attachments (
    id uuid PRIMARY KEY REFERENCES host_attachments(id),
    chat text NOT NULL,
    round_id text NOT NULL,
    position smallint NOT NULL CHECK (position BETWEEN 0 AND 7),
    UNIQUE (round_id, position),
    FOREIGN KEY (round_id, chat) REFERENCES ma_rounds(id, chat)
);
CREATE TABLE ma_avatars (
    id uuid PRIMARY KEY REFERENCES host_attachments(id)
);
