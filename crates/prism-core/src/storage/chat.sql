ALTER TABLE messages ADD COLUMN reply_to TEXT;
ALTER TABLE messages ADD COLUMN edited_at_ms INTEGER;

CREATE INDEX messages_by_service ON messages (service, sent_at_ms DESC, rowid DESC);
PRAGMA user_version = 3;
