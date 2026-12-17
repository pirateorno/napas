//! A Persona's proxy must carry Telegram: the SOCKS5 server sees the connection to a
//! Telegram DC, and when the proxy refuses, the session fails instead of dialing directly.

use std::time::Duration;

use napas_telegram::{TelegramConfig, TelegramSession};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};

/// Minimal SOCKS5 server: accepts "no auth", reads one CONNECT, answers "general failure"
/// and returns the requested IPv4 target.
async fn refuse_one(listener: TcpListener) -> [u8; 4] {
    let (mut socket, _) = listener.accept().await.unwrap();
    let mut greeting = [0; 2];
    socket.read_exact(&mut greeting).await.unwrap();
    assert_eq!(greeting[0], 5, "SOCKS5 greeting");
    let mut methods = vec![0; greeting[1] as usize];
    socket.read_exact(&mut methods).await.unwrap();
    socket.write_all(&[5, 0]).await.unwrap();
    let mut request = [0; 4];
    socket.read_exact(&mut request).await.unwrap();
    assert_eq!(&request[..2], &[5, 1], "CONNECT");
    assert_eq!(request[3], 1, "Telegram DCs are dialed by IPv4 address");
    let mut target = [0; 6];
    socket.read_exact(&mut target).await.unwrap();
    socket.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
    [target[0], target[1], target[2], target[3]]
}

#[tokio::test(flavor = "current_thread")]
async fn telegram_goes_only_through_the_proxy() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("socks5://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(refuse_one(listener));
    let profile = tempfile::tempdir().unwrap();
    let config = TelegramConfig::new(1, "0123456789abcdef0123456789abcdef").unwrap();

    let session = timeout(
        Duration::from_secs(20),
        TelegramSession::with_config(profile.path(), config, Some(&proxy)),
    )
    .await
    .expect("a refused proxy must fail fast, not hang or fall back");
    assert!(session.is_err(), "the proxy refused, so nothing may connect");

    let target = server.await.unwrap();
    // Telegram's production DC ranges.
    assert!(matches!(target, [149, 154, ..] | [91, 108, ..]), "dialed {target:?}");
}
