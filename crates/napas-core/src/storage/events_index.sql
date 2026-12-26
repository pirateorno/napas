-- One person's events and the last sighting before a start, without reading the whole log.
-- SQLite uses a partial index only when the query repeats its WHERE: see PERSON_EVENTS in events.rs.
CREATE INDEX IF NOT EXISTS events_log_profile ON events_log(service, peer, at_ms)
    WHERE kind IN ('name', 'username', 'bio', 'photo');
CREATE INDEX IF NOT EXISTS events_log_typing ON events_log(service, payload, at_ms) WHERE kind = 'typing';
CREATE INDEX IF NOT EXISTS presence_log_seen ON presence_log(coalesce(online_to, online_from));

PRAGMA user_version = 16;
