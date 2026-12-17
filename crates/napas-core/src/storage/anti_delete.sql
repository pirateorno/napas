ALTER TABLE messages ADD COLUMN deleted_at_ms INTEGER;

CREATE TABLE message_edits (
    id INTEGER PRIMARY KEY,
    service TEXT NOT NULL,
    message_id TEXT NOT NULL,
    edited_at_ms INTEGER NOT NULL,
    body TEXT NOT NULL
);

CREATE INDEX message_edits_by_message ON message_edits (service, message_id, id);

CREATE TRIGGER message_edits_delete AFTER DELETE ON messages BEGIN
    DELETE FROM message_edits WHERE service = old.service AND message_id = old.id;
END;

PRAGMA user_version = 4;
