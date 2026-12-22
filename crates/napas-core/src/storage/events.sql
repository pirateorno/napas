-- Background event log for the future board, and the last seen profile fields to diff against.
CREATE TABLE IF NOT EXISTS events_log (
    id INTEGER PRIMARY KEY,
    at_ms INTEGER NOT NULL,
    service TEXT NOT NULL,
    kind TEXT NOT NULL,
    peer TEXT,
    payload TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS events_log_kind_at ON events_log(kind, at_ms);

-- Not pruned with the log: a change is judged against this, however old.
CREATE TABLE IF NOT EXISTS profile_seen (
    service TEXT NOT NULL,
    user_id TEXT NOT NULL,
    field TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (service, user_id, field)
) WITHOUT ROWID;

PRAGMA user_version = 15;
