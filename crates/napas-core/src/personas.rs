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

use crate::board_export;

const FILE: &str = "personas.json";
/// The Persona that owns the data that predates Personas, stored in the profile root itself.
/// The original Persona: its data lives at the profile root.
pub const MAIN: &str = "main";
const MAX_NAME: usize = 40;
/// Written to `Group::color`, see there.
pub const GROUP_COLORS: [u32; 6] = [0x5b8cff, 0x3ecf8e, 0xf5a524, 0xf06292, 0xa78bfa, 0x22d3ee];
/// Zones offered for the legend, west to east: the city and its IANA name.
pub const CITIES: [(&str, &str); 36] = [
    ("Паго-Паго", "Pacific/Pago_Pago"),
    ("Гонолулу", "Pacific/Honolulu"),
    ("Анкоридж", "America/Anchorage"),
    ("Лос-Анджелес", "America/Los_Angeles"),
    ("Денвер", "America/Denver"),
    ("Чикаго", "America/Chicago"),
    ("Нью-Йорк", "America/New_York"),
    ("Галифакс", "America/Halifax"),
    ("Сент-Джонс", "America/St_Johns"),
    ("Сан-Паулу", "America/Sao_Paulo"),
    ("Азоры", "Atlantic/Azores"),
    ("Лондон", "Europe/London"),
    ("Берлин", "Europe/Berlin"),
    ("Варшава", "Europe/Warsaw"),
    ("Киев", "Europe/Kyiv"),
    ("Хельсинки", "Europe/Helsinki"),
    ("Стамбул", "Europe/Istanbul"),
    ("Москва", "Europe/Moscow"),
    ("Тегеран", "Asia/Tehran"),
    ("Дубай", "Asia/Dubai"),
    ("Тбилиси", "Asia/Tbilisi"),
    ("Ташкент", "Asia/Tashkent"),
    ("Дели", "Asia/Kolkata"),
    ("Катманду", "Asia/Kathmandu"),
    ("Бишкек", "Asia/Bishkek"),
    ("Бангкок", "Asia/Bangkok"),
    ("Пекин", "Asia/Shanghai"),
    ("Сингапур", "Asia/Singapore"),
    ("Токио", "Asia/Tokyo"),
    ("Сеул", "Asia/Seoul"),
    ("Дарвин", "Australia/Darwin"),
    ("Сидней", "Australia/Sydney"),
    ("Нумеа", "Pacific/Noumea"),
    ("Окленд", "Pacific/Auckland"),
    ("Нукуалофа", "Pacific/Tongatapu"),
    ("Киритимати", "Pacific/Kiritimati"),
];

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
    /// The legend's IANA time zone, so daylight saving follows by itself; None means this PC's.
    #[serde(default)]
    pub zone: Option<String>,
    /// A fixed offset in minutes from lists made before `zone`; used only without it.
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
    /// Shown nowhere; kept because Napas 0.3.1 and older cannot read a list without it.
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
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Folders of other Personas with no list: it was lost, and the proxies with it.
                // The default list would connect directly.
                if crate::vault::was_opened() && has_folders(root)? {
                    return Err(io::Error::new(error.kind(), "personas.json пропал, а папки персон есть"));
                }
                return Ok(Self::default());
            }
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

    /// Adds an empty group. Returns its ID.
    pub fn add_group(&mut self, name: &str) -> Result<String, &'static str> {
        let name = self.free_group_name(name, None)?;
        let color = GROUP_COLORS[self.groups.len() % GROUP_COLORS.len()];
        let id = random_id()?;
        self.groups.push(Group { id: id.clone(), name, color, personas: Vec::new() });
        Ok(id)
    }

    pub fn rename_group(&mut self, id: &str, name: &str) -> Result<(), &'static str> {
        let name = self.free_group_name(name, Some(id))?;
        self.groups.iter_mut().find(|group| group.id == id).ok_or("Группа не найдена")?.name = name;
        Ok(())
    }

    /// Writes the group into a `.napas` file under its own password: names and passports, proxy
    /// logins included. Accounts stay: Telegram drops a session that is used from two places.
    pub fn save_group(&self, id: &str, to: &Path, password: &[u8]) -> io::Result<()> {
        let group = self.groups.iter().find(|group| group.id == id).ok_or(io::ErrorKind::NotFound)?;
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(group).map_err(io::Error::other)?);
        crate::storage::persist(to, &[&board_export::lock(ARCHIVE, board_export::COST, &plain, password)?])
    }

    /// Adds a group from a file, with ids of its own and every value checked like a typed one.
    /// After an error the list may hold a part of it, so it is called on a copy. Returns its ID.
    pub fn import_group(&mut self, group: Group) -> Result<String, &'static str> {
        const BAD: &str = "Группа в архиве повреждена";
        if group.personas.len() > MAX_IMPORTED {
            return Err(BAD);
        }
        let name = clean(&group.name)?;
        let numbered = |number| format!("{} ({number})", name.chars().take(MAX_NAME - 6).collect::<String>());
        let id = std::iter::once(name.clone())
            .chain((2..1000).map(numbered))
            .find_map(|name| self.add_group(&name).ok())
            .ok_or("Такая группа уже есть")?;
        for persona in group.personas {
            let own = Persona { id: random_id()?, name: clean(&persona.name)?, passport: Passport::default() };
            let (own_id, passport) = (own.id.clone(), persona.passport);
            self.groups.last_mut().ok_or(BAD)?.personas.push(own);
            self.set_proxy(&own_id, passport.proxy.as_deref().unwrap_or_default())?;
            self.set_zone(&own_id, passport.zone.as_deref())?;
            self.set_sleep(&own_id, passport.sleep)?;
            self.set_ghost(&own_id, passport.ghost)?;
            self.passport_mut(&own_id)?.utc_offset_minutes =
                passport.utc_offset_minutes.filter(|minutes| (-14 * 60..=14 * 60).contains(minutes));
        }
        Ok(id)
    }

    /// Only an empty group goes: a Persona is deleted by itself, with its folder.
    pub fn remove_group(&mut self, id: &str) -> Result<(), &'static str> {
        let index = self.groups.iter().position(|group| group.id == id).ok_or("Группа не найдена")?;
        if !self.groups[index].personas.is_empty() {
            return Err("В группе есть персоны");
        }
        self.groups.remove(index);
        Ok(())
    }

    /// `add` finds a group by its name, so names stay unique.
    fn free_group_name(&self, name: &str, own: Option<&str>) -> Result<String, &'static str> {
        let name = clean(name)?;
        if self.groups.iter().any(|group| group.name == name && Some(group.id.as_str()) != own) {
            return Err("Такая группа уже есть");
        }
        Ok(name)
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

    /// Sets the legend's IANA zone; None means this PC's.
    pub fn set_zone(&mut self, id: &str, zone: Option<&str>) -> Result<(), &'static str> {
        if zone.is_some_and(|zone| zone_offset(zone, 0).is_none()) {
            return Err("Неизвестный часовой пояс");
        }
        let passport = self.passport_mut(id)?;
        passport.zone = zone.map(str::to_owned);
        passport.utc_offset_minutes = None;
        Ok(())
    }

    /// Sets when the legend sleeps, as `Passport::sleep`; None means never.
    pub fn set_sleep(&mut self, id: &str, sleep: Option<[u16; 2]>) -> Result<(), &'static str> {
        if sleep.is_some_and(|[from, to]| from == to || from.max(to) >= 24 * 60) {
            return Err("Время сна и пробуждения должно отличаться");
        }
        self.passport_mut(id)?.sleep = sleep;
        Ok(())
    }

    fn passport_mut(&mut self, id: &str) -> Result<&mut Passport, &'static str> {
        self.groups
            .iter_mut()
            .flat_map(|group| group.personas.iter_mut())
            .find(|persona| persona.id == id)
            .map(|persona| &mut persona.passport)
            .ok_or("Персона не найдена")
    }

    pub fn set_ghost(&mut self, id: &str, ghost: bool) -> Result<(), &'static str> {
        self.passport_mut(id)?.ghost = ghost;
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

    /// Forgets a Persona (not the active or original one); its group stays. The caller
    /// deletes its folder.
    pub fn remove(&mut self, id: &str) -> Result<(), &'static str> {
        if id == self.active || id == MAIN {
            return Err("Нельзя удалить активную или основную персону");
        }
        for group in &mut self.groups {
            group.personas.retain(|persona| persona.id != id);
        }
        Ok(())
    }
}

const ARCHIVE: &[u8; 12] = b"NAPAS-GROUP1";
/// More people than anybody keeps in a group; a hostile file could hold a million.
const MAX_IMPORTED: usize = 200;

/// The group in a file of `Registry::save_group`, not yet checked. Slow: Argon2.
pub fn open_group(from: &Path, password: &[u8]) -> io::Result<Group> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(from)?.take(board_export::MAX_ARCHIVE as u64 + 1).read_to_end(&mut bytes)?;
    let plain = board_export::unlock(ARCHIVE, &bytes, password)?;
    serde_json::from_slice(&plain).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "группа в архиве повреждена"))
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

fn has_folders(root: &Path) -> io::Result<bool> {
    match std::fs::read_dir(root.join("personas")) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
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
        let offset = i64::from(self.offset_seconds(now, local_offset));
        let minute = (now + offset).rem_euclid(86_400) / 60;
        let (from, to) = (i64::from(from), i64::from(to));
        let asleep = if from < to { (from..to).contains(&minute) } else { minute >= from || minute < to };
        if !asleep {
            return None;
        }
        let until_wake = (to - minute).rem_euclid(24 * 60);
        // In a named zone the clock may change during the night: the wake-up is a time on that clock.
        if let Some(zone) = self.zone.as_deref().and_then(|zone| jiff::tz::TimeZone::get(zone).ok()) {
            let at = zone.to_datetime(jiff::Timestamp::from_second(now).ok()?);
            let day = if to > minute { at.date() } else { at.date().tomorrow().ok()? };
            let wake = zone.to_ambiguous_timestamp(day.at((to / 60) as i8, (to % 60) as i8, 0, 0)).compatible().ok()?;
            return Some(wake.as_second());
        }
        // Wake at the start of the `to` minute.
        Some(now - (now + offset).rem_euclid(60) + until_wake * 60)
    }

    /// The legend's UTC offset at `now`; `local_offset` is this PC's.
    pub fn offset_seconds(&self, now: i64, local_offset: i32) -> i32 {
        self.zone
            .as_deref()
            .and_then(|zone| zone_offset(zone, now))
            .or(self.utc_offset_minutes.map(|minutes| minutes * 60))
            .unwrap_or(local_offset)
    }

    /// The legend's zone for the settings: `Киев · UTC+2`, `UTC+3`, or empty for this PC's zone.
    pub fn zone_text(&self, now: i64) -> String {
        match &self.zone {
            Some(zone) => {
                let city = CITIES.iter().find(|(_, name)| name == zone).map_or(zone.as_str(), |(city, _)| city);
                format!("{city} · {}", offset_text(self.offset_seconds(now, 0)))
            }
            None => self.utc_offset_minutes.map_or_else(String::new, |minutes| offset_text(minutes * 60)),
        }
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

/// UTC offset in seconds of an IANA zone at `now` (unix seconds).
pub fn zone_offset(zone: &str, now: i64) -> Option<i32> {
    let zone = jiff::tz::TimeZone::get(zone).ok()?;
    Some(zone.to_offset(jiff::Timestamp::from_second(now).ok()?).seconds())
}

/// `UTC+3`, `UTC-5:30`.
pub fn offset_text(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.abs() / 60;
    let (hours, rest) = (minutes / 60, minutes % 60);
    if rest == 0 { format!("UTC{sign}{hours}") } else { format!("UTC{sign}{hours}:{rest:02}") }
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
    fn a_group_travels_in_a_file_without_its_accounts() {
        let mut registry = Registry::default();
        let id = registry.add("Работа", "Аня").unwrap();
        registry.set_proxy(&id, "socks5://user:secret@127.0.0.1:9050").unwrap();
        registry.set_zone(&id, Some("Asia/Tokyo")).unwrap();
        registry.set_sleep(&id, Some([1380, 420])).unwrap();
        registry.set_ghost(&id, true).unwrap();
        let group = registry.groups[1].clone();

        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("work.napas");
        registry.save_group(&group.id, &file, b"password").unwrap();
        assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains("secret"));
        assert!(open_group(&file, b"wrong").is_err());
        let opened = open_group(&file, b"password").unwrap();
        assert_eq!(opened, group);

        // Next to the original: another name and other ids, the same passport.
        registry.import_group(opened).unwrap();
        let copy = &registry.groups[2];
        assert_eq!(copy.name, "Работа (2)");
        assert_eq!(copy.personas[0].passport, group.personas[0].passport);
        assert!(copy.id != group.id && copy.personas[0].id != id);

        let broken = |change: fn(&mut Persona)| {
            let mut group = group.clone();
            change(&mut group.personas[0]);
            registry.clone().import_group(group)
        };
        assert!(broken(|persona| persona.passport.proxy = Some("http://evil:80".into())).is_err());
        assert!(broken(|persona| persona.passport.zone = Some("Mars/Base".into())).is_err());
        assert!(broken(|persona| persona.passport.sleep = Some([0, 9999])).is_err());
        assert!(broken(|persona| persona.name = "\n".into()).is_err());
        assert!(broken(|persona| persona.id = "../..".into()).is_ok(), "its id is never used");
    }


    #[test]
    fn sleep_window_in_the_legends_zone() {
        let mut registry = Registry::default();
        for sleep in [[420, 420], [0, 1440]] {
            assert!(registry.set_sleep("main", Some(sleep)).is_err(), "{sleep:?}");
        }
        assert!(registry.set_zone("main", Some("Mars/Base")).is_err());
        registry.set_zone("main", Some("Europe/Moscow")).unwrap();
        registry.set_sleep("main", Some([23 * 60, 7 * 60])).unwrap();
        let passport = registry.persona("main").unwrap().1.passport.clone();
        assert_eq!((passport.zone_text(0), passport.sleep_text()), ("Москва · UTC+3".into(), "23:00-07:00".into()));
        // 2030-01-01 00:00 UTC is 03:00 for the legend: asleep until 07:00 legend = 04:00 UTC.
        let midnight_utc = 1_893_456_000;
        assert_eq!(passport.asleep_until(midnight_utc, 0), Some(midnight_utc + 4 * 3600));
        // 12:00 UTC = 15:00 legend: awake. 20:30 UTC = 23:30 legend: asleep until 04:00 UTC next day.
        assert_eq!(passport.asleep_until(midnight_utc + 12 * 3600, 0), None);
        assert_eq!(passport.asleep_until(midnight_utc + 20 * 3600 + 1800, 0), Some(midnight_utc + 28 * 3600));
        // A daytime window that does not wrap, in this PC's zone (+1 h).
        registry.set_zone("main", None).unwrap();
        registry.set_sleep("main", Some([13 * 60, 14 * 60])).unwrap();
        let passport = registry.persona("main").unwrap().1.passport.clone();
        assert_eq!(passport.asleep_until(midnight_utc + 12 * 3600 + 30, 3600), Some(midnight_utc + 13 * 3600));
        assert_eq!(passport.asleep_until(midnight_utc + 13 * 3600, 3600), None);
        assert_eq!(offset_text(-330 * 60), "UTC-5:30");
    }

    #[test]
    fn the_wake_up_follows_a_clock_change_during_the_night() {
        let passport = Passport { zone: Some("Europe/Kyiv".into()), sleep: Some([23 * 60, 7 * 60]), ..Default::default() };
        // 2030-03-30 22:00 UTC is midnight in Kyiv; at 03:00 the clock jumps to 04:00, so 07:00 is 04:00 UTC.
        let midnight = 1_901_138_400;
        assert_eq!(passport.asleep_until(midnight, 0), Some(midnight + 6 * 3600));
    }

    #[test]
    fn every_city_resolves_and_kyiv_follows_daylight_saving() {
        for (city, zone) in CITIES {
            assert!(zone_offset(zone, 0).is_some(), "{city}");
        }
        // 2030-01-01 and 2030-07-01.
        assert_eq!(zone_offset("Europe/Kyiv", 1_893_456_000), Some(2 * 3600));
        assert_eq!(zone_offset("Europe/Kyiv", 1_909_094_400), Some(3 * 3600));
        // A list saved with a fixed offset keeps it.
        let old: Passport = serde_json::from_str(r#"{"utc_offset_minutes":180}"#).unwrap();
        assert_eq!((old.offset_seconds(0, 0), old.zone_text(0)), (3 * 3600, "UTC+3".into()));
    }

    #[test]
    fn groups_live_without_personas() {
        let directory = tempfile::tempdir().unwrap();
        let mut registry = Registry::default();
        let games = registry.add_group("Игры").unwrap();
        assert!(registry.add_group("Игры").is_err());
        assert!(registry.rename_group(&games, "Основа").is_err());
        registry.rename_group(&games, "Игры").unwrap();
        registry.save(directory.path()).unwrap();
        assert_eq!(Registry::load(directory.path()).unwrap(), registry);
        let anya = registry.add("Игры", "Аня").unwrap();
        assert!(registry.remove_group(&games).is_err());
        registry.remove(&anya).unwrap();
        registry.remove_group(&games).unwrap();
        assert_eq!(registry.groups.len(), 1);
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

