use std::io::Write;

use flate2::{Compression, write::ZlibEncoder};
use prism_core::{
    model::{ChannelKind, PresenceStatus, StateSnapshot},
    storage::StorageEngine,
};
use prism_discord::{GatewayEvent, GatewaySession, ZlibStream};
use sonic_rs::{JsonValueTrait, json};

#[tokio::test]
async fn fixture_exercises_gateway_resume_and_offline_storage() {
    let identify = json!({"op": 2, "d": {"device": "fixture"}});
    let mut session = GatewaySession::default();
    assert_eq!(session.start(&identify), identify);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(include_bytes!("sample_ready.json"))
        .unwrap();
    encoder.flush().unwrap();
    let compressed = encoder.get_ref();
    let mut stream = ZlibStream::default();
    let split = compressed.len() - 2;
    assert!(stream.push(&compressed[..split]).unwrap().is_none());
    let event = stream.push(&compressed[split..]).unwrap().unwrap();
    session.observe(&event);
    let GatewayEvent::Ready { data, .. } = event else {
        panic!("expected READY")
    };
    assert_eq!(session.heartbeat().unwrap()["d"].as_u64(), Some(17));
    assert!(session.heartbeat().is_err());
    let offset = encoder.get_ref().len();
    encoder.write_all(br#"{"op":11,"d":null}"#).unwrap();
    encoder.flush().unwrap();
    session.observe(&stream.push(&encoder.get_ref()[offset..]).unwrap().unwrap());
    assert!(session.heartbeat().is_ok());
    assert_eq!(
        session.start(&identify),
        json!({"op": 6, "d": {"session_id": "fixture-session", "seq": 17}})
    );
    verify_storage(data.to_snapshot());
    #[cfg(feature = "transport")]
    {
        use prism_discord::{DiscordClient, TransportConfig};
        use url::Url;
        use wreq::header::HeaderMap;

        let config = TransportConfig {
            rest_url: Url::parse("http://127.0.0.1:19090/api").unwrap(),
            gateway_url: Url::parse("ws://127.0.0.1:19090/gateway").unwrap(),
            headers: HeaderMap::new(),
            authorization: None,
            identify,
        };
        assert!(DiscordClient::new(config).is_ok());
    }
}

fn verify_storage(snapshot: StateSnapshot) {
    assert_eq!(snapshot.guilds.len(), 2);
    assert_eq!(snapshot.guild_folders[0].guilds.len(), 2);
    assert_eq!(snapshot.channels[1].kind, ChannelKind::GroupDirect);
    assert_eq!(snapshot.relationships[0].presence, PresenceStatus::Online);
    let folder = tempfile::tempdir().unwrap();
    let mut storage = StorageEngine::open(folder.path(), 0).unwrap();
    let service = &snapshot.users[0].id.service;
    storage.replace_client_state(service, &snapshot).unwrap();
    storage.write_snapshot(&snapshot).unwrap();
    for message in &snapshot.recent_messages {
        storage.upsert_message(message).unwrap();
    }
    assert_eq!(storage.search("фиолетовый спектр", 5).unwrap().len(), 1);
    let mut read = snapshot.read_states[0].clone();
    read.last_read_message = Some(snapshot.recent_messages[1].id.clone());
    read.unread_count = Some(0);
    read.mention_count = 0;
    storage.upsert_read_state(&read).unwrap();
    assert_eq!(
        storage.read_client_state(service).unwrap().read_states,
        [read]
    );
    assert_eq!(
        storage
            .read_snapshot(|value| value.guild_folders.len())
            .unwrap(),
        Some(1)
    );
}
