#![cfg(feature = "transport")]

use std::{io::Write, time::Duration};

use flate2::{Compression, write::ZlibEncoder};
use futures_util::{SinkExt, StreamExt};
use napas_discord::{DiscordClient, GatewayEvent, TransportConfig};
use sonic_rs::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{Instant, timeout},
};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};
use url::Url;
use wreq::header::HeaderMap;

const LIMIT: Duration = Duration::from_secs(12);
const MESSAGE_PAGE: &str = r#"[{"id":"42","channel_id":"10","author":{"id":"1","username":"fixture"},"content":"loopback","timestamp_ms":1}]"#;

async fn listen() -> TcpListener {
    TcpListener::bind(("127.0.0.1", 0)).await.unwrap()
}

fn client(listener: &TcpListener) -> DiscordClient {
    let address = listener.local_addr().unwrap();
    DiscordClient::new(TransportConfig {
        rest_url: Url::parse(&format!("http://{address}/api/v10")).unwrap(),
        gateway_url: Url::parse(&format!("ws://{address}/gateway?compress=zlib-stream")).unwrap(),
        headers: HeaderMap::new(),
        authorization: None,
        identify: identify(),
    })
    .unwrap()
}

fn identify() -> Value {
    json!({"op":2,"d":{"device":"loopback"}})
}

async fn request(listener: &TcpListener) -> (String, TcpStream) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let mut parts = line.split_whitespace();
    assert_eq!(parts.next(), Some("GET"));
    let path = parts.next().unwrap().to_owned();
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
    }
    (path, reader.into_inner())
}

async fn reply(mut stream: TcpStream, status: &str, headers: &str, body: &str) {
    let packet = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    );
    stream.write_all(packet.as_bytes()).await.unwrap();
    stream.shutdown().await.unwrap();
}

#[tokio::test]
async fn rest_queues_the_rate_limited_route_and_allows_an_independent_route() {
    timeout(LIMIT, async {
        let listener = listen().await;
        let client = client(&listener);
        let first = tokio::spawn({
            let client = client.clone();
            async move { client.messages(10, Some(11), 5).await }
        });
        let (path, connection) = request(&listener).await;
        let head = "/api/v10/channels/10/messages?limit=5&before=11";
        assert_eq!(path, head);
        let blocked_at = Instant::now();
        reply(connection, "429 Too Many Requests", "Retry-After: 0.50\r\nX-RateLimit-Bucket: messages\r\n",
            r#"{"retry_after":0.1,"global":false}"#).await;

        let queued = tokio::spawn({
            let client = client.clone();
            async move { client.messages(10, Some(22), 5).await }
        });
        let independent = tokio::spawn(async move { client.messages(20, None, 5).await });
        let (path, connection) = request(&listener).await;
        assert_eq!(path, "/api/v10/channels/20/messages?limit=5");
        reply(connection, "200 OK", "X-RateLimit-Bucket: messages\r\n", "[]").await;
        assert!(independent.await.unwrap().unwrap().is_empty());

        let (path, connection) = request(&listener).await;
        assert_eq!(path, head);
        assert!(blocked_at.elapsed() >= Duration::from_millis(490));
        let bucket_at = Instant::now();
        reply(connection, "200 OK",
            "X-RateLimit-Bucket: messages\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset-After: 0.15\r\n",
            MESSAGE_PAGE).await;
        assert_eq!(first.await.unwrap().unwrap()[0].content, "loopback");

        let (path, connection) = request(&listener).await;
        assert_eq!(path, "/api/v10/channels/10/messages?limit=5&before=22");
        assert!(bucket_at.elapsed() >= Duration::from_millis(140));
        reply(connection, "200 OK", "", MESSAGE_PAGE).await;
        assert_eq!(queued.await.unwrap().unwrap()[0].id, "42");
    }).await.expect("REST route test timed out");
}

#[tokio::test]
async fn global_429_delays_other_routes_and_retries_from_the_json_delay() {
    timeout(LIMIT, async {
        let listener = listen().await;
        let client = client(&listener);
        let me = tokio::spawn({
            let client = client.clone();
            async move { client.current_user().await }
        });
        let (path, connection) = request(&listener).await;
        assert_eq!(path, "/api/v10/users/@me");
        let blocked_at = Instant::now();
        reply(
            connection,
            "429 Too Many Requests",
            "",
            r#"{"retry_after":0.25,"global":true}"#,
        )
        .await;
        // Sends run in parallel now: a 429 holds only requests started after the client read it.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let guilds = tokio::spawn(async move { client.guilds(None).await });

        let mut paths = Vec::new();
        for _ in 0..2 {
            let (path, connection) = request(&listener).await;
            assert!(blocked_at.elapsed() >= Duration::from_millis(240));
            let body = match path.as_str() {
                "/api/v10/users/@me" => r#"{"id":"1","username":"fixture"}"#,
                "/api/v10/users/@me/guilds?limit=200" => "[]",
                _ => panic!("unexpected request: {path}"),
            };
            paths.push(path);
            reply(connection, "200 OK", "", body).await;
        }
        assert_ne!(paths[0], paths[1]);
        assert_eq!(me.await.unwrap().unwrap().username, "fixture");
        assert!(guilds.await.unwrap().unwrap().is_empty());
    })
    .await
    .expect("REST global test timed out");
}

type Socket = WebSocketStream<TcpStream>;

async fn recv_packet(socket: &mut Socket) -> Value {
    let frame = socket
        .next()
        .await
        .expect("socket closed")
        .expect("invalid websocket frame");
    sonic_rs::from_str(&frame.into_text().expect("expected a JSON text frame")).unwrap()
}

async fn compressed_packet(
    socket: &mut Socket,
    zip: &mut ZlibEncoder<Vec<u8>>,
    payload: &[u8],
    split: bool,
) {
    zip.write_all(payload).unwrap();
    zip.flush().unwrap();
    // Drain delivery bytes while retaining the continuous compressor's state.
    let mut bytes = std::mem::take(zip.get_mut());
    if split {
        let tail = bytes.split_off(bytes.len() - 2);
        socket.send(Message::Binary(bytes.into())).await.unwrap();
        bytes = tail;
    }
    socket.send(Message::Binary(bytes.into())).await.unwrap();
}

#[tokio::test]
async fn websocket_identifies_heartbeats_and_resumes_after_losing_tcp() {
    timeout(LIMIT, async {
        let listener = listen().await;
        let client = client(&listener);
        let (send, mut events) = mpsc::channel(4);
        let runner = tokio::spawn(async move { client.run_gateway(send).await });
        let server = tokio::spawn(async move {
            let hello = br#"{"op":10,"d":{"heartbeat_interval":300}}"#;
            let ack = br#"{"op":11,"d":null}"#;
            // Closed before HELLO: the client has to come back.
            let mut early = accept_async(listener.accept().await.unwrap().0).await.unwrap();
            early.close(None).await.unwrap();
            drop(early);
            let mut first = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let mut zip = ZlibEncoder::new(Vec::new(), Compression::fast());
            compressed_packet(&mut first, &mut zip, hello, false).await;
            assert_eq!(recv_packet(&mut first).await, identify());
            compressed_packet(
                &mut first,
                &mut zip,
                include_bytes!("sample_ready.json"),
                true,
            )
            .await;
            for _ in 0..2 {
                assert_eq!(recv_packet(&mut first).await, json!({"op":1,"d":17}));
                compressed_packet(&mut first, &mut zip, ack, false).await;
            }
            drop(first); // An actual TCP disconnect without a WebSocket Close frame.

            let mut second = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let mut zip = ZlibEncoder::new(Vec::new(), Compression::fast());
            compressed_packet(&mut second, &mut zip, hello, false).await;
            assert_eq!(
                recv_packet(&mut second).await,
                json!({"op":6,"d":{"session_id":"fixture-session","seq":17}})
            );
            compressed_packet(
                &mut second,
                &mut zip,
                br#"{"op":0,"s":18,"t":"RESUMED","d":{}}"#,
                false,
            )
            .await;
            assert_eq!(recv_packet(&mut second).await, json!({"op":1,"d":18}));
            compressed_packet(&mut second, &mut zip, ack, false).await;
        });
        assert!(matches!(
            events.recv().await,
            Some(GatewayEvent::Ready { sequence: 17, .. })
        ));
        assert!(matches!(
            events.recv().await,
            Some(GatewayEvent::Resumed { sequence: 18 })
        ));
        server.await.unwrap();
        drop(events);
        runner.await.unwrap().unwrap();
    })
    .await
    .expect("Gateway reconnect test timed out");
}
