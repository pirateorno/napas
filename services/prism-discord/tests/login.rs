#![cfg(feature = "transport")]
//! Native sign-in against loopback sockets: the form's requests, MFA, READY and revocation.

use std::{collections::HashMap, time::Duration};

use futures_util::{SinkExt, StreamExt};
use prism_discord::{
    AuthClient, TransportConfig,
    auth::{AuthError, AuthRequest, LoginFlow, MfaMethod, Phase},
    verify_session,
};
use sonic_rs::{JsonValueTrait, Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    WebSocketStream, accept_async,
    tungstenite::{
        Message,
        protocol::{CloseFrame, frame::coding::CloseCode},
    },
};
use url::Url;
use wreq::header::HeaderMap;

const LIMIT: Duration = Duration::from_secs(12);
const READY: &[u8] = include_bytes!("sample_ready.json");

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    stream: TcpStream,
}

impl Request {
    fn json(&self) -> Value {
        sonic_rs::from_slice(&self.body).unwrap()
    }

    async fn reply(mut self, status: &str, headers: &str, body: &str) {
        let packet = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
            body.len()
        );
        self.stream.write_all(packet.as_bytes()).await.unwrap();
        self.stream.shutdown().await.unwrap();
    }
}

async fn request(listener: &TcpListener) -> Request {
    let (stream, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap().to_owned();
    let path = parts.next().unwrap().to_owned();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |value| value.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    Request {
        method,
        path,
        headers,
        body,
        stream: reader.into_inner(),
    }
}

fn config(listener: &TcpListener) -> TransportConfig {
    let address = listener.local_addr().unwrap();
    TransportConfig {
        rest_url: Url::parse(&format!("http://{address}/api/v10")).unwrap(),
        gateway_url: Url::parse(&format!("ws://{address}/gateway")).unwrap(),
        headers: HeaderMap::new(),
        authorization: None,
        identify: json!({"op":2,"d":{"device":"loopback"}}),
    }
}

/// Accepts the Gateway socket, answers Hello and checks Identify.
async fn identified(listener: &TcpListener) -> WebSocketStream<TcpStream> {
    let mut socket = accept_async(listener.accept().await.unwrap().0)
        .await
        .unwrap();
    socket
        .send(Message::text(
            r#"{"op":10,"d":{"heartbeat_interval":5000}}"#,
        ))
        .await
        .unwrap();
    let identify = socket.next().await.unwrap().unwrap();
    let identify: Value = sonic_rs::from_str(&identify.into_text().unwrap()).unwrap();
    assert_eq!(identify["op"].as_u64(), Some(2));
    socket
}

#[tokio::test]
async fn password_and_totp_sign_in_reaches_ready_without_leaking_the_password_header() {
    timeout(LIMIT, async {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let config = config(&listener);
        let server = async {
            let experiments = request(&listener).await;
            assert_eq!(
                (experiments.method.as_str(), experiments.path.as_str()),
                ("GET", "/api/v10/experiments?with_guild_experiments=true")
            );
            assert_eq!(
                experiments.headers["x-context-properties"],
                "eyJsb2NhdGlvbiI6Ii9sb2dpbiJ9"
            );
            assert_eq!(experiments.headers["referer"], "https://discord.com/login");
            experiments.reply("200 OK", "", r#"{"fingerprint":"fp.1","assignments":[]}"#).await;
            let metadata = request(&listener).await;
            assert_eq!(metadata.path, "/api/v10/auth/location-metadata");
            assert_eq!(metadata.headers["x-fingerprint"], "fp.1");
            assert_eq!(metadata.headers["referer"], "https://discord.com/login");
            metadata.reply("200 OK", "", "{}").await;

            let login = request(&listener).await;
            assert_eq!((login.method.as_str(), login.path.as_str()), ("POST", "/api/v10/auth/login"));
            assert_eq!(login.headers["x-fingerprint"], "fp.1");
            assert_eq!(login.headers["referer"], "https://discord.com/login");
            assert_eq!(login.headers["origin"], "https://discord.com");
            assert!(!login.headers.contains_key("authorization"));
            let body = login.json();
            assert_eq!(body["login"].as_str(), Some("owner@example.test"));
            assert_eq!(body["password"].as_str(), Some("correct horse"));
            assert_eq!(body["undelete"].as_bool(), Some(false));
            login.reply("200 OK", "",
                r#"{"user_id":"100","mfa":true,"ticket":"ticket.1","login_instance_id":"inst","totp":true,"sms":false,"backup":true}"#).await;

            let mfa = request(&listener).await;
            assert_eq!(mfa.path, "/api/v10/auth/mfa/totp");
            let body = mfa.json();
            assert_eq!(body["code"].as_str(), Some("123456"));
            assert_eq!(body["ticket"].as_str(), Some("ticket.1"));
            assert_eq!(body["login_instance_id"].as_str(), Some("inst"));
            mfa.reply("200 OK", "", r#"{"user_id":"100","token":"fresh.session.token"}"#).await;

            let me = request(&listener).await;
            assert_eq!(me.path, "/api/v10/users/@me");
            assert_eq!(me.headers["authorization"], "fresh.session.token");
            me.reply("200 OK", "", r#"{"id":"100","username":"mira"}"#).await;

            let mut socket = identified(&listener).await;
            socket
                .send(Message::text(String::from_utf8(READY.to_vec()).unwrap()))
                .await
                .unwrap();
            let _ = socket.close(None).await;
        };
        let client = async {
            let now = std::time::Instant::now();
            let auth = AuthClient::new(&config).unwrap();
            auth.prepare().await;
            assert!(auth.has_fingerprint());
            let mut flow = LoginFlow::default();
            flow.set_acknowledged(true);
            let login = flow.submit_password("owner@example.test", "correct horse", now).unwrap();
            assert!(flow.on_reply(auth.send(&login).await, now).unwrap().is_none());
            assert!(matches!(flow.phase(), Phase::Mfa { .. }));
            let code = flow.submit_mfa(MfaMethod::Totp, "123 456", now).unwrap();
            let Some(AuthRequest::Validate(secret)) = flow.on_reply(auth.send(&code).await, now).unwrap() else {
                panic!("expected a token to validate");
            };
            let (_client, ready) = match verify_session(&config, &secret, true).await {
                Ok(session) => session,
                Err(error) => panic!("validation failed: {error}"),
            };
            assert_eq!(ready.user.id, "100");
            flow.on_validated(Ok(()), now).unwrap();
            assert_eq!(flow.phase(), &Phase::SignedIn);
        };
        tokio::join!(server, client);
    })
    .await
    .expect("sign-in test timed out");
}

#[tokio::test]
async fn a_rate_limited_login_is_not_retried_and_reports_the_longest_wait() {
    timeout(LIMIT, async {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let config = config(&listener);
        let started = Instant::now();
        let server = async {
            let experiments = request(&listener).await;
            experiments
                .reply("500 Internal Server Error", "", "{}")
                .await;
            let metadata = request(&listener).await;
            metadata.reply("200 OK", "", "{}").await;
            let login = request(&listener).await;
            login
                .reply(
                    "429 Too Many Requests",
                    "Retry-After: 7\r\n",
                    r#"{"retry_after":3.5,"global":false}"#,
                )
                .await;
        };
        let client = async {
            let auth = AuthClient::new(&config).unwrap();
            let now = std::time::Instant::now();
            let mut flow = LoginFlow::default();
            flow.set_acknowledged(true);
            let login = flow.submit_password("owner", "pw", now).unwrap();
            let reply = auth.send(&login).await;
            assert_eq!(
                flow.on_reply(reply, now).err(),
                Some(AuthError::RateLimited(Duration::from_secs(7)))
            );
            assert!(flow.submit_token("synthetic.token.1", now).is_err());
        };
        tokio::join!(server, client);
        // Exactly one request: the listener has nothing else queued.
        assert!(
            timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err()
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    })
    .await
    .expect("rate limit test timed out");
}

#[tokio::test]
async fn a_bot_account_is_rejected_before_the_gateway_opens() {
    timeout(LIMIT, async {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let config = config(&listener);
        let secret =
            prism_discord::auth::SessionSecret::from_owner_input("synthetic.bot.token").unwrap();
        let server = async {
            request(&listener)
                .await
                .reply("200 OK", "", r#"{"id":"7","username":"robot","bot":true}"#)
                .await;
        };
        let (_, result) = tokio::join!(server, verify_session(&config, &secret, true));
        assert_eq!(result.err(), Some(AuthError::BotAccount));
    })
    .await
    .expect("bot test timed out");
}

#[tokio::test]
async fn a_saved_login_skips_users_me_and_gateway_close_4004_means_revoked() {
    timeout(LIMIT, async {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let config = config(&listener);
        let secret =
            prism_discord::auth::SessionSecret::from_owner_input("synthetic.old.token").unwrap();
        let server = async {
            let mut socket = identified(&listener).await;
            socket
                .close(Some(CloseFrame {
                    code: CloseCode::from(4004),
                    reason: "Authentication failed".into(),
                }))
                .await
                .unwrap();
        };
        let (_, result) = tokio::join!(server, verify_session(&config, &secret, false));
        assert_eq!(result.err(), Some(AuthError::Unauthorized));
    })
    .await
    .expect("revocation test timed out");
}
