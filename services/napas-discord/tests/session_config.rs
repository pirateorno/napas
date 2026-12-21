#![cfg(feature = "transport")]

use std::fs;

#[cfg(windows)]
use napas_discord::SessionKeyring;
use napas_discord::{SessionConfigError, TransportConfig};

const EXAMPLE: &str = include_str!("../../../.env.example");
const DISCORD: &str = r#"
NAPAS_REST_URL=https://discord.com/api/v10/
NAPAS_GATEWAY_URL=wss://gateway.discord.gg/?v=10&encoding=json&compress=zlib-stream
NAPAS_IDENTIFY_JSON='{"op":2,"d":{}}'
"#;

#[test]
fn remote_transport_requires_explicit_opt_in_and_discord_endpoints() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(".env");
    fs::write(&path, DISCORD).unwrap();
    assert!(TransportConfig::from_env_file(&path).is_err());

    let enabled = format!("{DISCORD}\nNAPAS_ALLOW_DISCORD_REMOTE=1\n");
    fs::write(&path, &enabled).unwrap();
    let config = TransportConfig::from_env_file(&path).unwrap();
    assert_eq!(
        config.gateway_url.query(),
        Some("v=10&encoding=json&compress=zlib-stream")
    );
    assert!(napas_discord::DiscordClient::new(config).is_ok());

    for (trusted, rejected) in [
        ("https://discord.com", "http://discord.com"),
        ("discord.com", "discord.com.example.org"),
        ("gateway.discord.gg", "notdiscord.gg"),
        ("gateway.discord.gg", "gateway.discord.gg.example.org"),
        ("wss://gateway.discord.gg", "ws://127.0.0.1"),
    ] {
        fs::write(&path, enabled.replace(trusted, rejected)).unwrap();
        assert!(TransportConfig::from_env_file(&path).is_err());
    }
}

#[test]
fn env_file_loads_loopback_settings_and_rejects_authorization_headers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(".env");
    fs::write(&path, EXAMPLE).unwrap();
    let config = TransportConfig::from_env_file(&path).unwrap();
    assert_eq!(config.rest_url.path(), "/api/v10/");
    assert_eq!(config.gateway_url.scheme(), "ws");
    assert_eq!(config.headers["user-agent"], "Napas-local");
    assert!(config.authorization.is_none());

    let unsupported = EXAMPLE.replace("http://127.0.0.1:19090", "https://example.invalid");
    fs::write(&path, unsupported).unwrap();
    assert!(matches!(
        TransportConfig::from_env_file(&path),
        Err(SessionConfigError::Invalid(_))
    ));

    let insecure = EXAMPLE.replace("User-Agent", "Authorization");
    fs::write(&path, insecure).unwrap();
    assert!(matches!(
        TransportConfig::from_env_file(&path),
        Err(SessionConfigError::Invalid("NAPAS_HEADERS_JSON"))
    ));
}

#[cfg(windows)]
#[test]
fn windows_keyring_round_trip_loads_a_sensitive_header_from_the_configured_profile() {
    struct TestCredential(SessionKeyring);
    impl Drop for TestCredential {
        fn drop(&mut self) {
            let _ = self.0.remove();
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let profile = format!(
        "test-{}",
        directory.path().file_name().unwrap().to_str().unwrap()
    );
    let credential = TestCredential(SessionKeyring::new(&profile).unwrap());
    let path = directory.path().join(".env");
    fs::write(
        &path,
        format!("{EXAMPLE}\nNAPAS_SESSION_PROFILE={profile}\n"),
    )
    .unwrap();
    assert!(matches!(
        TransportConfig::from_env_file(&path),
        Err(SessionConfigError::MissingCredential)
    ));

    credential.0.save("Fixture local-test-value").unwrap();
    let config = TransportConfig::from_env_file(&path).unwrap();
    let header = config.authorization.as_ref().unwrap();
    assert_eq!(header, "Fixture local-test-value");
    assert!(header.is_sensitive());
    assert!(!format!("{header:?}").contains("local-test-value"));

    credential.0.remove().unwrap();
    assert!(matches!(
        credential.0.load(),
        Err(SessionConfigError::MissingCredential)
    ));

    // The sign-in screen stores the validated token and restores it on the next launch.
    let (config, keyring) = TransportConfig::login_settings(&path, None).unwrap();
    assert!(config.authorization.is_none());
    let secret =
        napas_discord::auth::SessionSecret::from_owner_input("\"synthetic.saved.token\"").unwrap();
    keyring.save_secret(&secret).unwrap();
    assert_eq!(
        credential.0.load_secret().unwrap().expose(),
        "synthetic.saved.token"
    );
    // Another Persona has its own entry: it never restores the first one's account.
    let (_, persona) = TransportConfig::login_settings(&path, Some("a1b2c3")).unwrap();
    assert!(matches!(persona.load_secret(), Err(SessionConfigError::MissingCredential)));
    keyring.remove().unwrap();
    assert!(matches!(
        keyring.load_secret(),
        Err(SessionConfigError::MissingCredential)
    ));
}

#[test]
fn login_settings_do_not_read_the_keyring_and_default_the_profile() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(".env");
    fs::write(&path, EXAMPLE).unwrap();
    let (config, _keyring) = TransportConfig::login_settings(&path, None).unwrap();
    assert!(config.authorization.is_none());
    fs::write(
        &path,
        format!("{EXAMPLE}\nNAPAS_SESSION_PROFILE=bad/profile\n"),
    )
    .unwrap();
    assert!(matches!(
        TransportConfig::login_settings(&path, None),
        Err(SessionConfigError::Invalid("NAPAS_SESSION_PROFILE"))
    ));
}
