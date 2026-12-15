CREATE TABLE messages (
    rowid INTEGER PRIMARY KEY,
    service TEXT NOT NULL,
    id TEXT NOT NULL,
    channel_service TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    sent_at_ms INTEGER NOT NULL,
    body TEXT NOT NULL,
    record BLOB NOT NULL,
    UNIQUE(service, id)
);

CREATE INDEX messages_by_channel ON messages (
    channel_service, channel_id, sent_at_ms DESC, rowid DESC
);

CREATE VIRTUAL TABLE messages_fts USING fts5(
    body, content='messages', content_rowid='rowid', tokenize='unicode61'
);

CREATE TRIGGER messages_insert AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, body) VALUES (new.rowid, new.body);
END;
CREATE TRIGGER messages_delete AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, body) VALUES ('delete', old.rowid, old.body);
END;
CREATE TRIGGER messages_update AFTER UPDATE OF body ON messages
WHEN old.body IS NOT new.body BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, body) VALUES ('delete', old.rowid, old.body);
    INSERT INTO messages_fts(rowid, body) VALUES (new.rowid, new.body);
END;

PRAGMA user_version = 1;
