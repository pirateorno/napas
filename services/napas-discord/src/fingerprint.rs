//! Client identity presented to Discord over REST and the Gateway.
//!
//! Follows Serein's `crates/client-core/src/fingerprint.rs`, `locale.rs`, and `os.rs`
//! (MIT OR Apache-2.0): desktop `X-Super-Properties`, Electron/Chromium user agent, OS locale
//! and timezone, `X-Installation-ID`, and Chromium-aligned BoringSSL TLS settings.

use std::sync::{
    LazyLock, OnceLock, RwLock,
    atomic::{AtomicU64, Ordering},
};

use wreq::{
    header::{
        ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, USER_AGENT,
    },
    tls::compress::{CertificateCompressionAlgorithm, CertificateCompressor, Codec},
    tls::{AlpnProtocol, AlpsProtocol, TlsOptions, TlsVersion},
};

const FALLBACK_BUILD_NUMBER: u64 = 677_695;
static BUILD_NUMBER: AtomicU64 = AtomicU64::new(FALLBACK_BUILD_NUMBER);

const ELECTRON_VERSION: &str = "44.10.2";
const DESKTOP_CHROMIUM_VERSION: &str = "152.0.7977.169";
const MACOS_NATIVE_BUILD_NUMBER: u64 = 98_981;

const FALLBACK_LOCALE: &str = "en-US";
const FALLBACK_TIMEZONE: &str = "UTC";
const MAX_LANGUAGES: usize = 6;

const DISCORD_LOCALES: [&str; 32] = [
    "en-US", "en-GB", "id", "da", "de", "es-ES", "es-419", "fr", "hr", "it", "lt", "hu", "nl",
    "no", "pl", "pt-BR", "ro", "fi", "sv-SE", "vi", "tr", "cs", "el", "bg", "ru", "uk", "hi", "th",
    "zh-CN", "ja", "zh-TW", "ko",
];

/// The web build this launch reports as `client_build_number`.
pub fn client_build_number() -> u64 {
    BUILD_NUMBER.load(Ordering::Relaxed)
}

/// Adopts `BUILD_NUMBER` from Discord's `/app` page. Builds only count up.
pub fn adopt_build_number(page: &str) -> bool {
    let number = page
        .split_once("\"BUILD_NUMBER\":\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(digits, _)| digits)
        .filter(|digits| digits.len() <= 8 && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u64>().ok())
        .filter(|number| *number >= FALLBACK_BUILD_NUMBER);
    if let Some(number) = number {
        BUILD_NUMBER.fetch_max(number, Ordering::Relaxed);
    }
    number.is_some()
}

fn desktop_version() -> &'static str {
    match std::env::consts::OS {
        "windows" => "1.0.9269",
        "macos" => "0.0.423",
        _ => "1.0.170",
    }
}

pub fn os_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "Mac OS X",
        "windows" => "Windows",
        _ => "Linux",
    }
}

fn platform_token() -> &'static str {
    match std::env::consts::OS {
        "macos" => "Macintosh; Intel Mac OS X 10_15_7",
        "windows" => "Windows NT 10.0; Win64; x64",
        _ => "X11; Linux x86_64",
    }
}

pub fn browser() -> &'static str {
    "Discord Client"
}

pub fn browser_version() -> &'static str {
    ELECTRON_VERSION
}

pub fn user_agent() -> String {
    format!(
        "Mozilla/5.0 ({}) AppleWebKit/537.36 (KHTML, like Gecko) discord/{} Chrome/{DESKTOP_CHROMIUM_VERSION} Electron/{ELECTRON_VERSION} Safari/537.36",
        platform_token(),
        desktop_version()
    )
}

pub fn client_hints() -> [(&'static str, String); 3] {
    let platform = match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    };
    [
        (
            "sec-ch-ua",
            r#""Not?A_Brand";v="24", "Chromium";v="152""#.to_owned(),
        ),
        ("sec-ch-ua-mobile", "?0".to_owned()),
        ("sec-ch-ua-platform", format!("\"{platform}\"")),
    ]
}

/// Chromium-aligned BoringSSL TLS settings for remote Discord requests.
#[derive(Debug)]
struct Brotli;
impl CertificateCompressor for Brotli {
    fn algorithm(&self) -> CertificateCompressionAlgorithm {
        CertificateCompressionAlgorithm::BROTLI
    }
    fn compress(&self) -> Codec {
        Codec::Pointer(|mut input, mut output| {
            brotli::BrotliCompress(&mut input, &mut output, &Default::default()).map(|_| ())
        })
    }
    fn decompress(&self) -> Codec {
        Codec::Pointer(|mut input, mut output| brotli::BrotliDecompress(&mut input, &mut output))
    }
}
pub fn desktop_tls() -> TlsOptions {
    TlsOptions::builder()
        .alpn_protocols([AlpnProtocol::HTTP2, AlpnProtocol::HTTP1])
        .alps_protocols([AlpsProtocol::HTTP2])
        .alps_use_new_codepoint(true)
        .min_tls_version(TlsVersion::TLS_1_2)
        .max_tls_version(TlsVersion::TLS_1_3)
        .grease_enabled(true)
        .enable_ech_grease(true)
        .permute_extensions(true)
        .enable_ocsp_stapling(true)
        .enable_signed_cert_timestamps(true)
        .certificate_compressors(vec![&Brotli as &dyn CertificateCompressor])
        .build()
}

struct Os {
    version: String,
    sdk: Option<String>,
    build_revision: Option<String>,
    linux: Option<Linux>,
}

struct Linux {
    window_manager: String,
    distro: Option<String>,
    runtime_environment: &'static str,
    display_server: String,
}

static OS: LazyLock<Os> = LazyLock::new(read_os);

#[cfg(not(target_os = "windows"))]
fn valid_version(value: &str) -> Option<String> {
    let value = value.trim();
    ((1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+' | b'_')))
    .then(|| value.to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn valid_label(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && !value.chars().any(char::is_control))
        .then(|| value.chars().take(128).collect())
}

#[cfg(target_os = "macos")]
fn run_short_tool(command: &mut std::process::Command) -> Option<String> {
    let output = command.stdin(std::process::Stdio::null()).output().ok()?;
    (output.status.success() && output.stdout.len() <= 512)
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "macos")]
fn read_os() -> Os {
    let product = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
        .ok()
        .and_then(|plist| {
            let after = plist.split("<key>ProductVersion</key>").nth(1)?;
            let start = after.find("<string>")? + "<string>".len();
            let end = after[start..].find("</string>")?;
            valid_version(&after[start..start + end])
        });
    let darwin = run_short_tool(
        std::process::Command::new("/usr/sbin/sysctl").args(["-n", "kern.osrelease"]),
    )
    .and_then(|release| valid_version(&release));
    Os {
        version: product.unwrap_or_default(),
        sdk: darwin.and_then(|release| release.split('.').next().map(str::to_owned)),
        build_revision: None,
        linux: None,
    }
}

#[cfg(target_os = "windows")]
fn read_os() -> Os {
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    // The registry's own version record, read in-process: no child process, no `cmd.exe`.
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let dword = |name: &str| {
        let (mut value, mut size) = (0u32, 4u32);
        let name = wide(name);
        let status = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut value).cast(), &mut size)
        };
        (status == 0).then_some(value)
    };
    let build = {
        let mut buffer = [0u16; 32];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let name = wide("CurrentBuildNumber");
        let status = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size)
        };
        (status == 0)
            .then(|| String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)]))
            .filter(|build| !build.is_empty() && build.bytes().all(|byte| byte.is_ascii_digit()))
    };
    let (Some(major), Some(minor), Some(build)) = (dword("CurrentMajorVersionNumber"), dword("CurrentMinorVersionNumber"), build) else {
        return Os { version: String::new(), sdk: None, build_revision: None, linux: None };
    };
    Os {
        version: format!("{major}.{minor}.{build}"),
        sdk: Some(build),
        build_revision: dword("UBR").map(|revision| revision.to_string()),
        linux: None,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn read_os() -> Os {
    let env = |name: &str| std::env::var(name).ok().and_then(|v| valid_label(&v));
    let has = |name: &str| std::env::var_os(name).is_some();
    let distro = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            let line = text
                .lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
            valid_label(line.trim_matches('"'))
        });
    Os {
        version: std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .and_then(|release| valid_version(&release))
            .unwrap_or_default(),
        sdk: None,
        build_revision: None,
        linux: Some(Linux {
            window_manager: format!(
                "{},{}",
                env("XDG_CURRENT_DESKTOP").unwrap_or_else(|| "unknown".into()),
                env("GDMSESSION").unwrap_or_else(|| "unknown".into())
            ),
            distro,
            runtime_environment: if has("FLATPAK_ID") {
                "flatpak"
            } else if has("SNAP") || has("SNAP_NAME") {
                "snap"
            } else if has("APPIMAGE") || has("APPDIR") {
                "appimage"
            } else {
                "native"
            },
            display_server: env("XDG_SESSION_TYPE").unwrap_or_else(|| "unknown".into()),
        }),
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "ia32",
        other => other,
    }
}

fn valid_locale(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    tag.len() <= 35
        && (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

fn valid_timezone(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+'))
        })
}

fn normalize_env_locale(raw: &str) -> Option<String> {
    let bare = raw.split('.').next()?.split('@').next()?.trim();
    let tag = bare.replace('_', "-");
    valid_locale(&tag).then_some(tag)
}

fn nearest_discord_locale(tag: &str) -> &'static str {
    let language = tag.split('-').next().unwrap_or_default();
    let traditional = ["Hant", "TW", "HK", "MO"].iter().any(|part| {
        tag.split('-')
            .skip(1)
            .any(|have| have.eq_ignore_ascii_case(part))
    });
    let regional = tag.contains('-');
    let language = match language.to_ascii_lowercase().as_str() {
        "zh" if traditional => return "zh-TW",
        "es" if regional && !tag.eq_ignore_ascii_case("es-ES") => return "es-419",
        "nb" | "nn" => "no".to_owned(),
        other => other.to_owned(),
    };
    DISCORD_LOCALES
        .iter()
        .find(|known| known.eq_ignore_ascii_case(tag))
        .or_else(|| {
            DISCORD_LOCALES
                .iter()
                .find(|known| known.split('-').next() == Some(language.as_str()))
        })
        .copied()
        .unwrap_or(FALLBACK_LOCALE)
}

fn weighted(tags: &[String]) -> String {
    let mut header = String::new();
    for (index, tag) in tags.iter().enumerate() {
        if index == 0 {
            header.push_str(tag);
        } else {
            header.push_str(&format!(
                ",{tag};q=0.{}",
                10usize.saturating_sub(index).max(1)
            ));
        }
    }
    header
}

struct LocaleIdentity {
    locale: String,
    accept_language: String,
    discord_locale: &'static str,
    timezone: String,
}

fn read_timezone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim().trim_start_matches(':');
        if valid_timezone(tz) {
            return tz.to_owned();
        }
    }
    #[cfg(unix)]
    if let Ok(target) = std::fs::read_link("/etc/localtime")
        && let Some(text) = target.to_str()
        && let Some((_, zone)) = text.rsplit_once("zoneinfo/")
        && valid_timezone(zone)
    {
        return zone.to_owned();
    }
    FALLBACK_TIMEZONE.to_owned()
}

fn locale_identity() -> &'static LocaleIdentity {
    static IDENTITY: OnceLock<LocaleIdentity> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        let mut tags = Vec::new();
        for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
            if let Ok(value) = std::env::var(var) {
                for entry in value.split(':').take(8) {
                    if let Some(tag) = normalize_env_locale(entry)
                        && !tags.contains(&tag)
                        && tags.len() < MAX_LANGUAGES
                    {
                        tags.push(tag);
                    }
                }
            }
        }
        if tags.is_empty() {
            tags.push(FALLBACK_LOCALE.to_owned());
        }
        LocaleIdentity {
            accept_language: weighted(&tags),
            discord_locale: nearest_discord_locale(&tags[0]),
            locale: tags.swap_remove(0),
            timezone: read_timezone(),
        }
    })
}

pub fn system_locale() -> &'static str {
    &locale_identity().locale
}

pub fn accept_language() -> &'static str {
    &locale_identity().accept_language
}

pub fn discord_locale() -> &'static str {
    locale_identity().discord_locale
}

pub fn timezone() -> &'static str {
    &locale_identity().timezone
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn uuid(mask: [u8; 16]) -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        return String::new();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes
        .iter()
        .zip(mask)
        .map(|(byte, mask)| format!("{:02x}", byte & mask))
        .collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn launch_id() -> &'static str {
    static ID: LazyLock<String> = LazyLock::new(|| uuid([0xff; 16]));
    &ID
}

fn launch_signature() -> &'static str {
    const UNMODIFIED: [u8; 16] = [
        0xff, 0x7f, 0xef, 0xef, 0xf7, 0xef, 0xf7, 0xff, 0xdf, 0x7e, 0xff, 0xbf, 0xfe, 0xff, 0xf7,
        0xff,
    ];
    static SIGNATURE: LazyLock<String> = LazyLock::new(|| uuid(UNMODIFIED));
    &SIGNATURE
}

fn base_fields() -> Vec<(&'static str, String)> {
    let os = &*OS;
    let mut fields: Vec<(&str, String)> = vec![
        ("os", json_string(os_name())),
        ("browser", json_string(browser())),
        ("release_channel", json_string("stable")),
        ("client_version", json_string(desktop_version())),
        ("os_version", json_string(&os.version)),
        ("os_version_is_release", "true".into()),
    ];
    if let Some(sdk) = &os.sdk {
        fields.push(("os_sdk_version", json_string(sdk)));
    }
    fields.extend([
        ("os_arch", json_string(arch())),
        ("app_arch", json_string(arch())),
        ("system_locale", json_string(system_locale())),
        ("has_client_mods", "false".into()),
        ("client_launch_id", json_string(launch_id())),
        ("browser_user_agent", json_string(&user_agent())),
        ("browser_version", json_string(browser_version())),
    ]);
    if let Some(linux) = &os.linux {
        fields.push(("window_manager", json_string(&linux.window_manager)));
        if let Some(distro) = &linux.distro {
            fields.push(("distro", json_string(distro)));
        }
        fields.push((
            "runtime_environment",
            json_string(linux.runtime_environment),
        ));
        fields.push(("display_server", json_string(&linux.display_server)));
    }
    if let Some(revision) = &os.build_revision {
        fields.push(("os_build_revision", json_string(revision)));
    }
    fields.push(("client_build_number", client_build_number().to_string()));
    if cfg!(target_os = "macos") {
        fields.push(("native_build_number", MACOS_NATIVE_BUILD_NUMBER.to_string()));
    }
    fields.push(("client_event_source", "null".into()));
    fields.push(("launch_signature", json_string(launch_signature())));
    fields
}

fn object(fields: Vec<(&'static str, String)>) -> String {
    let body: Vec<String> = fields
        .into_iter()
        .map(|(key, value)| format!("\"{key}\":{value}"))
        .collect();
    format!("{{{}}}", body.join(","))
}

pub fn properties() -> String {
    let mut fields = base_fields();
    fields.push(("client_app_state", json_string("focused")));
    object(fields)
}

pub fn super_properties() -> String {
    base64(properties().as_bytes())
}

static INSTALLATION: RwLock<Option<String>> = RwLock::new(None);

pub fn installation_id() -> Option<String> {
    INSTALLATION.read().ok()?.clone()
}

pub fn set_installation_id(id: &str) -> bool {
    let valid = (1..=256).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic());
    if valid && let Ok(mut slot) = INSTALLATION.write() {
        *slot = Some(id.to_owned());
    }
    valid
}

fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let word = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((word >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Inserts desktop headers for remote Discord requests unless the caller's configured headers
/// already set that header name.
pub fn apply_desktop_headers(
    headers: &mut HeaderMap,
    referer: &'static str,
    origin: Option<&'static str>,
) {
    let insert_if_absent = |map: &mut HeaderMap, name: HeaderName, value: HeaderValue| {
        if !map.contains_key(&name) {
            map.insert(name, value);
        }
    };
    if let Ok(value) = HeaderValue::from_str(&user_agent()) {
        insert_if_absent(headers, USER_AGENT, value);
    }
    if let Ok(value) = HeaderValue::from_str(&super_properties()) {
        insert_if_absent(
            headers,
            HeaderName::from_static("x-super-properties"),
            value,
        );
    }
    insert_if_absent(
        headers,
        HeaderName::from_static("x-discord-locale"),
        HeaderValue::from_static(discord_locale()),
    );
    if let Ok(value) = HeaderValue::from_str(timezone()) {
        insert_if_absent(
            headers,
            HeaderName::from_static("x-discord-timezone"),
            value,
        );
    }
    if let Ok(value) = HeaderValue::from_str(accept_language()) {
        insert_if_absent(headers, ACCEPT_LANGUAGE, value);
    }
    insert_if_absent(headers, REFERER, HeaderValue::from_static(referer));
    if let Some(origin) = origin {
        insert_if_absent(headers, ORIGIN, HeaderValue::from_static(origin));
    }
    insert_if_absent(headers, ACCEPT, HeaderValue::from_static("*/*"));
    insert_if_absent(
        headers,
        HeaderName::from_static("x-debug-options"),
        HeaderValue::from_static("bugReporterEnabled"),
    );
    insert_if_absent(
        headers,
        HeaderName::from_static("sec-fetch-dest"),
        HeaderValue::from_static("empty"),
    );
    insert_if_absent(
        headers,
        HeaderName::from_static("sec-fetch-mode"),
        HeaderValue::from_static("cors"),
    );
    insert_if_absent(
        headers,
        HeaderName::from_static("sec-fetch-site"),
        HeaderValue::from_static("same-origin"),
    );
    for (name, value) in client_hints() {
        if let Ok(value) = HeaderValue::from_str(&value) {
            insert_if_absent(headers, HeaderName::from_static(name), value);
        }
    }
    insert_if_absent(
        headers,
        HeaderName::from_static("priority"),
        HeaderValue::from_static("u=1, i"),
    );
    if let Some(installation) = installation_id()
        && let Ok(value) = HeaderValue::from_str(&installation)
    {
        insert_if_absent(headers, HeaderName::from_static("x-installation-id"), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_version_comes_from_the_registry() {
        let os = read_os();
        let parts: Vec<&str> = os.version.split('.').collect();
        assert_eq!(parts.len(), 3, "{}", os.version);
        assert!(parts.iter().all(|part| part.parse::<u32>().is_ok()));
        assert_eq!(os.sdk.as_deref(), parts.get(2).copied());
        assert!(os.build_revision.is_some_and(|rev| rev.parse::<u32>().is_ok()));
    }

    #[test]
    fn build_number_is_adopted_only_from_a_plausible_page() {
        let page = |value: &str| {
            format!(r#"<script>window.GLOBAL_ENV = {{"BUILD_NUMBER":{value},"X":1}}"#)
        };
        let before = client_build_number();
        for refused in [
            String::new(),
            page("677696"),
            page("\"\""),
            page("\"12\""),
            page("\"-677696\""),
            page("\"677696e9\""),
            page("\"999999999999999999\""),
            page("\"677696"),
        ] {
            assert!(!adopt_build_number(&refused), "{refused}");
        }
        assert_eq!(client_build_number(), before);
        let newer = before + 7;
        assert!(adopt_build_number(&page(&format!("\"{newer}\""))));
        assert_eq!(client_build_number(), newer);
        assert!(adopt_build_number(&page(&format!("\"{}\"", before + 1))));
        assert_eq!(client_build_number(), newer);
    }

    #[test]
    fn base64_and_json_escaping_are_valid() {
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(json_string("a\"b\\c\u{1}"), r#""a\"b\\c\u0001""#);
        assert!(super_properties().len() > 32);
    }
}
