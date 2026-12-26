-- Runs after `messages.author_id` is added and filled: see `fill_authors` in people.rs.
CREATE INDEX messages_by_author ON messages (service, author_id, sent_at_ms DESC, rowid DESC);

-- Who was seen in a group. A partial list only proves presence; gone_ms is set when a COMPLETE
-- list no longer had the person, which is not the moment they left.
CREATE TABLE group_members (
    service TEXT NOT NULL,
    group_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    first_ms INTEGER NOT NULL,
    last_ms INTEGER NOT NULL,
    gone_ms INTEGER,
    PRIMARY KEY (service, group_id, user_id, first_ms)
) WITHOUT ROWID;
CREATE INDEX group_members_by_user ON group_members (service, user_id, group_id);

CREATE TABLE entity_snapshots (
    service TEXT NOT NULL,
    entity TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    -- Of the full merged state, to skip repeats.
    state_hash BLOB NOT NULL,
    -- JSON of the changed fields only; a field the answer lacked is absent, never empty.
    changed TEXT NOT NULL,
    PRIMARY KEY (service, entity, at_ms)
) WITHOUT ROWID;

CREATE TABLE entity_presence (
    service TEXT NOT NULL,
    entity TEXT NOT NULL,
    last_seen_ms INTEGER NOT NULL,
    missing_since_ms INTEGER,
    checked TEXT,
    PRIMARY KEY (service, entity)
) WITHOUT ROWID;

PRAGMA user_version = 17;
