-- Presence tracker: observed online intervals and the accounts tracked all the time.
CREATE TABLE presence_log (
    service TEXT NOT NULL,
    user_id TEXT NOT NULL,
    -- Unix seconds; online_to stays NULL while the account is online.
    online_from INTEGER NOT NULL,
    online_to INTEGER,
    PRIMARY KEY (service, user_id, online_from)
) WITHOUT ROWID;

CREATE TABLE presence_watch (
    service TEXT NOT NULL,
    user_id TEXT NOT NULL,
    PRIMARY KEY (service, user_id)
) WITHOUT ROWID;

PRAGMA user_version = 12;
