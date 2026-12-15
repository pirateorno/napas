-- Unsent message drafts per chat, synchronized with the service.
CREATE TABLE drafts (
    service TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    body TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    -- 0 until the service has the text (an empty body is a clear still to send).
    synced INTEGER NOT NULL,
    PRIMARY KEY (service, channel_id)
) WITHOUT ROWID;

PRAGMA user_version = 8;
