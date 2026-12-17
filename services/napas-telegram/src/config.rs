use std::{
    collections::HashMap,
    env, io,
    path::{Path, PathBuf},
};

use crate::{Result, TelegramError};

const API_ID: &str = "PRISM_TG_API_ID";
const API_HASH: &str = "PRISM_TG_API_HASH";

#[derive(Clone)]
pub struct TelegramConfig {
    pub(crate) api_id: i32,
    pub(crate) api_hash: String,
}

impl TelegramConfig {
    pub fn new(api_id: i32, api_hash: impl Into<String>) -> Result<Self> {
        let api_hash = api_hash.into();
        let api_hash = api_hash.trim();
        if api_id <= 0 {
            return Err(TelegramError::InvalidConfig(API_ID));
        }
        if api_hash.len() != 32 || !api_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(TelegramError::InvalidConfig(API_HASH));
        }
        Ok(Self {
            api_id,
            api_hash: api_hash.to_owned(),
        })
    }

    /// Reads the process environment first, then the configured dotenv file or the local defaults.
    /// Leaves the process environment untouched.
    pub fn from_env() -> Result<Self> {
        let api_id = read_var(API_ID)?;
        let api_hash = read_var(API_HASH)?;
        if api_id.is_some() && api_hash.is_some() {
            return Self::from_values(api_id.as_deref(), api_hash.as_deref());
        }

        let explicit = env::var_os("PRISM_ENV_FILE").map(PathBuf::from);
        let executable = env::current_exe().ok();
        let values = match explicit {
            Some(path) => read_file(&path, false)?,
            None => {
                let local = read_file(Path::new(".env"), true)?;
                if local.is_empty() {
                    executable
                        .as_deref()
                        .and_then(dotenv_near_executable)
                        .map_or(Ok(local), |path| read_file(&path, false))?
                } else {
                    local
                }
            }
        };
        Self::from_values(
            api_id
                .as_deref()
                .or_else(|| values.get(API_ID).map(String::as_str)),
            api_hash
                .as_deref()
                .or_else(|| values.get(API_HASH).map(String::as_str)),
        )
    }

    /// Reads the specified dotenv file without overriding its keys from the process environment.
    pub fn from_env_file(path: impl AsRef<Path>) -> Result<Self> {
        let values = read_file(path.as_ref(), false)?;
        Self::from_values(
            values.get(API_ID).map(String::as_str),
            values.get(API_HASH).map(String::as_str),
        )
    }

    fn from_values(api_id: Option<&str>, api_hash: Option<&str>) -> Result<Self> {
        let api_id = api_id
            .ok_or(TelegramError::MissingConfig(API_ID))?
            .trim()
            .parse()
            .map_err(|_| TelegramError::InvalidConfig(API_ID))?;
        Self::new(
            api_id,
            api_hash.ok_or(TelegramError::MissingConfig(API_HASH))?,
        )
    }
}

fn dotenv_near_executable(executable: &Path) -> Option<PathBuf> {
    let directory = executable.parent()?;
    let adjacent = directory.join(".env");
    if adjacent.is_file() {
        return Some(adjacent);
    }
    directory
        .ancestors()
        .find(|dir| dir.join("crates/napas-client/Cargo.toml").is_file())
        .map(|dir| dir.join(".env"))
        .filter(|path| path.is_file())
}

fn read_var(key: &'static str) -> Result<Option<String>> {
    match env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(TelegramError::InvalidConfig(key)),
    }
}

fn read_file(path: &Path, optional: bool) -> Result<HashMap<String, String>> {
    let iter = match dotenvy::from_path_iter(path) {
        Ok(iter) => iter,
        Err(dotenvy::Error::Io(error)) if optional && error.kind() == io::ErrorKind::NotFound => {
            return Ok(HashMap::new());
        }
        Err(_) => return Err(TelegramError::EnvFile(path.into())),
    };
    let mut values = HashMap::new();
    for entry in iter {
        let (key, value) = entry.map_err(|_| TelegramError::EnvFile(path.into()))?;
        if matches!(key.as_str(), API_ID | API_HASH) {
            values.insert(key, value);
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn reads_telegram_credentials_from_dotenv() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        write!(
            file,
            "# Telegram\nUNRELATED=value\nexport {API_ID}=12345\n{API_HASH}='0123456789abcdef0123456789abcdef' # comment\n"
        )
        .unwrap();
        let config = TelegramConfig::from_env_file(file.path()).unwrap();
        assert_eq!(config.api_id, 12345);
        assert_eq!(config.api_hash, "0123456789abcdef0123456789abcdef");
    }

    #[test]
    fn reports_missing_and_invalid_dotenv_values() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "{API_ID}=123").unwrap();
        assert!(matches!(
            TelegramConfig::from_env_file(file.path()),
            Err(TelegramError::MissingConfig(API_HASH))
        ));
        writeln!(file, "{API_HASH}=bad-hash").unwrap();
        assert!(matches!(
            TelegramConfig::from_env_file(file.path()),
            Err(TelegramError::InvalidConfig(API_HASH))
        ));
        assert!(matches!(
            TelegramConfig::from_values(Some("-1"), Some("ignored")),
            Err(TelegramError::InvalidConfig(API_ID))
        ));
    }

    #[test]
    fn finds_workspace_dotenv_for_an_executable_launched_outside_the_workspace() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        std::fs::create_dir_all(root.join("crates/napas-client")).unwrap();
        std::fs::write(root.join("crates/napas-client/Cargo.toml"), "").unwrap();
        std::fs::write(root.join(".env"), "").unwrap();
        assert_eq!(
            dotenv_near_executable(&root.join("target/release/napas-client.exe")),
            Some(root.join(".env")),
        );
    }
}
