CREATE TABLE IF NOT EXISTS client_views (
    service TEXT PRIMARY KEY NOT NULL,
    record BLOB NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS channel_read_states (
    service TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    record BLOB NOT NULL,
    PRIMARY KEY (service, channel_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS reminders (
    due_ms INTEGER NOT NULL,
    service TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    preview TEXT NOT NULL,
    PRIMARY KEY (due_ms, service, channel_id, message_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS media_autoload (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    rules TEXT NOT NULL
);

PRAGMA user_version = 14;
