CREATE TABLE client_views (
    service TEXT PRIMARY KEY NOT NULL,
    record BLOB NOT NULL
) WITHOUT ROWID;

CREATE TABLE channel_read_states (
    service TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    record BLOB NOT NULL,
    PRIMARY KEY (service, channel_id)
) WITHOUT ROWID;

PRAGMA user_version = 2;
