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
/// The original Persona: its data lives at the profile root.
pub const MAIN: &str = "main";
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

/// The Persona's legend. Only fields that Napas already enforces live here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Passport {
    /// `socks5://[user:pass@]host:port`. When set, Telegram connects only through it: if the
    /// proxy is down the Persona stays offline, there is no direct fallback.
    #[serde(default)]
    pub proxy: Option<String>,
    /// Ghost mode: chats are read without read receipts or typing status.
    #[serde(default)]
    pub ghost: bool,
    /// The legend's time zone as an offset from UTC in minutes; None means this PC's zone.
    #[serde(default)]
    pub utc_offset_minutes: Option<i32>,
    /// When the legend sleeps, minutes after midnight in the legend's zone: `[from, to)`,
    /// wrapping past midnight when `from > to`.
    #[serde(default)]
    pub sleep: Option<[u16; 2]>,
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
            Ok(bytes) => crate::vault::unseal(&root.join(FILE), bytes)?,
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
        let path = root.join(FILE);
        crate::storage::persist(&path, &[&crate::vault::seal(&path, &json)?])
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

    /// Sets the legend's zone (`UTC+3`, `-5:30`, empty = this PC) and sleep (`23:00-07:00`, empty = none).
    pub fn set_schedule(&mut self, id: &str, zone: &str, sleep: &str) -> Result<(), &'static str> {
        let zone = parse_zone(zone)?;
        let sleep = parse_sleep(sleep)?;
        let passport = &mut self
            .groups
            .iter_mut()
            .flat_map(|group| group.personas.iter_mut())
            .find(|persona| persona.id == id)
            .ok_or("Персона не найдена")?
            .passport;
        passport.utc_offset_minutes = zone;
        passport.sleep = sleep;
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
    /// If the legend is asleep at `now` (unix seconds; `local_offset` is this PC's UTC offset
    /// in seconds, used when the legend has no zone), the unix time it wakes up.
    pub fn asleep_until(&self, now: i64, local_offset: i32) -> Option<i64> {
        let [from, to] = self.sleep?;
        let offset = self.utc_offset_minutes.map_or(i64::from(local_offset), |minutes| i64::from(minutes) * 60);
        let minute = (now + offset).rem_euclid(86_400) / 60;
        let (from, to) = (i64::from(from), i64::from(to));
        let asleep = if from < to { (from..to).contains(&minute) } else { minute >= from || minute < to };
        if !asleep {
            return None;
        }
        let until_wake = (to - minute).rem_euclid(24 * 60);
        // Wake at the start of the `to` minute.
        Some(now - (now + offset).rem_euclid(60) + until_wake * 60)
    }

    /// The legend's time zone as text: `UTC+3`, `UTC-5:30`, or empty for this PC's zone.
    pub fn zone_text(&self) -> String {
        self.utc_offset_minutes.map_or_else(String::new, |minutes| {
            let sign = if minutes < 0 { '-' } else { '+' };
            let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
            if rest == 0 { format!("UTC{sign}{hours}") } else { format!("UTC{sign}{hours}:{rest:02}") }
        })
    }

    /// The sleep window as text: `23:00-07:00`, or empty.
    pub fn sleep_text(&self) -> String {
        self.sleep.map_or_else(String::new, |[from, to]| {
            format!("{:02}:{:02}-{:02}:{:02}", from / 60, from % 60, to / 60, to % 60)
        })
    }

    /// `host:port` of the proxy, without the login and password.
    pub fn proxy_host(&self) -> Option<String> {
        let url = url::Url::parse(self.proxy.as_deref()?).ok()?;
        Some(format!("{}:{}", url.host_str()?, url.port()?))
    }
}

fn parse_zone(text: &str) -> Result<Option<i32>, &'static str> {
    const BAD: &str = "Часовой пояс: например UTC+3, UTC-5:30 или пусто";
    let text = text.trim();
    let text = text.strip_prefix("UTC").or_else(|| text.strip_prefix("utc")).unwrap_or(text).trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (sign, rest) = match text.as_bytes()[0] {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (1, text),
    };
    let (hours, minutes) = rest.split_once(':').unwrap_or((rest, "0"));
    let hours: i32 = hours.parse().map_err(|_| BAD)?;
    let minutes: i32 = minutes.parse().map_err(|_| BAD)?;
    if hours > 14 || !(0..60).contains(&minutes) {
        return Err(BAD);
    }
    let total = sign * (hours * 60 + minutes);
    if !(-12 * 60..=14 * 60).contains(&total) {
        return Err(BAD);
    }
    Ok(Some(total))
}

fn parse_sleep(text: &str) -> Result<Option<[u16; 2]>, &'static str> {
    const BAD: &str = "Сон: например 23:00-07:00 или пусто";
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let minute = |part: &str| -> Result<u16, &'static str> {
        let (hours, minutes) = part.trim().split_once(':').ok_or(BAD)?;
        let (hours, minutes): (u16, u16) = (hours.parse().map_err(|_| BAD)?, minutes.parse().map_err(|_| BAD)?);
        if hours > 23 || minutes > 59 {
            return Err(BAD);
        }
        Ok(hours * 60 + minutes)
    };
    let (from, to) = text.split_once(['-', '–']).ok_or(BAD)?;
    let (from, to) = (minute(from)?, minute(to)?);
    if from == to {
        return Err(BAD);
    }
    Ok(Some([from, to]))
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
    // Normalised: `SOCKS5://` becomes `socks5://`, so the link inspector's `socks5h` rewrite holds.
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {

    #[test]
    fn sleep_window_in_the_legends_zone() {
        let mut registry = Registry::default();
        for (zone, sleep) in [("UTC+15", ""), ("+3:75", ""), ("abc", ""), ("", "23:00"), ("", "25:00-07:00"), ("", "07:00-07:00")] {
            assert!(registry.set_schedule("main", zone, sleep).is_err(), "{zone} {sleep}");
        }
        registry.set_schedule("main", "UTC+3", "23:00-07:00").unwrap();
        let passport = registry.persona("main").unwrap().1.passport.clone();
        assert_eq!((passport.zone_text(), passport.sleep_text()), ("UTC+3".into(), "23:00-07:00".into()));
        // 2030-01-01 00:00 UTC is 03:00 for the legend: asleep until 07:00 legend = 04:00 UTC.
        let midnight_utc = 1_893_456_000;
        assert_eq!(passport.asleep_until(midnight_utc, 0), Some(midnight_utc + 4 * 3600));
        // 12:00 UTC = 15:00 legend: awake. 20:30 UTC = 23:30 legend: asleep until 04:00 UTC next day.
        assert_eq!(passport.asleep_until(midnight_utc + 12 * 3600, 0), None);
        assert_eq!(passport.asleep_until(midnight_utc + 20 * 3600 + 1800, 0), Some(midnight_utc + 28 * 3600));
        // A daytime window that does not wrap, in this PC's zone (+1 h).
        registry.set_schedule("main", "", "13:00-14:00").unwrap();
        let passport = registry.persona("main").unwrap().1.passport.clone();
        assert_eq!(passport.asleep_until(midnight_utc + 12 * 3600 + 30, 3600), Some(midnight_utc + 13 * 3600));
        assert_eq!(passport.asleep_until(midnight_utc + 13 * 3600, 3600), None);
        assert_eq!(parse_zone("-5:30"), Ok(Some(-330)));
    }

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

    /// One save of a 20-Persona list (the UI thread does this on every setting change).
    /// `cargo test --release -p napas-core measure_registry_save -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn measure_registry_save() {
        let directory = tempfile::tempdir().unwrap();
        let mut registry = Registry::default();
        for at in 0..20 {
            registry.add("Группа", &format!("Персона {at}")).unwrap();
        }
        let runs = 50;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            registry.save(directory.path()).unwrap();
        }
        println!("MEASURE registry save: {:?}", started.elapsed() / runs);
    }
}

