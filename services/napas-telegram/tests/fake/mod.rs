//! A Telegram server for tests: real MTProto over loopback, one small made-up account behind it.
//! Nothing here reaches the internet; the session file points every datacenter at this process.
#![allow(dead_code)]

use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{Arc, Mutex},
};

use grammers_crypto::aes::{ige_decrypt, ige_encrypt};
use grammers_tl_types::{self as tl, Deserializable};
use sha2::{Digest, Sha256};

pub const ME: i64 = 1;
pub const FRIEND: i64 = 2;
pub const BOT: i64 = 3;
pub const GROUP: i64 = 10;
pub const FORUM: i64 = 20;
pub const NEWS: i64 = 30;
pub const TOPIC: i32 = 50;
const KEY: [u8; 256] = [7; 256];
const TRUE: u32 = 0x997275b5;
const FALSE: u32 = 0xbc799737;

/// One serialized TL value: a constructor and its fields in schema order.
#[derive(Clone, Default)]
pub struct T(Vec<u8>);

pub fn t(constructor: u32) -> T {
    T(constructor.to_le_bytes().to_vec())
}

impl T {
    /// An int, or a set of flag bits.
    pub fn i(mut self, value: i32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    pub fn ints(self, value: i32, count: usize) -> Self {
        (0..count).fold(self, |t, _| t.i(value))
    }
    pub fn l(mut self, value: i64) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    pub fn d(self, value: f64) -> Self {
        self.l(value.to_bits() as i64)
    }
    pub fn s(self, value: &str) -> Self {
        self.b(value.as_bytes())
    }
    pub fn b(mut self, value: &[u8]) -> Self {
        let start = self.0.len();
        if value.len() < 254 {
            self.0.push(value.len() as u8);
        } else {
            self.0.push(254);
            self.0.extend(&(value.len() as u32).to_le_bytes()[..3]);
        }
        self.0.extend(value);
        while !(self.0.len() - start).is_multiple_of(4) {
            self.0.push(0);
        }
        self
    }
    pub fn t(mut self, value: T) -> Self {
        self.0.extend(value.0);
        self
    }
    pub fn v(mut self, values: impl IntoIterator<Item = T>) -> Self {
        let values: Vec<_> = values.into_iter().collect();
        self = self.t(t(0x1cb5c415).i(values.len() as i32));
        values.into_iter().fold(self, T::t)
    }
    /// `count` empty vectors in a row.
    pub fn none(self, count: usize) -> Self {
        (0..count).fold(self, |t, _| t.v([]))
    }
}

fn flags(bits: &[u32]) -> i32 {
    bits.iter().fold(0u32, |all, bit| all | 1 << bit) as i32
}

pub fn now() -> i32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i32
}

pub fn yes() -> T {
    t(TRUE)
}

pub fn person(id: i64) -> T {
    t(0x59511722).l(id)
}

pub fn channel(id: i64) -> T {
    t(0xa2a5371e).l(id)
}

pub fn user(id: i64) -> T {
    let user = |bits: &[u32]| t(0xb1b8cc83).i(flags(bits)).i(0).l(id).l(id + 1000);
    match id {
        ME => user(&[0, 1, 4, 6, 10]).s("Я").s("380000000000").t(t(0xedb93949).i(now() + 300)),
        BOT => user(&[0, 1, 3, 14]).s("Бот").s("gif").i(1),
        _ => user(&[0, 1, 2, 3, 4, 5, 6, 11, 12])
            .s("Оля")
            .s("Коваль")
            .s("olya")
            .s("380501234567")
            .t(t(0x82d1f706).i(0).l(900).i(2))
            .t(t(0x008c703f).i(now() - 60)),
    }
}

pub fn users() -> Vec<T> {
    vec![user(ME), user(FRIEND), user(BOT)]
}

fn all_rights() -> T {
    t(0x5fb224d5).i(flags(&[0, 1, 2, 3, 4, 5, 7, 9]))
}

pub fn chat(id: i64) -> T {
    let photo = t(0x37c1011c);
    let channel = |bits: &[u32]| t(0x7ad15240).i(flags(bits)).i(0).l(id).l(id + 1000);
    match id {
        GROUP => t(0x41cbf256).i(flags(&[0])).l(id).s("Группа").t(photo).i(2).i(now()).i(1),
        FORUM => channel(&[0, 8, 13, 14, 17, 30]).s("Форум").t(photo).i(now()).t(all_rights()).i(3),
        _ => channel(&[5, 6, 13, 14, 17]).s("Новости").s("news").t(photo).i(now()).t(all_rights()).i(5000),
    }
}

pub fn chats() -> Vec<T> {
    vec![chat(GROUP), chat(FORUM), chat(NEWS)]
}

pub fn notify(mute_until: i32) -> T {
    t(0x99622c0c).i(flags(&[0, 2])).t(yes()).i(mute_until)
}

fn sizes() -> Vec<T> {
    vec![
        t(0xe0b0bc2e).s("i").b(&[1, 8, 8, 0, 0]),
        t(0x75c78e60).s("m").i(320).i(240).i(4),
        t(0x75c78e60).s("x").i(800).i(600).i(4),
    ]
}

pub fn photo(id: i64) -> T {
    t(0xfb197a65).i(0).l(id).l(1).b(b"ref").i(now()).v(sizes()).i(2)
}

pub fn document(id: i64, mime: &str, size: i64, attributes: Vec<T>) -> T {
    t(0x8fd4c4d8).i(0).l(id).l(1).b(b"ref").i(now()).s(mime).l(size).i(2).v(attributes)
}

fn file_name(name: &str) -> T {
    t(0x15590068).s(name)
}

fn video(round: bool) -> T {
    t(0x43c57c48).i(round as i32).d(3.0).i(240).i(240)
}

pub fn sticker(id: i64) -> T {
    let set = t(0x9de7a269).l(70).l(1);
    let attribute = t(0x6319d612).i(0).s("😀").t(set);
    document(id, "image/webp", 4, vec![t(0x6c37c15c).i(512).i(512), attribute, file_name("sticker.webp")])
}

fn custom_emoji(id: i64) -> T {
    let attribute = t(0xfd149899).i(0).s("😀").t(t(0x9de7a269).l(70).l(1));
    document(id, "image/webp", 4, vec![t(0x6c37c15c).i(100).i(100), attribute, file_name("sticker.webp")])
}

pub fn gif(id: i64) -> T {
    document(id, "video/mp4", 4, vec![t(0x11b58939), video(false), file_name("cat.mp4")])
}

fn with_document(document: T) -> T {
    t(0x52d8ccd9).i(1).t(document)
}

fn words(text: &str) -> T {
    t(0x751f3146).s(text).v([])
}

/// A photo with a caption and a video.
fn stories() -> Vec<T> {
    let story = |id, bits: &[u32]| t(0x16a4b93c).i(flags(bits)).i(id).i(now()).i(now() + 3600);
    let video = with_document(document(921, "video/mp4", 4, vec![video(false), file_name("story.mp4")]));
    vec![story(1, &[0]).s("на море").t(t(0xe216eb63).i(1).t(photo(920))), story(2, &[]).t(video)]
}

fn poll() -> T {
    let answer = |text: &str, option: u8| t(0x4b7d786a).i(0).t(words(text)).b(&[option]);
    let voters = |option: u8, chosen: i32| t(0x3645230a).i(chosen | 4).b(&[option]).i(1).v([]);
    t(0x773f4e66)
        .i(0)
        .t(t(0x966e2dbf).l(80).i(flags(&[2])).t(words("Чай?")).v([answer("Да", 0), answer("Нет", 1)]).l(0))
        .t(t(0xba7bb15e).i(flags(&[1, 2])).v([voters(0, 1), voters(1, 0)]).i(2))
}

fn web_page() -> T {
    let page = t(0xe89c45b2).i(flags(&[1, 2, 3, 4])).l(90).s("https://example.com/").s("example.com").i(0);
    t(0xddf10c3b).i(0).t(page.s("Example").s("Заголовок").s("Описание").t(photo(901)))
}

/// `message` of `peer`: the fields named in `bits` follow in `tail`, in schema order.
fn raw_message(id: i32, from: i64, peer: T, bits: &[u32], reply: Option<i32>, text: &str, tail: T) -> T {
    let mut all = vec![8];
    all.extend(bits);
    if from == ME {
        all.push(1);
    }
    if reply.is_some() {
        all.push(3);
    }
    let mut message = t(0x7600b9d3).i(flags(&all)).i(0).i(id).t(person(from)).t(peer);
    if let Some(reply) = reply {
        message = message.t(t(0xddb5ab75).i(flags(&[4])).i(reply));
    }
    message.i(now() - 1000 + id).s(text).t(tail)
}

pub fn message(id: i32, from: i64, peer: T, text: &str) -> T {
    raw_message(id, from, peer, &[], None, text, T::default())
}

pub fn keyboard_message(id: i32, peer: T, text: &str, keyboard: T) -> T {
    raw_message(id, FRIEND, peer, &[6], None, text, keyboard)
}

/// Every kind of content the client draws, newest last.
pub fn history(peer: impl Fn() -> T) -> Vec<(i32, T)> {
    let media = |id, media: T| (id, raw_message(id, FRIEND, peer(), &[9], None, "", media));
    let bold = t(0xbd610bc9).i(0).i(6);
    let reactions = t(0x0a339f0b)
        .i(0)
        .v([t(0xa3d1cb80).i(1).i(0).t(t(0x1b2286b8).s("👍")).i(2), t(0xa3d1cb80).i(0).t(t(0x1b2286b8).s("❤")).i(1), t(0xa3d1cb80).i(0).t(t(0x8935fc73).l(913)).i(2)]);
    let more = t(0x2955bc38).i(0).b(b"more");
    let buttons = [t(0x11c1a322).i(0).s("Ещё").t(more)];
    let voice = t(0x9852f9c6).i(flags(&[2, 10])).i(3).b(&[1, 2, 3]);
    vec![
        (101, raw_message(101, FRIEND, peer(), &[7, 20], None, "Привет из теста", T::default().v([bold]).t(reactions))),
        (102, message(102, ME, peer(), "ответ с поиском")),
        media(103, t(0xe216eb63).i(1).t(photo(902))),
        media(104, with_document(document(903, "text/plain", 4, vec![file_name("notes.txt")]))),
        media(105, with_document(document(904, "audio/ogg", 4, vec![voice, file_name("voice.ogg")]))),
        media(106, with_document(document(905, "video/mp4", 4, vec![video(false), file_name("clip.mp4")]))),
        media(107, poll()),
        media(108, web_page()),
        media(109, with_document(sticker(906))),
        media(110, with_document(gif(907))),
        (
            111,
            raw_message(111, FRIEND, peer(), &[6], None, "Кнопки", t(0xb2b15770).i(0).v([t(0x19420af6).v(buttons)])),
        ),
        (112, raw_message(112, FRIEND, peer(), &[], Some(101), "это ответ", T::default())),
    ]
}

fn dialog(peer: T, top: i32, unread: i32) -> T {
    t(0xfc89f7f3).i(0).t(peer).i(top).i(100).i(102).i(unread).ints(0, 3).t(notify(0))
}

/// Which chat an `inputPeer` in a request means.
fn peer_of(peer: &tl::enums::InputPeer) -> T {
    use tl::enums::InputPeer as P;
    match peer {
        P::Channel(peer) => channel(peer.channel_id),
        P::Chat(peer) => t(0x36c6019a).l(peer.chat_id),
        P::User(peer) => person(peer.user_id),
        _ => person(ME),
    }
}

fn page(peer: impl Fn() -> T, before: i32) -> T {
    let mut rows = history(peer);
    rows.retain(|(id, _)| before == 0 || *id < before);
    rows.reverse();
    messages(rows.into_iter().map(|(_, row)| row).collect())
}

pub fn messages(rows: Vec<T>) -> T {
    t(0x1d73e7ea).v(rows).none(1).v(chats()).v(users())
}

pub fn updates(updates: Vec<T>) -> T {
    t(0x74ae4240).v(updates).v(users()).v(chats()).i(now()).i(0)
}

/// What Telegram answers to anything sent: the new IDs, then the messages.
fn sent(shared: &Shared, peer: &tl::enums::InputPeer, random: &[i64], text: &str) -> T {
    let mut all = Vec::new();
    let mut known = shared.sent.lock().unwrap();
    for random in random {
        let id = 200 + known.len() as i32;
        known.insert(id, message(id, ME, peer_of(peer), text));
        all.push(t(0x4e90bfd6).i(id).l(*random));
        let kind = if matches!(peer, tl::enums::InputPeer::Channel(_)) { 0x62ba04d9 } else { 0x1f2b0afd };
        all.push(t(kind).t(message(id, ME, peer_of(peer), text)).i(1).i(1));
    }
    updates(all)
}

fn affected() -> T {
    t(0x84d19185).i(1).i(0)
}

fn sticker_set() -> T {
    t(0x2dd14edc).i(0).l(70).l(1).s("Коты").s("cats").i(1).i(0)
}

fn topic(id: i32, title: &str) -> T {
    let read = t(0xfcdad815).i(0).i(id).i(now()).t(channel(FORUM)).s(title).i(0).i(112).i(100).i(100).i(2);
    read.ints(0, 3).t(person(ME)).t(notify(0))
}

fn folder(id: i32, title: &str) -> T {
    let friend = || t(0xdde8a54c).l(FRIEND).l(FRIEND + 1000);
    t(0xaa472651).i(flags(&[0])).i(id).t(words(title)).v([friend()]).v([friend()]).v([])
}

fn login() -> T {
    t(0x2ea2c0d4).i(0).t(user(ME))
}

/// The answer to `name`; `None` for a method this server does not know.
fn answer(name: &str, body: &[u8], shared: &Shared) -> Option<T> {
    macro_rules! ask {
        ($($path:ident)::+) => { tl::functions::$($path)::+::from_bytes(&body[4..]).unwrap() };
    }
    let state = || t(0xa56c2a3e).i(1).i(0).i(now()).i(1).i(0);
    Some(match name {
        "help.getConfig" => t(0xcc1a241e)
            .i(0)
            .i(now())
            .i(now() + 3600)
            .t(t(FALSE))
            .i(2)
            .v([])
            .s("")
            .ints(1000, 21)
            .s("https://t.me/")
            .i(1024)
            .i(4096)
            .i(2),
        "users.getUsers" => T::default().v(if ask!(users::GetUsers).id.contains(&tl::enums::InputUser::UserSelf) {
            vec![user(ME)]
        } else {
            vec![user(FRIEND)]
        }),
        "updates.getState" => state(),
        "updates.getDifference" => t(0x5d75a138).i(now()).i(1),
        "updates.getChannelDifference" => t(0x3e11affb).i(1).i(1),
        "messages.getDialogs" => {
            let last = |peer: T| message(112, FRIEND, peer, "последнее");
            let peers = || [person(FRIEND), t(0x36c6019a).l(GROUP), channel(FORUM), channel(NEWS), person(BOT)];
            t(0x15ba6c40)
                .v(peers().into_iter().enumerate().map(|(n, peer)| dialog(peer, 112, n as i32)))
                .v(peers().into_iter().map(last))
                .v(chats())
                .v(users())
        }
        "messages.getDialogFilters" => t(0x2ad93719).i(0).v([t(0x363293ae), folder(2, "Свои"), folder(3, "Работа")]),
        "messages.getAllDrafts" => updates(vec![
            t(0xedfc111e).i(0).t(person(FRIEND)).t(t(0x60fe3294).i(0).s("облачный черновик").i(now())),
        ]),
        "messages.getHistory" => {
            let ask = ask!(messages::GetHistory);
            page(|| peer_of(&ask.peer), ask.offset_id)
        }
        "messages.getReplies" => {
            let ask = ask!(messages::GetReplies);
            page(|| peer_of(&ask.peer), ask.offset_id)
        }
        "messages.search" => {
            let ask = ask!(messages::Search);
            page(|| peer_of(&ask.peer), ask.offset_id)
        }
        "messages.searchGlobal" => page(|| person(FRIEND), 0),
        "messages.getScheduledHistory" => messages(vec![]),
        "messages.getMessages" | "channels.getMessages" => {
            let (ids, peer) = if name == "messages.getMessages" {
                (ask!(messages::GetMessages).id, person(FRIEND))
            } else {
                let ask = ask!(channels::GetMessages);
                let tl::enums::InputChannel::Channel(at) = ask.channel else { panic!("a known channel") };
                (ask.id, channel(at.channel_id))
            };
            let wanted = |id: i32| {
                ids.iter().any(|ask| match ask {
                    tl::enums::InputMessage::Id(ask) => ask.id == id,
                    // The only reply in the fixture answers the first message.
                    tl::enums::InputMessage::ReplyTo(_) => id == 101,
                    _ => id == 102,
                })
            };
            let mut rows = history(|| peer.clone());
            rows.extend(shared.sent.lock().unwrap().iter().map(|(id, row)| (*id, row.clone())));
            messages(rows.into_iter().filter(|(id, _)| wanted(*id)).map(|(_, row)| row).collect())
        }
        "messages.getDiscussionMessage" => t(0xa6341782)
            .i(flags(&[0, 1]))
            .v([message(60, FRIEND, channel(FORUM), "пост")])
            .i(112)
            .i(100)
            .i(3)
            .v(chats())
            .v(users()),
        "messages.sendMessage" => {
            let ask = ask!(messages::SendMessage);
            sent(shared, &ask.peer, &[ask.random_id], &ask.message)
        }
        "messages.sendMedia" => {
            let ask = ask!(messages::SendMedia);
            sent(shared, &ask.peer, &[ask.random_id], &ask.message)
        }
        "messages.sendMultiMedia" => {
            let ask = ask!(messages::SendMultiMedia);
            let ids: Vec<_> = ask
                .multi_media
                .iter()
                .map(|tl::enums::InputSingleMedia::Media(one)| one.random_id)
                .collect();
            sent(shared, &ask.peer, &ids, "")
        }
        "messages.forwardMessages" => {
            let ask = ask!(messages::ForwardMessages);
            sent(shared, &ask.to_peer, &ask.random_id, "переслано")
        }
        "messages.uploadMedia" => t(0xe216eb63).i(1).t(photo(908)),
        "messages.sendInlineBotResult" => updates(vec![]),
        "messages.sendVote" => {
            let ask = ask!(messages::SendVote);
            updates(vec![t(0xe40370a3).t(history(|| peer_of(&ask.peer)).swap_remove(6).1).i(1).i(0)])
        }
        "messages.createForumTopic" => {
            let action = t(0x0d999256).i(0).s("Новая").i(0);
            let service = t(0x7a800e0a).i(flags(&[8])).i(TOPIC).t(person(ME)).t(channel(FORUM)).i(now()).t(action);
            updates(vec![t(0x62ba04d9).t(service).i(1).i(1)])
        }
        "messages.createChat" => t(0x7f5defa6).t(updates(vec![])).v([]),
        "messages.editMessage"
        | "messages.sendReaction"
        | "messages.updatePinnedMessage"
        | "messages.deleteChatUser"
        | "channels.createChannel"
        | "channels.leaveChannel"
        | "channels.deleteHistory"
        | "channels.editBanned"
        | "channels.editAdmin"
        | "contacts.addContact"
        | "contacts.deleteContacts"
        | "folders.editPeerFolders" => updates(vec![]),
        "channels.joinChannel" | "messages.importChatInvite" => t(0x445663a7).t(updates(vec![])),
        "messages.readHistory" | "messages.deleteMessages" | "channels.deleteMessages" => affected(),
        "messages.deleteHistory" | "messages.unpinAllMessages" | "messages.readMentions" => {
            t(0xb45c69d1).i(1).i(0).i(0)
        }
        "messages.getForumTopics" | "messages.getForumTopicsByID" => {
            t(0x367617d3).i(0).i(2).v([topic(1, "General"), topic(TOPIC, "Разное")]).v(
                history(|| channel(FORUM)).into_iter().map(|(_, row)| row),
            ).v(chats()).v(users()).i(1)
        }
        "messages.translateText" => t(0x33db32f8).v([words("переклад")]),
        "messages.getBotCallbackAnswer" => t(0x36585ea4).i(1).s("готово").i(0),
        "messages.getInlineBotResults" => {
            let text = |text: &str| t(0x8c7f65e2).i(0).s(text);
            let one = |id: &str, title: &str| {
                t(0x11965f3a).i(flags(&[1, 2])).s(id).s("article").s(title).s("описание").t(text(title))
            };
            t(0xe021f2f6).i(0).l(77).v([one("a", "Первый"), one("b", "Второй")]).i(0).v(users())
        }
        "messages.getAllStickers" => t(0xcdbbcebb).l(1).v([sticker_set()]),
        "messages.getStickerSet" => t(0x6e153f16)
            .t(sticker_set())
            .v([t(0x12b299d4).s("😀").v([]).t(T::default())])
            .v([])
            .v([sticker(910)]),
        "messages.getStickers" => t(0x30a6ec7e).l(1).v([sticker(911)]),
        "messages.getSavedGifs" => t(0x84a02a0d).l(1).v([gif(912)]),
        "messages.getCustomEmojiDocuments" => T::default().v([custom_emoji(913)]),
        "messages.checkChatInvite" => t(0x5c9d3702).i(0).s("Закрытый").t(t(0x2331b22d).l(0)).i(4).i(0),
        "messages.getFullChat" => {
            let member = |id: i64| t(0x38e79fde).i(0).l(id).l(ME).i(now());
            let people = t(0x3cbc93f8).l(GROUP).v([t(0xe1f867b8).i(0).l(ME), member(FRIEND)]).i(1);
            t(0xe5d7d19c).t(t(0x2633421b).i(0).l(GROUP).s("о группе").t(people).t(notify(0))).v(chats()).v(users())
        }
        "channels.getFullChannel" => {
            let full = t(0xc4c4dd40).i(flags(&[0, 1, 13])).i(0).l(NEWS).s("о канале").i(5000).i(3).i(42);
            let full = full.ints(100, 2).i(0).t(t(0x2331b22d).l(0)).t(notify(0)).v([]).i(1);
            t(0xe5d7d19c).t(full).v(chats()).v(users())
        }
        "channels.getParticipants" => {
            let creator = t(0x2fe601d3).i(0).l(ME).t(all_rights());
            t(0x9ab0feaf).i(1).v([creator]).v(chats()).v(users())
        }
        "channels.getParticipant" => t(0xdfb80317).t(t(0x2fe601d3).i(0).l(ME).t(all_rights())).v(chats()).v(users()),
        "users.getFullUser" => {
            let settings = t(0xf47741f7).i(0);
            let full = t(0xb90c2afd).i(flags(&[1, 25])).i(flags(&[5])).l(FRIEND).s("о себе").t(settings);
            // The second story comes as a bare id.
            let bare = t(0xffadc913).i(0).i(2).i(now()).i(now() + 3600);
            let stories = t(0x9a35e999).i(0).t(person(FRIEND)).v([stories().remove(0), bare]);
            let full = full.t(notify(0)).i(1).t(stories).t(t(0x6c8e1e06).i(flags(&[0])).i(2).i(11).i(2000));
            t(0x3b6d152e).t(full).v(chats()).v(users())
        }
        "stories.getAllStories" => {
            let theirs = t(0x9a35e999).i(0).t(person(FRIEND)).v(stories());
            t(0x6efc5e81).i(0).i(1).s("state").v([theirs]).v(chats()).v(users()).t(t(0x712e27fd).i(0))
        }
        "stories.getPeerStories" => {
            // The first one is already seen.
            let theirs = t(0x9a35e999).i(1).t(person(FRIEND)).i(1).v(stories());
            t(0xcae68768).t(theirs).v(chats()).v(users())
        }
        "messages.getSearchCounters" => {
            let count = |filter: u32, count: i32| t(0xe844ebff).i(0).t(t(filter)).i(count);
            t(0x1cb5c415).i(2).t(count(0x9609a51c, 3)).t(count(0x7ef0dd87, 21))
        }
        "stories.readStories" => t(0x1cb5c415).i(0),
        "stories.getStoriesByID" => t(0x63c3dd0a).i(0).i(2).v(stories()).v(chats()).v(users()),
        "photos.getUserPhotos" => t(0x8dca6aa5).v([photo(914), photo(915)]).v(users()),
        "photos.uploadProfilePhoto" | "photos.updateProfilePhoto" => t(0x20212ca8).t(photo(916)).v(users()),
        "contacts.getContacts" => t(0xeae87e42).v([t(0x145ade0b).l(FRIEND).t(yes())]).i(0).v([user(FRIEND)]),
        "contacts.search" => t(0xb3134d9d).v([person(FRIEND)]).v([channel(NEWS)]).v(chats()).v(users()),
        "contacts.resolveUsername" => match ask!(contacts::ResolveUsername).username.as_str() {
            "gif" => t(0x7f077ad9).t(person(BOT)).v(chats()).v(users()),
            "news" => t(0x7f077ad9).t(channel(NEWS)).v(chats()).v(users()),
            "olya" => t(0x7f077ad9).t(person(FRIEND)).v(chats()).v(users()),
            _ => return Some(refusal(400, "USERNAME_NOT_OCCUPIED")),
        },
        "account.getNotifySettings" => notify(0),
        "account.getPrivacy" | "account.setPrivacy" => t(0x50a04e45).v([t(0x65427b82)]).v([]).v([]),
        "account.updateProfile" | "account.updateUsername" => user(ME),
        "account.getAuthorizations" => {
            let one = |bits: &[u32], hash: i64| {
                let app = t(0xad01d61d).i(flags(bits)).l(hash).s("ПК").s("Windows").s("10").i(1).s("Napas").s("1");
                app.i(now()).i(now()).s("127.0.0.1").s("UA").s("")
            };
            t(0x4bff8ea0).i(180).v([one(&[0], 0), one(&[], 55)])
        }
        "auth.sendCode" => t(0x5e002502).i(0).t(t(0x3dbb5986).i(5)).s("hash"),
        "auth.signIn" => login(),
        "auth.exportLoginToken" => t(0x629f1980).i(now() + 30).b(b"token"),
        "auth.exportAuthorization" => t(0xb434e2b8).l(ME).b(b"moved"),
        "auth.importAuthorization" => login(),
        "auth.logOut" => t(0xc3a2835f).i(0),
        "upload.getFile" => t(0x096a18d5).t(t(0x007efe0e)).i(0).b(if ask!(upload::GetFile).offset == 0 { b"DATA" } else { b"" }),
        "upload.saveFilePart"
        | "upload.saveBigFilePart"
        | "messages.setTyping"
        | "messages.saveDraft"
        | "messages.toggleDialogPin"
        | "messages.markDialogUnread"
        | "messages.updateDialogFilter"
        | "messages.updateDialogFiltersOrder"
        | "messages.readDiscussion"
        | "channels.readHistory"
        | "account.updateNotifySettings"
        | "account.updateStatus"
        | "account.resetAuthorization" => yes(),
        _ => return None,
    })
}

/// What the server says instead of an answer.
pub fn refusal(code: i32, text: &str) -> T {
    t(0x2144ca19).i(code).s(text)
}

struct Peer {
    stream: TcpStream,
    key_id: [u8; 8],
    session: i64,
    frames: i32,
    messages: i64,
}

impl Peer {
    fn send(&mut self, body: &T) {
        self.messages += 1;
        // Server message IDs are odd and grow with time.
        let id = ((now() as i64) << 32) + self.messages * 4 + 1;
        let mut plain = T::default().l(0).l(self.session).l(id).i(self.messages as i32 * 2 + 1);
        plain = plain.i(body.0.len() as i32).t(body.clone());
        let padding = 12 + (16 - (plain.0.len() + 12) % 16) % 16;
        plain.0.resize(plain.0.len() + padding, 0);
        let digest = Sha256::new().chain_update(&KEY[96..128]).chain_update(&plain.0).finalize();
        let (key, iv) = keys(&digest[8..24], 8);
        ige_encrypt(&mut plain.0, &key, &iv);
        let mut frame = T::default().i((plain.0.len() + 24 + 12) as i32).i(self.frames);
        self.frames += 1;
        frame.0.extend(self.key_id);
        frame.0.extend(&digest[8..24]);
        frame.0.extend(plain.0);
        let crc = crc32(&frame.0);
        frame.0.extend(crc.to_le_bytes());
        let _ = self.stream.write_all(&frame.0);
    }
}

fn keys(msg_key: &[u8], x: usize) -> ([u8; 32], [u8; 32]) {
    let a = Sha256::new().chain_update(msg_key).chain_update(&KEY[x..x + 36]).finalize();
    let b = Sha256::new().chain_update(&KEY[x + 40..x + 76]).chain_update(msg_key).finalize();
    let mix = |a: &[u8], b: &[u8]| [&a[..8], &b[8..24], &a[24..32]].concat().try_into().unwrap();
    (mix(&a, &b), mix(&b, &a))
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| (crc >> 1) ^ (0xedb88320 & (crc & 1).wrapping_neg()))
    })
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[derive(Default)]
struct Shared {
    log: Mutex<Vec<(&'static str, Vec<u8>)>>,
    /// What the client sent, by message ID: it asks for the finished message afterwards.
    sent: Mutex<BTreeMap<i32, T>>,
    instead: Mutex<HashMap<&'static str, T>>,
    peers: Mutex<Vec<Arc<Mutex<Peer>>>>,
}

#[derive(Clone)]
pub struct Fake {
    port: u16,
    shared: Arc<Shared>,
}

impl Fake {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let fake = Self { port: listener.local_addr().unwrap().port(), shared: Default::default() };
        let shared = fake.shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || serve(stream, &shared));
            }
        });
        fake
    }

    /// Writes a signed-in session of this server's account into `profile`.
    pub fn sign_in(&self, profile: &Path) {
        let key = "07".repeat(256);
        let port = self.port;
        let dcs: Vec<_> = (1..=5)
            .map(|id| {
                format!(r#""{id}":{{"id":{id},"ipv4":"127.0.0.1:{port}","ipv6":"[::1]:{port}","auth_key":"{key}"}}"#)
            })
            .collect();
        let updates = format!(r#"{{"pts":1,"qts":0,"date":{},"seq":1,"channels":[]}}"#, now());
        let state = format!(
            r#"{{"version":1,"api_id":1,"home_dc":2,"dc_options":{{{}}},"peers":{{}},"updates":{updates}}}"#,
            dcs.join(",")
        );
        std::fs::create_dir_all(profile).unwrap();
        std::fs::write(profile.join("telegram.session"), state).unwrap();
    }

    /// From now on `method` gets this answer.
    pub fn answer(&self, method: &'static str, reply: T) {
        self.shared.instead.lock().unwrap().insert(method, reply);
    }

    pub fn refuse(&self, method: &'static str, code: i32, text: &str) {
        self.answer(method, refusal(code, text));
    }

    /// Back to the usual answer.
    pub fn restore(&self, method: &str) {
        self.shared.instead.lock().unwrap().remove(method);
    }

    /// How many times `method` was called.
    pub fn calls(&self, method: &str) -> usize {
        self.shared.log.lock().unwrap().iter().filter(|(name, _)| *name == method).count()
    }

    /// What the last call of `method` asked for.
    pub fn last<R: Deserializable>(&self, method: &str) -> R {
        let log = self.shared.log.lock().unwrap();
        let (_, body) = log.iter().rev().find(|(name, _)| *name == method).expect("the method was called");
        R::from_bytes(body).unwrap()
    }

    /// Sends an update nobody asked for, as Telegram does for events in chats.
    pub fn push(&self, update: T) {
        for peer in self.shared.peers.lock().unwrap().iter() {
            peer.lock().unwrap().send(&t(0x78d4dec1).t(update.clone()).i(now()));
        }
    }
}

fn serve(mut stream: TcpStream, shared: &Shared) {
    let mut peer: Option<Arc<Mutex<Peer>>> = None;
    loop {
        let mut head = [0; 8];
        if stream.read_exact(&mut head).is_err() {
            return;
        }
        let mut rest = vec![0; number(&head, 0) as usize - 8];
        if stream.read_exact(&mut rest).is_err() {
            return;
        }
        let (key, iv) = keys(&rest[8..24], 0);
        let end = rest.len() - 4;
        let plain = &mut rest[24..end];
        ige_decrypt(plain, &key, &iv);
        let session = i64::from_le_bytes(plain[8..16].try_into().unwrap());
        let plain = plain.to_vec();
        let peer = peer.get_or_insert_with(|| {
            let peer = Arc::new(Mutex::new(Peer {
                stream: stream.try_clone().unwrap(),
                key_id: rest[..8].try_into().unwrap(),
                session,
                frames: 0,
                messages: 0,
            }));
            shared.peers.lock().unwrap().push(peer.clone());
            peer
        });
        let length = number(&plain, 28) as usize;
        handle(&plain[16..24], &plain[32..32 + length], shared, peer);
    }
}

fn handle(id: &[u8], body: &[u8], shared: &Shared, peer: &Mutex<Peer>) {
    match number(body, 0) {
        // msg_container
        0x73f1f8dc => {
            let mut at = 8;
            for _ in 0..number(body, 4) {
                let length = number(body, at + 12) as usize;
                handle(&body[at..at + 8], &body[at + 16..at + 16 + length], shared, peer);
                at += 16 + length;
            }
        }
        // gzip_packed
        0x3072cfa1 => {
            let packed = Vec::<u8>::from_bytes(&body[4..]).unwrap();
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(&*packed).read_to_end(&mut plain).unwrap();
            handle(id, &plain, shared, peer);
        }
        // msgs_ack and pings of the connection itself
        0x62d6b459 => {}
        0x7abe77ec | 0xf3427b8c => {
            let mut pong = t(0x347773c5);
            pong.0.extend(id);
            pong.0.extend(&body[4..12]);
            peer.lock().unwrap().send(&pong);
        }
        constructor => {
            // The first call of a connection comes wrapped; only help.getConfig does.
            let name = if constructor == 0xda9b0d0d { "help.getConfig" } else { tl::name_for_id(constructor) };
            shared.log.lock().unwrap().push((name, body[4..].to_vec()));
            let instead = shared.instead.lock().unwrap().get(name).cloned();
            let reply = instead.or_else(|| answer(name, body, shared)).unwrap_or_else(|| {
                eprintln!("fake Telegram does not know {name}");
                refusal(400, "METHOD_UNKNOWN_HERE")
            });
            let mut result = t(0xf35c6d01);
            result.0.extend(id);
            peer.lock().unwrap().send(&result.t(reply));
        }
    }
}
