//! What the database knows about people: group lists, what several of them share, and a timeline.
//! It holds only what Napas cached, so an empty answer never proves that something did not happen.

use std::collections::BTreeMap;

use rkyv::{rancor, util::AlignedVec};
use rusqlite::{Connection, TransactionBehavior, params};

use super::{StorageEngine, StorageError};
use crate::{
    entities,
    model::{ArchivedUnifiedMessage, EntityId, MessageExtras},
};

/// shortcut: forwards and entities come from this many newest messages of a person; index the
/// entities in a table when older ones are missed.
const SCANNED_MESSAGES: u32 = 5000;
/// shortcut: a timeline holds this many newest events of each kind; count in buckets when a chat
/// needs more.
const TIMELINE_EVENTS: u32 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MeetingKind {
    /// `value` is the chat.
    Group,
    /// `value` is the peer whose messages were forwarded. That peer itself is listed too when it
    /// is one of the people asked about, without a message.
    Forward,
    Entity(entities::Kind),
}

/// One person's side of something at least two of the people share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meeting {
    pub person: EntityId,
    pub kind: MeetingKind,
    pub value: String,
    /// The newest evidence: chat and message. None: known without a message of theirs.
    pub message: Option<(EntityId, EntityId)>,
    pub at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineKind {
    Message,
    /// `text` is the body that was replaced.
    Edit,
    /// The time is when Napas learned of the deletion.
    Deleted,
    Profile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelineEvent {
    pub at_ms: i64,
    pub kind: TimelineKind,
    pub text: String,
    pub message: Option<(EntityId, EntityId)>,
}

/// A forum topic is stored as a chat of its own; its members meet in the forum.
fn forum(chat: &str) -> &str {
    chat.split_once(":topic:").map_or(chat, |(forum, _)| forum)
}

fn peer(person: &EntityId, remote: String) -> EntityId {
    EntityId { service: person.service.clone(), remote }
}

/// Copies each author out of the archived record. A record that cannot be read keeps NULL.
pub(super) fn fill_authors(messages: &Connection) -> Result<(), StorageError> {
    let mut read = messages.prepare("SELECT rowid, record FROM messages WHERE rowid > ?1 ORDER BY rowid LIMIT 1000")?;
    let mut write = messages.prepare("UPDATE messages SET author_id = ?2 WHERE rowid = ?1")?;
    let mut bytes = AlignedVec::<16>::new();
    let mut last = i64::MIN;
    loop {
        let mut authors = Vec::new();
        let mut any = false;
        let mut rows = read.query([last])?;
        while let Some(row) = rows.next()? {
            any = true;
            last = row.get(0)?;
            let Ok(record) = row.get_ref(1)?.as_blob() else { continue };
            bytes.clear();
            bytes.extend_from_slice(record);
            if let Ok(message) = rkyv::access::<ArchivedUnifiedMessage, rancor::Error>(&bytes)
                && !message.author.remote.is_empty()
            {
                authors.push((last, message.author.remote.as_str().to_owned()));
            }
        }
        drop(rows);
        if !any {
            return Ok(());
        }
        for (row, author) in authors {
            write.execute(params![row, author])?;
        }
    }
}

impl StorageEngine {
    /// Remembers that `members` were seen in `group`. Only a `complete` list marks the others as
    /// gone; an empty one is a hidden list and says nothing.
    pub fn record_members(
        &mut self,
        group: &EntityId,
        members: &[EntityId],
        complete: bool,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        if members.is_empty() {
            return Ok(());
        }
        let group_id = forum(&group.remote);
        let transaction = self.messages.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut seen = transaction.prepare_cached(
                "UPDATE group_members SET last_ms = max(last_ms, ?4)
                 WHERE service = ?1 AND group_id = ?2 AND user_id = ?3 AND gone_ms IS NULL",
            )?;
            let mut add = transaction.prepare_cached(
                "INSERT INTO group_members(service, group_id, user_id, first_ms, last_ms) VALUES (?1, ?2, ?3, ?4, ?4)
                 ON CONFLICT DO UPDATE SET gone_ms = NULL, last_ms = max(last_ms, excluded.last_ms)",
            )?;
            for member in members.iter().filter(|member| member.service == group.service) {
                let row = params![group.service.0, group_id, member.remote, now_ms];
                if seen.execute(row)? == 0 {
                    add.execute(row)?;
                }
            }
        }
        if complete {
            transaction.execute(
                "UPDATE group_members SET gone_ms = ?3
                 WHERE service = ?1 AND group_id = ?2 AND gone_ms IS NULL AND last_ms < ?3",
                params![group.service.0, group_id, now_ms],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Chats, forward sources and entities that at least two of `people` share, one row per person
    /// and fact. People of different services are never compared with each other.
    pub fn intersections(&self, people: &[EntityId]) -> Result<Vec<Meeting>, StorageError> {
        let mut facts: BTreeMap<(String, MeetingKind, String), Vec<Meeting>> = BTreeMap::new();
        let mut note = |person: &EntityId,
                        kind: MeetingKind,
                        value: &str,
                        message: Option<(EntityId, EntityId)>,
                        at_ms: i64| {
            let sides = facts.entry((person.service.0.clone(), kind, value.to_owned())).or_default();
            let side = Meeting { person: person.clone(), kind, value: value.to_owned(), message, at_ms };
            match sides.iter().position(|known| known.person == side.person) {
                None => sides.push(side),
                Some(at) => {
                    let known = &mut sides[at];
                    if (side.message.is_some(), side.at_ms) > (known.message.is_some(), known.at_ms) {
                        *known = side;
                    }
                }
            }
        };
        let mut wrote = self.messages.prepare_cached(
            "SELECT channel_id, id, max(sent_at_ms) FROM messages
             WHERE service = ?1 AND author_id = ?2 GROUP BY channel_id",
        )?;
        let mut listed = self.messages.prepare_cached(
            "SELECT group_id, max(last_ms) FROM group_members WHERE service = ?1 AND user_id = ?2 GROUP BY group_id",
        )?;
        let mut recent = self.messages.prepare_cached(
            "SELECT channel_id, id, sent_at_ms, body, extras_json FROM messages
             WHERE service = ?1 AND author_id = ?2 ORDER BY sent_at_ms DESC LIMIT ?3",
        )?;
        for (at, person) in people.iter().enumerate() {
            if people[..at].contains(person) {
                continue;
            }
            let mut rows = wrote.query(params![person.service.0, person.remote])?;
            while let Some(row) = rows.next()? {
                let chat: String = row.get(0)?;
                let group = forum(&chat).to_owned();
                // A private chat has the id of the other person: not a place where two of them met.
                if people.contains(&peer(person, group.clone())) {
                    continue;
                }
                let message = (peer(person, chat), peer(person, row.get(1)?));
                note(person, MeetingKind::Group, &group, Some(message), row.get(2)?);
            }
            let mut rows = listed.query(params![person.service.0, person.remote])?;
            while let Some(row) = rows.next()? {
                note(person, MeetingKind::Group, &row.get::<_, String>(0)?, None, row.get(1)?);
            }
            let mut rows = recent.query(params![person.service.0, person.remote, SCANNED_MESSAGES])?;
            while let Some(row) = rows.next()? {
                let message = (peer(person, row.get(0)?), peer(person, row.get(1)?));
                let at_ms: i64 = row.get(2)?;
                // Only a peer is an identity: a hidden origin gives just a display name.
                let origin = row
                    .get::<_, Option<String>>(4)?
                    .and_then(|json| serde_json::from_str::<MessageExtras>(&json).ok()?.forwarded?.peer);
                if let Some(origin) = origin {
                    note(person, MeetingKind::Forward, &origin, Some(message.clone()), at_ms);
                    let origin = peer(person, origin);
                    if origin != *person && people.contains(&origin) {
                        note(&origin, MeetingKind::Forward, &origin.remote, None, at_ms);
                    }
                }
                for entity in entities::extract(&row.get::<_, String>(3)?) {
                    note(person, MeetingKind::Entity(entity.kind), &entity.value, Some(message.clone()), at_ms);
                }
            }
        }
        Ok(facts.into_values().filter(|sides| sides.len() > 1).flatten().collect())
    }

    /// What is known of a person, or of a chat (a negative id, as Telegram numbers them), since
    /// `since_ms`, oldest first.
    pub fn timeline(&self, who: &EntityId, since_ms: i64) -> Result<Vec<TimelineEvent>, StorageError> {
        let scope = if who.remote.starts_with('-') {
            // ';' follows ':': the chat and every topic of the forum. The outer range is for the index.
            "m.channel_service = ?1 AND m.channel_id >= ?2 AND m.channel_id < ?2 || ':topic;'
                AND (m.channel_id = ?2 OR m.channel_id >= ?2 || ':topic:')"
        } else {
            "m.service = ?1 AND m.author_id = ?2"
        };
        let mut events = Vec::new();
        for (kind, at, text, from, order) in [
            (TimelineKind::Message, "m.sent_at_ms", "m.body", "messages m", "m.rowid"),
            // CROSS JOIN: edits are few, so they go first and not every message of the person.
            (
                TimelineKind::Edit,
                "e.edited_at_ms",
                "e.body",
                "message_edits e CROSS JOIN messages m ON m.service = e.service AND m.id = e.message_id",
                "e.id",
            ),
            (TimelineKind::Deleted, "m.deleted_at_ms", "m.body", "messages m", "m.rowid"),
        ] {
            let mut statement = self.messages.prepare_cached(&format!(
                "SELECT {at}, substr({text}, 1, 200), m.channel_id, m.id FROM {from}
                 WHERE {scope} AND {at} >= ?3 ORDER BY {at} DESC, {order} DESC LIMIT ?4"
            ))?;
            let rows = statement.query_map(params![who.service.0, who.remote, since_ms, TIMELINE_EVENTS], |row| {
                Ok(TimelineEvent {
                    at_ms: row.get(0)?,
                    kind,
                    text: row.get(1)?,
                    message: Some((peer(who, row.get(2)?), peer(who, row.get(3)?))),
                })
            })?;
            let mut newest = rows.collect::<Result<Vec<_>, _>>()?;
            newest.reverse();
            events.append(&mut newest);
        }
        for event in self.person_events(who)?.into_iter().filter(|event| event.at_ms >= since_ms) {
            let what = match event.kind.as_str() {
                "name" => "Имя",
                "username" => "Имя пользователя",
                "bio" => "О себе",
                "photo" => "Сменилось фото",
                _ => continue,
            };
            let shown = |text: String| if text.is_empty() { "пусто".to_owned() } else { text };
            let text = match event.change() {
                Some((old, new)) if event.kind != "photo" => format!("{what}: {} → {}", shown(old), shown(new)),
                _ => what.to_owned(),
            };
            events.push(TimelineEvent { at_ms: event.at_ms, kind: TimelineKind::Profile, text, message: None });
        }
        // Stable: at the same moment a message stays before its edit and its deletion.
        events.sort_by_key(|event| event.at_ms);
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChatMessage, Forwarded, ServiceId, UnifiedMessage};

    fn id(remote: &str) -> EntityId {
        EntityId { service: ServiceId("telegram".into()), remote: remote.into() }
    }

    fn message(name: &str, chat: &str, author: &str, at: i64, body: &str) -> ChatMessage {
        ChatMessage::from(UnifiedMessage {
            id: id(name),
            channel: id(chat),
            author: id(author),
            sent_at_unix_ms: at,
            body: body.into(),
            attachments: Vec::new(),
        })
    }

    fn forward(mut row: ChatMessage, name: Option<&str>, peer: Option<&str>) -> ChatMessage {
        row.extras.forwarded = Some(Forwarded { name: name.map(Into::into), peer: peer.map(Into::into) });
        row
    }

    /// (value, person, message) of every meeting of this kind.
    fn shared(engine: &StorageEngine, people: &[EntityId], kind: MeetingKind) -> Vec<(String, String, Option<String>)> {
        let mut rows: Vec<_> = engine
            .intersections(people)
            .unwrap()
            .into_iter()
            .filter(|meeting| meeting.kind == kind)
            .map(|meeting| (meeting.value, meeting.person.remote, meeting.message.map(|(_, message)| message.remote)))
            .collect();
        rows.sort();
        rows
    }

    fn side(value: &str, person: &str, message: Option<&str>) -> (String, String, Option<String>) {
        (value.to_owned(), person.to_owned(), message.map(str::to_owned))
    }

    #[test]
    fn only_a_complete_list_marks_people_gone() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 64).unwrap();
        let group = id("-1");
        let rows = |engine: &StorageEngine| -> Vec<(String, i64, i64, Option<i64>)> {
            let mut read = engine
                .messages
                .prepare("SELECT user_id, first_ms, last_ms, gone_ms FROM group_members ORDER BY user_id, first_ms")
                .unwrap();
            let rows = read.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        engine.record_members(&group, &[id("1"), id("2")], true, 10).unwrap();
        engine.record_members(&group, &[id("1")], false, 20).unwrap();
        assert_eq!(rows(&engine), [("1".into(), 10, 20, None), ("2".into(), 10, 10, None)]);
        // A hidden list is not an empty group.
        engine.record_members(&group, &[], true, 30).unwrap();
        assert_eq!(rows(&engine)[0].3, None);
        engine.record_members(&group, &[id("1")], true, 40).unwrap();
        assert_eq!(rows(&engine), [("1".into(), 10, 40, None), ("2".into(), 10, 10, Some(40))]);
        // Back again: a new row, the old interval stays.
        engine.record_members(&group, &[id("2")], false, 50).unwrap();
        assert_eq!(rows(&engine)[1..], [("2".into(), 10, 10, Some(40)), ("2".into(), 50, 50, None)]);
    }

    #[test]
    fn intersections_need_two_people_of_one_service() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 64).unwrap();
        engine
            .save_chat_messages(&[
                message("a1", "-100", "1", 10, "a"),
                message("a2", "-100:topic:5", "1", 20, "a"),
                message("b1", "-100", "2", 5, "b"),
                message("a3", "-200", "1", 30, "alone"),
                // The private chat with 2, where 1 is the own account.
                message("a4", "2", "1", 40, "hi"),
                message("b2", "2", "2", 41, "hi"),
                forward(message("a5", "-300", "1", 50, "f"), None, Some("-9")),
                forward(message("b3", "-400", "2", 51, "f"), None, Some("-9")),
                forward(message("a6", "-300", "1", 52, "f"), None, Some("2")),
                forward(message("a7", "-300", "1", 53, "f"), Some("Ann"), None),
                forward(message("b4", "-400", "2", 54, "f"), Some("Ann"), None),
            ])
            .unwrap();
        engine.record_members(&id("-500"), &[id("1"), id("2"), id("3")], false, 60).unwrap();
        let people = [id("1"), id("2"), id("1")];
        assert_eq!(
            shared(&engine, &people, MeetingKind::Group),
            [
                side("-100", "1", Some("a2")),
                side("-100", "2", Some("b1")),
                side("-500", "1", None),
                side("-500", "2", None),
            ]
        );
        assert_eq!(
            shared(&engine, &people, MeetingKind::Forward),
            [
                side("-9", "1", Some("a5")),
                side("-9", "2", Some("b3")),
                side("2", "1", Some("a6")),
                side("2", "2", None),
            ]
        );
        assert!(engine.intersections(&[id("1"), id("1")]).unwrap().is_empty());

        // The same ids in another service are other people and other chats.
        let mut foreign = message("d1", "-100", "2", 5, "b");
        let discord = ServiceId("discord".into());
        for part in [&mut foreign.message.id, &mut foreign.message.channel, &mut foreign.message.author] {
            part.service = discord.clone();
        }
        engine.save_chat_message(&foreign).unwrap();
        let stranger = EntityId { service: discord, remote: "2".into() };
        assert!(engine.intersections(&[id("1"), stranger]).unwrap().is_empty());
    }

    #[test]
    fn shared_entities_carry_their_newest_message() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        engine
            .save_chat_messages(&[
                message("a1", "-1", "1", 10, "write to someone@example.com"),
                message("a2", "-1", "1", 20, "again someone@example.com"),
                message("b1", "-2", "2", 5, "someone@example.com or other@example.com"),
            ])
            .unwrap();
        assert_eq!(
            shared(&engine, &[id("1"), id("2")], MeetingKind::Entity(entities::Kind::Email)),
            [side("someone@example.com", "1", Some("a2")), side("someone@example.com", "2", Some("b1"))]
        );
    }

    #[test]
    fn timeline_is_ordered_and_starts_at_since() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = message("m1", "-1", "1", 10, "first");
        engine.save_chat_message(&row).unwrap();
        row.message.body = "second".into();
        row.edited_at_ms = Some(30);
        engine.save_chat_message(&row).unwrap();
        engine.mark_message_deleted(&row.message.id, 30).unwrap();
        engine.save_chat_message(&message("m2", "-1:topic:7", "1", 20, "topic")).unwrap();
        engine.save_chat_message(&message("m3", "-1", "2", 25, "other")).unwrap();
        engine.save_chat_message(&message("m4", "-10", "2", 26, "elsewhere")).unwrap();
        engine.record_profile(&id("1"), "name", "Ann", 1).unwrap();
        engine.record_profile(&id("1"), "name", "", 28).unwrap();
        let seen = |who: &str, since| -> Vec<(i64, TimelineKind, String)> {
            let events = engine.timeline(&id(who), since).unwrap();
            events.into_iter().map(|event| (event.at_ms, event.kind, event.text)).collect()
        };
        let person = [
            (10, TimelineKind::Message, "second".to_owned()),
            (20, TimelineKind::Message, "topic".into()),
            (28, TimelineKind::Profile, "Имя: Ann → пусто".into()),
            (30, TimelineKind::Edit, "first".into()),
            (30, TimelineKind::Deleted, "second".into()),
        ];
        assert_eq!(seen("1", 0), person);
        assert_eq!(seen("1", 20), person[1..]);
        assert_eq!(seen("-1", 11).iter().map(|event| event.0).collect::<Vec<_>>(), [20, 25, 30, 30]);
        assert_eq!(engine.timeline(&id("-1"), 20).unwrap()[0].message, Some((id("-1:topic:7"), id("m2"))));
    }
}
