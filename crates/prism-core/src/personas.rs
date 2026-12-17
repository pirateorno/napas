//! Groups and Personas: one person's identity across services, fully isolated on disk.
//!
//! Group → Persona → accounts. Each Persona has its own folder with its own `StorageEngine`,
//! Telegram session and module settings; only the active one runs, the rest use no RAM or sockets.
//! Folder names are random IDs and the names live in `personas.json`, sealed with the vault key.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const FILE: &str = "personas.json";
/// The Persona that owns the data that predates Personas, stored in the profile root itself.
const MAIN: &str = "main";
const MAX_NAME: usize = 40;
/// Marker colors, one per group in creation order (DESIGN.md accents).
pub const GROUP_COLORS: [u32; 6] = [0x5b8cff, 0x3ecf8e, 0xf5a524, 0xf06292, 0xa78bfa, 0x22d3ee];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Persona {
    pub id: String,
    pub name: String,
    /// Passport: everything this Persona's network traffic must go through.
    #[serde(default)]
    pub passport: Passport,
}

/// The Persona's legend. Only fields that Prism already enforces live here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Passport {
    /// `socks5://[user:pass@]host:port`. When set, Telegram connects only through it: if the
    /// proxy is down the Persona stays offline, there is no direct fallback.
    #[serde(default)]
    pub proxy: Option<String>,
    /// Ghost mode: chats are read without read receipts or typing status.
    #[serde(default)]
    pub ghost: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub personas: Vec<Persona>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    pub groups: Vec<Group>,
    pub active: String,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            groups: vec![Group {
                id: MAIN.into(),
                name: "Основа".into(),
                color: GROUP_COLORS[0],
                personas: vec![Persona { id: MAIN.into(), name: "Основной".into(), passport: Passport::default() }],
            }],
            active: MAIN.into(),
        }
    }
}

impl Registry {
    pub fn load(root: &Path) -> io::Result<Self> {
        let bytes = match std::fs::read(root.join(FILE)) {
            Ok(bytes) => crate::vault::unseal(bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let registry: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        // IDs become folder names: refuse anything but our own (a file could be swapped on disk).
        let valid = registry.groups.iter().flat_map(|group| &group.personas).all(|persona| valid_id(&persona.id))
            && registry.persona(&registry.active).is_some();
        if !valid {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "повреждён список персон"));
        }
        Ok(registry)
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        std::fs::create_dir_all(root)?;
        let json = serde_json::to_vec(self).map_err(io::Error::other)?;
        crate::storage::persist(&root.join(FILE), &[&crate::vault::seal(&json)?])
    }

    /// The Persona's own folder: the root for the original Persona, `personas/<id>` otherwise.
    pub fn directory(root: &Path, persona: &str) -> PathBuf {
        if persona == MAIN { root.to_path_buf() } else { root.join("personas").join(persona) }
    }

    pub fn persona(&self, id: &str) -> Option<(&Group, &Persona)> {
        self.groups
            .iter()
            .find_map(|group| group.personas.iter().find(|persona| persona.id == id).map(|persona| (group, persona)))
    }

    /// Every Persona in display order as (group, persona).
    pub fn all(&self) -> impl Iterator<Item = (&Group, &Persona)> {
        self.groups.iter().flat_map(|group| group.personas.iter().map(move |persona| (group, persona)))
    }

    /// Adds a Persona to the group with this name, creating the group if needed. Returns its ID.
    pub fn add(&mut self, group: &str, persona: &str) -> Result<String, &'static str> {
        let (group, persona) = (clean(group)?, clean(persona)?);
        let index = match self.groups.iter().position(|existing| existing.name == group) {
            Some(index) => index,
            None => {
                let color = GROUP_COLORS[self.groups.len() % GROUP_COLORS.len()];
                self.groups.push(Group { id: random_id()?, name: group, color, personas: Vec::new() });
                self.groups.len() - 1
            }
        };
        if self.groups[index].personas.iter().any(|existing| existing.name == persona) {
            return Err("Такая персона в группе уже есть");
        }
        let id = random_id()?;
        self.groups[index].personas.push(Persona { id: id.clone(), name: persona, passport: Passport::default() });
        Ok(id)
    }

    /// Sets or clears (empty text) the Persona's proxy after checking it.
    pub fn set_proxy(&mut self, id: &str, proxy: &str) -> Result<(), &'static str> {
        let proxy = proxy.trim();
        let proxy = if proxy.is_empty() { None } else { Some(check_proxy(proxy)?) };
        let persona = self
            .groups
            .iter_mut()
            .flat_map(|group| group.personas.iter_mut())
            .find(|persona| persona.id == id)
            .ok_or("Персона не найдена")?;
        persona.passport.proxy = proxy;
        Ok(())
    }

    pub fn set_ghost(&mut self, id: &str, ghost: bool) -> Result<(), &'static str> {
        self.groups
            .iter_mut()
            .flat_map(|group| group.personas.iter_mut())
            .find(|persona| persona.id == id)
            .ok_or("Персона не найдена")?
            .passport
            .ghost = ghost;
        Ok(())
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), &'static str> {
        let name = clean(name)?;
        let persona = self
            .groups
            .iter_mut()
            .flat_map(|group| group.personas.iter_mut())
            .find(|persona| persona.id == id)
            .ok_or("Персона не найдена")?;
        persona.name = name;
        Ok(())
    }

    /// Forgets a Persona (not the active or original one); empty groups go too. The caller
    /// deletes its folder.
    pub fn remove(&mut self, id: &str) -> Result<(), &'static str> {
        if id == self.active || id == MAIN {
            return Err("Нельзя удалить активную или основную персону");
        }
        for group in &mut self.groups {
            group.personas.retain(|persona| persona.id != id);
        }
        self.groups.retain(|group| !group.personas.is_empty());
        Ok(())
    }
}

fn clean(name: &str) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Введите название");
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err("Название до 40 символов, без служебных знаков");
    }
    Ok(name.to_owned())
}

fn valid_id(id: &str) -> bool {
    id == MAIN || (id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
}

fn random_id() -> Result<String, &'static str> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).map_err(|_| "Нет случайных чисел")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Passport {
    /// `host:port` of the proxy, without the login and password.
    pub fn proxy_host(&self) -> Option<String> {
        let url = url::Url::parse(self.proxy.as_deref()?).ok()?;
        Some(format!("{}:{}", url.host_str()?, url.port()?))
    }
}

/// Accepts only what grammers can dial: SOCKS5 with a host and port, optional login.
fn check_proxy(text: &str) -> Result<String, &'static str> {
    const BAD: &str = "Прокси: socks5://[логин:пароль@]хост:порт";
    let url = url::Url::parse(text).map_err(|_| BAD)?;
    if url.scheme() != "socks5" {
        return Err("Telegram поддерживает только SOCKS5-прокси (socks5://…)");
    }
    if url.host_str().is_none_or(str::is_empty) || url.port().is_none() {
        return Err(BAD);
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err(BAD);
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {

    #[test]
    fn lists_from_before_passports_still_load() {
        let old = r#"{"groups":[{"id":"main","name":"Основа","color":1,"personas":[{"id":"main","name":"Основной"}]}],"active":"main"}"#;
        let mut registry: Registry = serde_json::from_str(old).unwrap();
        assert_eq!(registry.persona("main").unwrap().1.passport, Passport::default());
        registry.set_ghost("main", true).unwrap();
        assert!(registry.persona("main").unwrap().1.passport.ghost);
    }

    #[test]
    fn proxies_are_checked() {
        let mut registry = Registry::default();
        for bad in ["http://1.2.3.4:8080", "socks5://host", "socks5://:1080", "1.2.3.4:1080", "socks5://h:1/x"] {
            assert!(registry.set_proxy("main", bad).is_err(), "{bad}");
        }
        registry.set_proxy("main", " socks5://u:p@127.0.0.1:1080 ").unwrap();
        assert_eq!(registry.persona("main").unwrap().1.passport.proxy.as_deref(), Some("socks5://u:p@127.0.0.1:1080"));
        registry.set_proxy("main", "").unwrap();
        assert_eq!(registry.persona("main").unwrap().1.passport.proxy, None);
    }
    use super::*;

    #[test]
    fn groups_personas_and_folders() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut registry = Registry::load(root).unwrap();
        assert_eq!(Registry::directory(root, &registry.active), root);
        let vanya = registry.add("Бананы", "Ваня").unwrap();
        let biba = registry.add("Бананы", "Биба").unwrap();
        assert_eq!(registry.add("бананы ", "").unwrap_err(), "Введите название");
        assert!(registry.add("Бананы", "Ваня").is_err());
        assert_eq!(registry.groups.len(), 2);
        assert_ne!(registry.groups[0].color, registry.groups[1].color);
        assert_eq!(Registry::directory(root, &vanya), root.join("personas").join(&vanya));
        registry.active = biba.clone();
        assert!(registry.remove(&biba).is_err());
        registry.remove(&vanya).unwrap();
        registry.save(root).unwrap();
        let loaded = Registry::load(root).unwrap();
        assert_eq!(loaded, registry);
        assert_eq!(loaded.persona(&biba).unwrap().0.name, "Бананы");
        assert_eq!(loaded.all().count(), 2);
    }

    #[test]
    fn rejects_ids_that_would_escape_the_profile() {
        let directory = tempfile::tempdir().unwrap();
        let mut registry = Registry::default();
        registry.groups[0].personas.push(Persona { id: "..\\..\\Windows".into(), name: "x".into(), passport: Passport::default() });
        registry.save(directory.path()).unwrap();
        assert!(Registry::load(directory.path()).is_err());
    }
}
