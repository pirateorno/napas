use std::{io, sync::Arc, time::Duration};

use flate2::{Compress, Compression, FlushCompress};
use futures_util::{SinkExt, StreamExt};
use sonic_rs::{JsonContainerTrait, JsonValueMutTrait, JsonValueTrait, Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{Mutex, broadcast},
};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

const READY: &str = include_str!("../tests/sample_ready.json");
const ADDRESS: &str = "127.0.0.1:19090";
type Error = Box<dyn std::error::Error + Send + Sync>;

struct Server {
    ready: Value,
    messages: Mutex<Vec<Value>>,
    events: broadcast::Sender<(&'static str, Value)>,
}

impl Server {
    fn new() -> Result<Self, Error> {
        let ready: Value = sonic_rs::from_str(READY)?;
        Ok(Self {
            messages: Mutex::new(ready["d"]["messages"].as_array().unwrap().to_vec()),
            ready,
            events: broadcast::channel(128).0,
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    let server = Arc::new(Server::new()?);
    let listener = TcpListener::bind(ADDRESS).await?;
    println!("Mock Discord: http://{ADDRESS}/api/v10/ and ws://{ADDRESS}/gateway");
    loop {
        let (socket, _) = listener.accept().await?;
        let server = server.clone();
        tokio::spawn(async move {
            if let Err(error) = serve(socket, &server).await {
                eprintln!("Mock Discord: {error}");
            }
        });
    }
}

#[cfg(all(test, feature = "transport"))]
mod tests {
    use super::*;
    use napas_discord::{
        DiscordClient, GatewayEvent, TransportConfig, auth::SessionSecret, verify_session,
    };

    #[tokio::test]
    async fn mock_round_trips_messages_over_rest_and_compressed_gateway() -> Result<(), Error> {
        tokio::time::timeout(Duration::from_secs(10), async {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let address = listener.local_addr()?;
            let server = Arc::new(Server::new()?);
            let accept = tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let server = server.clone();
                    tokio::spawn(async move { serve(socket, &server).await.unwrap() });
                }
            });
            let config = TransportConfig {
                rest_url: format!("http://{address}/api/v10/").parse()?,
                gateway_url: format!("ws://{address}/gateway?encoding=json&compress=zlib-stream").parse()?,
                headers: Default::default(),
                authorization: None,
                identify: json!({"op":2,"d":{}}),
            };
            let secret = SessionSecret::from_owner_input("mock.token.local")?;
            let (client, ready) = verify_session(config, &secret, true).await?;
            assert_eq!(ready.user.id, "100");
            let (send, mut recv) = tokio::sync::mpsc::channel(16);
            let gateway: DiscordClient = client.clone();
            let live = tokio::spawn(async move { gateway.run_gateway(send).await });
            assert!(matches!(recv.recv().await, Some(GatewayEvent::Ready { .. })));
            let sent = client.send_message(201, "mock round trip").await?;
            assert!(matches!(recv.recv().await, Some(GatewayEvent::Message { data, .. }) if data.id == sent.id));
            assert!(client.messages(201, None, 50).await?.iter().any(|row| row.id == sent.id));
            let id = sent.id.parse()?;
            assert_eq!(client.edit_message(201, id, "edited").await?.content, "edited");
            assert!(matches!(recv.recv().await, Some(GatewayEvent::MessageUpdate { data, .. }) if data.content.as_deref() == Some("edited")));
            client.delete_message(201, id).await?;
            assert!(matches!(recv.recv().await, Some(GatewayEvent::MessageDelete { data, .. }) if data.id == sent.id));
            assert!(!client.messages(201, None, 50).await?.iter().any(|row| row.id == sent.id));
            drop(recv);
            live.await??;
            accept.abort();
            Ok::<(), Error>(())
        }).await??;
        Ok(())
    }
}

async fn serve(socket: TcpStream, server: &Server) -> Result<(), Error> {
    let websocket = tokio::time::timeout(Duration::from_secs(5), async {
        let mut buffer = [0; 4096];
        loop {
            let n = socket.peek(&mut buffer).await?;
            if n == 0 || n == buffer.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid request line",
                ));
            }
            if let Some(end) = buffer[..n].iter().position(|byte| *byte == b'\n') {
                return Ok(buffer[..end].starts_with(b"GET /gateway"));
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await??;
    if websocket {
        gateway(accept_async(socket).await?, server).await
    } else {
        http(socket, server).await
    }
}

async fn http(socket: TcpStream, server: &Server) -> Result<(), Error> {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let mut request = line.split_whitespace();
    let method = request.next().unwrap_or_default().to_owned();
    let target = request.next().unwrap_or_default().to_owned();
    let mut length = 0;
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>()?;
        }
    }
    if length > 64 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large").into());
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    let (status, payload) = route(server, &method, &target, &body).await;
    let payload = payload.map_or_else(String::new, |payload| payload.to_string());
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    reader.get_mut().write_all(response.as_bytes()).await?;
    Ok(())
}

async fn route(
    server: &Server,
    method: &str,
    target: &str,
    body: &[u8],
) -> (&'static str, Option<Value>) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = path.strip_prefix("/api/v10").unwrap_or(path);
    let user = &server.ready["d"]["user"];
    match (method, path) {
        ("GET", "/users/@me") => return ("200 OK", Some(user.clone())),
        ("POST", "/auth/login") => return ("200 OK", Some(json!({"token":"mock.token.local"}))),
        ("GET", "/experiments" | "/auth/location-metadata") => return ("200 OK", Some(json!({}))),
        _ => {}
    }
    let parts = path.trim_start_matches('/').split('/').collect::<Vec<_>>();
    let (channel, message) = match parts.as_slice() {
        ["channels", channel, "messages"] => (*channel, None),
        ["channels", channel, "messages", id] => (*channel, Some(*id)),
        _ => return not_found(),
    };

    let mut messages = server.messages.lock().await;
    if (method, message) == ("GET", None) {
        let parameter = |key| {
            query
                .split('&')
                .filter_map(|item| item.split_once('='))
                .find(|(name, _)| *name == key)
                .and_then(|(_, val)| val.parse::<u64>().ok())
        };
        let before = parameter("before").unwrap_or(u64::MAX);
        let limit = parameter("limit").unwrap_or(50).clamp(1, 100) as usize;
        let rows: Vec<_> = messages
            .iter()
            .rev()
            .filter(|row| {
                row["channel_id"].as_str() == Some(channel)
                    && row["id"]
                        .as_str()
                        .and_then(|id| id.parse::<u64>().ok())
                        .is_some_and(|id| id < before)
            })
            .take(limit)
            .cloned()
            .collect();
        return ("200 OK", Some(json!(rows)));
    }

    if method == "DELETE"
        && let Some(id) = message
    {
        let previous = messages.len();
        messages.retain(|row| {
            !(row["channel_id"].as_str() == Some(channel) && row["id"].as_str() == Some(id))
        });
        if messages.len() == previous {
            return not_found();
        }
        let _ = server
            .events
            .send(("MESSAGE_DELETE", json!({"id":id,"channel_id":channel})));
        return ("204 No Content", None);
    }

    let request: Value = sonic_rs::from_slice(body).unwrap_or_default();
    let Some(content) = request["content"].as_str().filter(|text| !text.is_empty()) else {
        return ("400 Bad Request", Some(json!({"code":50035})));
    };
    match (method, message) {
        ("POST", None) => {
            let timestamp =
                chrono::DateTime::from_timestamp_millis(napas_discord::local::unix_millis())
                    .expect("current timestamp");
            // Snowflake layout with enough distinct low bits for this local process.
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let base = timestamp
                .timestamp_millis()
                .saturating_sub(1_420_070_400_000) as u64;
            let id = ((base << 22)
                | (NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0x3fffff))
                .to_string();
            let mut row = json!({"id":id,"channel_id":channel,"author":user,"content":content,
                "timestamp":timestamp.to_rfc3339(),"attachments":[]});
            if let Some(reference) = request.get("message_reference") {
                row.as_object_mut()
                    .unwrap()
                    .insert("message_reference", reference.clone());
            }
            messages.push(row.clone());
            let _ = server.events.send(("MESSAGE_CREATE", row.clone()));
            ("200 OK", Some(row))
        }
        ("PATCH", Some(id)) => {
            let Some(row) = messages.iter_mut().find(|row| {
                row["channel_id"].as_str() == Some(channel) && row["id"].as_str() == Some(id)
            }) else {
                return not_found();
            };
            let edited =
                chrono::DateTime::from_timestamp_millis(napas_discord::local::unix_millis())
                    .expect("current timestamp")
                    .to_rfc3339();
            let object = row.as_object_mut().unwrap();
            object.insert("content", Value::from(content));
            object.insert("edited_timestamp", Value::from(edited.as_str()));
            let _ = server.events.send((
                "MESSAGE_UPDATE",
                json!({
                    "id":id,"channel_id":channel,"content":content,"edited_timestamp":edited
                }),
            ));
            ("200 OK", Some(row.clone()))
        }
        _ => not_found(),
    }
}

fn not_found() -> (&'static str, Option<Value>) {
    ("404 Not Found", Some(json!({"code":10008})))
}

async fn gateway(mut socket: WebSocketStream<TcpStream>, server: &Server) -> Result<(), Error> {
    let mut compressor = Compress::new(Compression::fast(), true);
    send(
        &mut socket,
        &mut compressor,
        &json!({"op":10,"d":{"heartbeat_interval":10000}}),
    )
    .await?;
    let Some(first) = socket.next().await else {
        return Ok(());
    };
    let first = first?;
    let identify: Value = sonic_rs::from_str(first.to_text()?)?;
    let mut events = server.events.subscribe();
    let mut sequence = 17;
    if identify["op"].as_u64() == Some(6) {
        sequence = identify["d"]["seq"].as_u64().unwrap_or(sequence) + 1;
        send(
            &mut socket,
            &mut compressor,
            &json!({"op":0,"s":sequence,"t":"RESUMED","d":{}}),
        )
        .await?;
    } else if identify["op"].as_u64() == Some(2) {
        send(&mut socket, &mut compressor, &server.ready).await?;
    } else {
        return Ok(());
    }
    loop {
        tokio::select! {
            packet = socket.next() => {
                let Some(packet) = packet else { return Ok(()) };
                let packet = packet?;
                if packet.is_close() { return Ok(()); }
                if let Ok(text) = packet.to_text()
                    && let Ok(value) = sonic_rs::from_str::<Value>(text)
                    && value["op"].as_u64() == Some(1)
                {
                    send(&mut socket, &mut compressor, &json!({"op":11,"d":null})).await?;
                }
            }
            event = events.recv() => {
                let (kind, data) = event?;
                sequence += 1;
                send(&mut socket, &mut compressor, &json!({"op":0,"s":sequence,"t":kind,"d":data})).await?;
            }
        }
    }
}

async fn send(
    socket: &mut WebSocketStream<TcpStream>,
    compressor: &mut Compress,
    packet: &Value,
) -> Result<(), Error> {
    let text = sonic_rs::to_vec(packet)?;
    let mut compressed = Vec::with_capacity(text.len() * 2 + 128);
    compressor.compress_vec(&text, &mut compressed, FlushCompress::Sync)?;
    socket.send(Message::binary(compressed)).await?;
    Ok(())
}
