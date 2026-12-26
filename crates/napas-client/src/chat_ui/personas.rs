//! Group / Persona switcher in the top bar and their page in the settings.
//! Switching stops the current Persona's workers (no RAM or sockets left) and starts the next
//! one's from its own folder.

use std::path::PathBuf;

use makepad_widgets::*;
use napas_core::personas::{CITIES, Passport, Registry, offset_text, zone_offset};

use super::{set_content, set_selected, set_visibility};
use crate::{App, chat_worker};

const MENU_ROW: f64 = 34.0;
const MENU_HEAD: f64 = 26.0;
const SLEEP_PRESETS: [(&[LiveId], [u16; 2]); 3] =
    [(ids!(sleep_early), [1320, 360]), (ids!(sleep_usual), [1380, 420]), (ids!(sleep_late), [0, 480])];

/// The row of the Persona list that is open for editing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Form {
    #[default]
    Closed,
    NewGroup,
    Group(String),
    /// A new Persona in this group.
    New(String),
    Persona(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Switch,
    Zone,
    Sleep([u16; 2]),
}

/// The open form of the Persona page and its menu. List rows are redrawn from here, so a row
/// scrolled out of view keeps what was typed.
#[derive(Default)]
pub(crate) struct PersonaUi {
    form: Form,
    pub(super) name: String,
    /// Empty keeps the saved proxy: its password is not shown back.
    proxy: zeroize::Zeroizing<String>,
    drop_proxy: bool,
    /// The picked zone; the outer None keeps the saved one.
    zone: Option<Option<&'static str>>,
    pub(super) sleep: Option<[u16; 2]>,
    pub(super) ghost: bool,
    /// The next click on «Удалить» erases the Persona.
    confirm: bool,
    focus: bool,
    menu: Option<Menu>,
}

impl PersonaUi {
    pub(super) fn open(&mut self, form: Form, name: &str) {
        *self = Self { form, name: name.to_owned(), focus: true, ..Self::default() };
    }

    pub(crate) fn close(&mut self) {
        *self = Self::default();
    }

    /// Writes the open Persona form into the list.
    fn apply(&self, next: &mut Registry, id: &str) -> Result<(), &'static str> {
        next.rename(id, &self.name)?;
        if self.drop_proxy || !self.proxy.trim().is_empty() {
            next.set_proxy(id, &self.proxy)?;
        }
        if let Some(zone) = self.zone {
            next.set_zone(id, zone)?;
        }
        next.set_sleep(id, self.sleep)?;
        next.set_ghost(id, self.ghost)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    GroupNew,
    Group(usize),
    GroupForm(usize),
    Person(usize, usize),
    PersonForm(usize, usize),
    PersonNew(usize),
}

fn list_rows(registry: &Registry, form: &Form) -> Vec<Row> {
    let mut rows = Vec::new();
    if *form == Form::NewGroup {
        rows.push(Row::GroupNew);
    }
    for (g, group) in registry.groups.iter().enumerate() {
        rows.push(if *form == Form::Group(group.id.clone()) { Row::GroupForm(g) } else { Row::Group(g) });
        for (p, persona) in group.personas.iter().enumerate() {
            rows.push(Row::Person(g, p));
            if *form == Form::Persona(persona.id.clone()) {
                rows.push(Row::PersonForm(g, p));
            }
        }
        if *form == Form::New(group.id.clone()) {
            rows.push(Row::PersonNew(g));
        }
    }
    rows
}

#[cfg(all(feature = "telegram", not(target_os = "android")))]
#[derive(Debug)]
struct GroupOpened(Result<napas_core::personas::Group, String>);

enum Pick {
    Head,
    Persona(String),
    Manage,
    Zone(Option<&'static str>),
}

struct MenuRow {
    text: String,
    detail: String,
    on: bool,
    pick: Pick,
}

fn clock(minutes: i64) -> String {
    let minutes = minutes.rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn summary(passport: &Passport) -> String {
    let mut parts = vec![if passport.proxy.is_some() { "через прокси".to_owned() } else { "без прокси".to_owned() }];
    if passport.sleep.is_some() {
        parts.push(format!("сон {}", passport.sleep_text()));
    }
    if passport.ghost {
        parts.push("призрак".into());
    }
    parts.join(" · ")
}

impl App {
    fn persona_menu_rows(&self) -> Vec<MenuRow> {
        let now = super::unix_millis() / 1000;
        match self.persona_ui.menu {
            Some(Menu::Switch) => {
                let mut rows = Vec::new();
                for group in self.personas.groups.iter().filter(|group| !group.personas.is_empty()) {
                    rows.push(MenuRow { text: group.name.clone(), detail: String::new(), on: false, pick: Pick::Head });
                    rows.extend(group.personas.iter().map(|persona| MenuRow {
                        text: persona.name.clone(),
                        detail: if persona.passport.ghost { "призрак".into() } else { String::new() },
                        on: persona.id == self.personas.active,
                        pick: Pick::Persona(persona.id.clone()),
                    }));
                }
                let text = "Управлять персонами…".to_owned();
                rows.push(MenuRow { text, detail: String::new(), on: false, pick: Pick::Manage });
                rows
            }
            Some(Menu::Zone) => {
                let picked = self.form_zone();
                let local = super::local_offset_seconds();
                let mut rows = vec![MenuRow {
                    text: "Как на ПК".into(),
                    detail: clock((now + i64::from(local)) / 60),
                    on: picked.as_ref().is_some_and(Option::is_none),
                    pick: Pick::Zone(None),
                }];
                rows.extend(CITIES.iter().map(|&(city, zone)| {
                    let offset = zone_offset(zone, now).unwrap_or(0);
                    MenuRow {
                        text: city.into(),
                        detail: format!("{} · {}", offset_text(offset), clock((now + i64::from(offset)) / 60)),
                        on: picked.as_ref().is_some_and(|picked| picked.as_deref() == Some(zone)),
                        pick: Pick::Zone(Some(zone)),
                    }
                }));
                rows
            }
            _ => Vec::new(),
        }
    }

    /// The open form's zone, `Some(None)` for this PC's; None for a fixed offset of an old list.
    fn form_zone(&self) -> Option<Option<String>> {
        if let Some(zone) = self.persona_ui.zone {
            return Some(zone.map(str::to_owned));
        }
        let passport = self.form_passport();
        (passport.zone.is_some() || passport.utc_offset_minutes.is_none()).then_some(passport.zone)
    }

    /// The saved passport of the Persona being edited.
    fn form_passport(&self) -> Passport {
        let Form::Persona(id) = &self.persona_ui.form else { return Passport::default() };
        self.personas.persona(id).map(|(_, persona)| persona.passport.clone()).unwrap_or_default()
    }

    /// Opens a menu under its button, or above it when there is no room.
    fn open_persona_menu(&mut self, cx: &mut Cx, menu: Menu, button: Area) {
        if !button.is_valid(cx) {
            return;
        }
        self.close_persona_menu(cx);
        self.persona_ui.menu = Some(menu);
        let (id, width, height) = if let Menu::Sleep([from, to]) = menu {
            for (list, minute) in [(ids!(sleep_from), from), (ids!(sleep_to), to)] {
                self.ui.portal_list(cx, list).set_first_id_and_scroll((usize::from(minute) / 30).saturating_sub(2), 0.0);
            }
            (ids!(sleep_menu), 340.0, 340.0)
        } else {
            let rows = self.persona_menu_rows();
            let full: f64 = rows.iter().map(|row| if matches!(row.pick, Pick::Head) { MENU_HEAD } else { MENU_ROW }).sum();
            let height = full.min(360.0);
            if let Some(mut menu) = self.ui.view(cx, ids!(persona_menu_box)).borrow_mut() {
                menu.walk.height = Size::Fixed(height);
            }
            let first = rows.iter().position(|row| row.on).unwrap_or(0).saturating_sub(3);
            let first = if full > height { first } else { 0 };
            self.ui.portal_list(cx, ids!(persona_menu_list)).set_first_id_and_scroll(first, 0.0);
            (ids!(persona_menu), 290.0, height + 16.0)
        };
        let rect = button.clipped_rect(cx);
        let below = rect.pos.y + rect.size.y + 6.0;
        let fits = self.chat.window_height <= 0.0 || below + height <= self.chat.window_height - 8.0;
        let y = if fits { below } else { (rect.pos.y - height - 6.0).max(8.0) };
        let x = if self.chat.window_width > 0.0 { rect.pos.x.min(self.chat.window_width - width - 8.0) } else { rect.pos.x };
        let view = self.ui.view(cx, id);
        if let Some(mut view) = view.borrow_mut() {
            view.walk.abs_pos = Some(dvec2(x.max(8.0), y));
        }
        view.set_visible(cx, true);
        self.ui.redraw(cx);
    }

    fn close_persona_menu(&mut self, cx: &mut Cx) {
        self.ui.view(cx, ids!(persona_menu)).set_visible(cx, false);
        self.ui.view(cx, ids!(sleep_menu)).set_visible(cx, false);
        self.persona_ui.menu = None;
        self.ui.redraw(cx);
    }

    /// A press or scroll outside the open menu, or Escape, closes it.
    pub(crate) fn persona_menu_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let Some(menu) = self.persona_ui.menu.filter(|_| self.vault.is_some()) else { return false };
        let inside = |app: &Self, cx: &Cx, at: DVec2| {
            let id = if matches!(menu, Menu::Sleep(_)) { ids!(sleep_menu) } else { ids!(persona_menu) };
            super::area_contains(cx, app.ui.view(cx, id).area(), at)
        };
        match event {
            Event::MouseDown(mouse) if !inside(self, cx, mouse.abs) => {
                self.close_persona_menu(cx);
                true
            }
            Event::Scroll(scroll) if !inside(self, cx, scroll.abs) => {
                self.close_persona_menu(cx);
                false
            }
            Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                self.close_persona_menu(cx);
                true
            }
            Event::WindowLostFocus(_) | Event::WindowGeomChange(_) => {
                self.close_persona_menu(cx);
                false
            }
            _ => false,
        }
    }

    /// Draws the rows of the Persona page and its menus; returns whether `next` was one of them.
    pub(super) fn draw_personas(&mut self, cx: &mut Cx2d, next: &WidgetRef) -> bool {
        let mut scope = Scope::empty();
        let menu = self.ui.portal_list(cx, ids!(persona_menu_list));
        if let Some(mut list) = menu.borrow_mut_if_eq(next) {
            let rows = self.persona_menu_rows();
            list.set_item_range(cx, 0, rows.len());
            while let Some(index) = list.next_visible_item(cx) {
                let Some(row) = rows.get(index) else { continue };
                if matches!(row.pick, Pick::Head) {
                    let item = list.item(cx, index, id!(MenuHead));
                    let head = item.widget(cx, ids!(head));
                    set_content(cx, head, &row.text);
                    item.draw_all(cx, &mut scope);
                    continue;
                }
                let item = list.item(cx, index, id!(MenuRow));
                let pick = item.widget(cx, ids!(pick));
                set_content(cx, pick, &row.text);
                let detail = item.widget(cx, ids!(detail));
                set_content(cx, detail, &row.detail);
                let pick = item.button(cx, ids!(pick));
                set_selected(cx, pick, row.on, Animate::No);
                item.draw_all(cx, &mut scope);
            }
            return true;
        }
        for (id, end) in [(ids!(sleep_from), 0), (ids!(sleep_to), 1)] {
            let times = self.ui.portal_list(cx, id);
            if let Some(mut list) = times.borrow_mut_if_eq(next) {
                let picked = if let Some(Menu::Sleep(sleep)) = self.persona_ui.menu { Some(sleep[end]) } else { None };
                list.set_item_range(cx, 0, 48);
                while let Some(index) = list.next_visible_item(cx) {
                    if index >= 48 {
                        continue;
                    }
                    let item = list.item(cx, index, id!(TimeRow));
                    let pick = item.widget(cx, ids!(pick));
                    set_content(cx, pick, &clock(index as i64 * 30));
                    let pick = item.button(cx, ids!(pick));
                    set_selected(cx, pick, picked == Some(index as u16 * 30), Animate::No);
                    item.draw_all(cx, &mut scope);
                }
                return true;
            }
        }
        let people = self.ui.portal_list(cx, ids!(persona_list));
        let Some(mut list) = people.borrow_mut_if_eq(next) else { return false };
        let rows = list_rows(&self.personas, &self.persona_ui.form);
        list.set_item_range(cx, 0, rows.len());
        while let Some(index) = list.next_visible_item(cx) {
            let Some(&row) = rows.get(index) else { continue };
            let template = match row {
                Row::GroupNew => id!(GroupNew),
                Row::Group(_) => id!(GroupRow),
                Row::GroupForm(_) => id!(GroupForm),
                Row::Person(..) => id!(PersonRow),
                Row::PersonForm(..) => id!(PersonForm),
                Row::PersonNew(_) => id!(PersonNew),
            };
            let item = list.item(cx, index, template);
            match row {
                Row::Group(g) => {
                    let group = &self.personas.groups[g];
                    let name = item.widget(cx, ids!(group_name));
                    set_content(cx, name, &group.name);
                    let count = item.widget(cx, ids!(group_count));
                    let text = if group.personas.is_empty() { "пусто".into() } else { group.personas.len().to_string() };
                    set_content(cx, count, &text);
                }
                Row::Person(g, p) => {
                    let persona = &self.personas.groups[g].personas[p];
                    let active = persona.id == self.personas.active;
                    let initial = persona.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                    let avatar = item.widget(cx, ids!(person_avatar.avatar));
                    set_content(cx, avatar, &initial);
                    for (id, text) in [
                        (ids!(person_name), persona.name.as_str()),
                        (ids!(person_info), summary(&persona.passport).as_str()),
                    ] {
                        let label = item.widget(cx, id);
                        set_content(cx, label, text);
                    }
                    let mark = item.widget(cx, ids!(person_active));
                    set_visibility(cx, mark, active);
                    let switch = item.widget(cx, ids!(person_switch));
                    set_visibility(cx, switch, !active);
                }
                Row::GroupNew | Row::GroupForm(_) | Row::PersonForm(..) | Row::PersonNew(_) => {
                    self.draw_persona_form(cx, &item, row);
                }
            }
            item.draw_all(cx, &mut scope);
        }
        true
    }

    fn draw_persona_form(&mut self, cx: &mut Cx2d, item: &WidgetRef, row: Row) {
        let name = item.widget(cx, ids!(form_name));
        set_content(cx, name, &self.persona_ui.name);
        if std::mem::take(&mut self.persona_ui.focus) {
            item.text_input(cx, ids!(form_name)).set_key_focus(cx);
        }
        if let Row::GroupForm(g) = row {
            let delete = item.widget(cx, ids!(form_delete));
            set_visibility(cx, delete, self.personas.groups[g].personas.is_empty());
        }
        let Row::PersonForm(g, p) = row else { return };
        let persona = &self.personas.groups[g].personas[p];
        let saved = persona.passport.proxy_host().filter(|_| !self.persona_ui.drop_proxy);
        let state = match &saved {
            Some(host) => format!("Прокси: {host}. Чтобы заменить, введите новый адрес."),
            None => "Прокси нет: Telegram подключается напрямую. С прокси прямого подключения не бывает.".into(),
        };
        let zone = match self.persona_ui.zone {
            Some(None) => String::new(),
            Some(Some(zone)) => Passport { zone: Some(zone.into()), ..Passport::default() }.zone_text(super::unix_millis() / 1000),
            None => persona.passport.zone_text(super::unix_millis() / 1000),
        };
        let sleep = Passport { sleep: self.persona_ui.sleep, ..Passport::default() }.sleep_text();
        for (id, text) in [
            (ids!(form_proxy_state), state.as_str()),
            (ids!(form_proxy), self.persona_ui.proxy.as_str()),
            (ids!(form_zone), if zone.is_empty() { "Как на ПК" } else { zone.as_str() }),
            (ids!(form_sleep), if sleep.is_empty() { "Не спит" } else { sleep.as_str() }),
            (ids!(form_delete), if self.persona_ui.confirm { "Да, удалить" } else { "Удалить" }),
        ] {
            let widget = item.widget(cx, id);
            set_content(cx, widget, text);
        }
        let drop = item.widget(cx, ids!(form_proxy_drop));
        set_visibility(cx, drop, saved.is_some());
        let delete = item.widget(cx, ids!(form_delete));
        set_visibility(cx, delete, persona.id != self.personas.active && persona.id != napas_core::personas::MAIN);
        let ghost = item.check_box(cx, ids!(form_ghost));
        if ghost.active(cx) != self.persona_ui.ghost {
            ghost.set_active(cx, self.persona_ui.ghost, Animate::No);
        }
        let ghost = item.widget(cx, ids!(form_ghost));
        set_content(cx, ghost, if self.persona_ui.ghost { "Вкл" } else { "Выкл" });
    }

    /// The active Persona's folder; the list is read once the vault is open (it is sealed).
    pub(crate) fn persona_directory(&mut self) -> PathBuf {
        let root = chat_worker::profile();
        if !self.personas_loaded {
            self.personas = Registry::load(&root).unwrap_or_else(|error| {
                self.persona_error = Some(format!("Список персон не прочитан: {error}"));
                self.personas_broken = true;
                Registry::default()
            });
            self.personas_loaded = true;
        }
        Registry::directory(&root, &self.personas.active)
    }

    /// The active Persona's passport (proxy, ghost mode) for its worker.
    pub(crate) fn persona_passport(&self) -> napas_core::personas::Passport {
        self.personas.persona(&self.personas.active).map(|(_, persona)| persona.passport.clone()).unwrap_or_default()
    }

    /// What the background thread has to say about the last write or deletion.
    pub(crate) fn show_persona_report(&mut self, cx: &mut Cx) {
        if let Some(text) = REPORT.lock().ok().and_then(|mut text| text.take()) {
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &text);
        }
    }

    pub(crate) fn show_personas(&mut self, cx: &mut Cx) {
        self.show_persona_report(cx);
        let title = self
            .personas
            .persona(&self.personas.active)
            .map(|(group, persona)| format!("{} / {}", group.name, persona.name))
            .unwrap_or_default();
        self.ui.button(cx, ids!(persona_pick)).set_text(cx, &title);
        if let Some(error) = self.persona_error.take() {
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &error);
        }
        self.ui.redraw(cx);
    }

    /// Returns whether the actions were the switcher's or the management page's.
    pub(crate) fn persona_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        // A default list saved now would overwrite the real one.
        if self.vault.is_none() || self.personas_broken {
            return false;
        }
        if self.ui.button(cx, ids!(persona_pick)).clicked(actions) {
            let button = self.ui.widget(cx, ids!(persona_pick)).area();
            self.open_persona_menu(cx, Menu::Switch, button);
            return true;
        }
        if self.persona_ui.menu.is_some() && self.persona_menu_actions(cx, actions) {
            return true;
        }
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        if let Some(GroupOpened(opened)) = actions.iter().find_map(|action| action.downcast_ref::<GroupOpened>()) {
            match opened {
                Ok(group) => {
                    self.change_personas(cx, "Группа добавлена. Войдите в аккаунты её персон", |next, _| next.import_group(group.clone()));
                }
                Err(error) => self.ui.label(cx, ids!(persona_status)).set_text(cx, error),
            }
            return true;
        }
        if self.chat.settings != Some(super::settings::SettingsPage::Personas) {
            return false;
        }
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        if self.ui.button(cx, ids!(group_import)).clicked(actions) {
            if let Some(password) = self.group_password(cx) {
                std::thread::spawn(move || {
                    let Some(from) = rfd::FileDialog::new().add_filter("Архив Napas", &["napas"]).pick_file() else { return };
                    let group = napas_core::personas::open_group(&from, password.as_bytes());
                    Cx::post_action(GroupOpened(group.map_err(|error| format!("Группа не добавлена: {error}"))));
                });
            }
            return true;
        }
        if self.ui.button(cx, ids!(group_add)).clicked(actions) {
            self.persona_ui.open(Form::NewGroup, "");
            self.ui.portal_list(cx, ids!(persona_list)).set_first_id_and_scroll(0, 0.0);
            self.ui.redraw(cx);
            return true;
        }
        let rows = list_rows(&self.personas, &self.persona_ui.form);
        let list = self.ui.portal_list(cx, ids!(persona_list));
        for (index, item) in list.items_with_actions(actions) {
            if let Some(&row) = rows.get(index)
                && self.persona_row_actions(cx, actions, row, &item)
            {
                self.ui.redraw(cx);
                return true;
            }
        }
        false
    }

    fn persona_menu_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if let Some(Menu::Sleep(mut sleep)) = self.persona_ui.menu {
            if self.ui.button(cx, ids!(sleep_none)).clicked(actions) {
                self.persona_ui.sleep = None;
                self.close_persona_menu(cx);
                return true;
            }
            if self.ui.button(cx, ids!(sleep_done)).clicked(actions) {
                if sleep[0] != sleep[1] {
                    self.persona_ui.sleep = Some(sleep);
                    self.close_persona_menu(cx);
                }
                return true;
            }
            let before = sleep;
            for (id, preset) in SLEEP_PRESETS {
                if self.ui.button(cx, id).clicked(actions) {
                    sleep = preset;
                    for (list, minute) in [(ids!(sleep_from), sleep[0]), (ids!(sleep_to), sleep[1])] {
                        self.ui.portal_list(cx, list).set_first_id_and_scroll((usize::from(minute) / 30).saturating_sub(2), 0.0);
                    }
                }
            }
            for (id, end) in [(ids!(sleep_from), 0), (ids!(sleep_to), 1)] {
                for (index, item) in self.ui.portal_list(cx, id).items_with_actions(actions) {
                    if item.button(cx, ids!(pick)).clicked(actions) {
                        sleep[end] = index as u16 * 30;
                    }
                }
            }
            if sleep == before {
                return false;
            }
            self.persona_ui.menu = Some(Menu::Sleep(sleep));
            self.show_sleep(cx, sleep);
            return true;
        }
        let list = self.ui.portal_list(cx, ids!(persona_menu_list));
        let picked = list
            .items_with_actions(actions)
            .into_iter()
            .find(|(_, item)| item.button(cx, ids!(pick)).clicked(actions))
            .and_then(|(index, _)| self.persona_menu_rows().into_iter().nth(index));
        let Some(row) = picked else { return false };
        self.close_persona_menu(cx);
        match row.pick {
            Pick::Head => {}
            Pick::Persona(id) => self.switch_persona(cx, id),
            Pick::Manage => self.open_settings(cx, super::settings::SettingsPage::Personas),
            Pick::Zone(zone) => self.persona_ui.zone = Some(zone),
        }
        true
    }

    /// The presets and the summary line of the sleep menu.
    fn show_sleep(&self, cx: &mut Cx, sleep: [u16; 2]) {
        for (id, preset) in SLEEP_PRESETS {
            set_selected(cx, self.ui.button(cx, id), preset == sleep, Animate::No);
        }
        let length = (i32::from(sleep[1]) - i32::from(sleep[0])).rem_euclid(24 * 60);
        let note = match (length / 60, length % 60) {
            (0, 0) => "Выберите разное время".to_owned(),
            (hours, 0) => format!("Спит {hours} ч"),
            (hours, minutes) => format!("Спит {hours} ч {minutes} мин"),
        };
        self.ui.label(cx, ids!(sleep_note)).set_text(cx, &note);
        self.ui.redraw(cx);
    }

    fn persona_row_actions(&mut self, cx: &mut Cx, actions: &Actions, row: Row, item: &WidgetRef) -> bool {
        match row {
            Row::Group(g) => {
                let (id, name) = (self.personas.groups[g].id.clone(), self.personas.groups[g].name.clone());
                if item.button(cx, ids!(group_edit)).clicked(actions) {
                    self.persona_ui.open(Form::Group(id), &name);
                } else if item.button(cx, ids!(person_add)).clicked(actions) {
                    self.persona_ui.open(Form::New(id), "");
                } else {
                    return false;
                }
                return true;
            }
            Row::Person(g, p) => {
                let persona = self.personas.groups[g].personas[p].clone();
                if item.button(cx, ids!(person_switch)).clicked(actions) {
                    self.persona_ui.close();
                    self.switch_persona(cx, persona.id);
                } else if item.button(cx, ids!(person_edit)).clicked(actions) {
                    if self.persona_ui.form == Form::Persona(persona.id.clone()) {
                        self.persona_ui.close();
                    } else {
                        self.open_persona_form(&persona.id);
                    }
                } else {
                    return false;
                }
                return true;
            }
            Row::GroupNew | Row::GroupForm(_) | Row::PersonForm(..) | Row::PersonNew(_) => {}
        }
        if let Some(name) = item.text_input(cx, ids!(form_name)).changed(actions) {
            self.persona_ui.name = name;
        }
        if item.button(cx, ids!(form_cancel)).clicked(actions) {
            self.persona_ui.close();
            return true;
        }
        let mut save = item.button(cx, ids!(form_save)).clicked(actions)
            || item.text_input(cx, ids!(form_name)).returned(actions).is_some();
        if let Row::PersonForm(g, p) = row {
            let proxy = item.text_input(cx, ids!(form_proxy));
            if let Some(text) = proxy.changed(actions) {
                self.persona_ui.proxy = text.into();
            }
            save |= proxy.returned(actions).is_some();
            if item.button(cx, ids!(form_proxy_drop)).clicked(actions) {
                self.persona_ui.drop_proxy = true;
                return true;
            }
            if let Some(ghost) = item.check_box(cx, ids!(form_ghost)).changed(actions) {
                self.persona_ui.ghost = ghost;
                return true;
            }
            if item.button(cx, ids!(form_zone)).clicked(actions) {
                let button = item.widget(cx, ids!(form_zone)).area();
                self.open_persona_menu(cx, Menu::Zone, button);
                return true;
            }
            if item.button(cx, ids!(form_sleep)).clicked(actions) {
                let button = item.widget(cx, ids!(form_sleep)).area();
                let sleep = self.persona_ui.sleep.unwrap_or([1380, 420]);
                self.open_persona_menu(cx, Menu::Sleep(sleep), button);
                self.show_sleep(cx, sleep);
                return true;
            }
            if item.button(cx, ids!(form_delete)).clicked(actions) {
                let id = self.personas.groups[g].personas[p].id.clone();
                self.remove_persona(cx, id);
                return true;
            }
        } else if item.button(cx, ids!(form_export)).clicked(actions) {
            #[cfg(all(feature = "telegram", not(target_os = "android")))]
            if let Form::Group(id) = self.persona_ui.form.clone()
                && let Some(password) = self.group_password(cx)
            {
                let registry = self.personas.clone();
                std::thread::spawn(move || {
                    let Some(to) = rfd::FileDialog::new().set_file_name("group.napas").save_file() else { return };
                    report(match registry.save_group(&id, &to, password.as_bytes()) {
                        Ok(()) => format!("Группа сохранена: {}", to.display()),
                        Err(error) => format!("Группа не сохранена: {error}"),
                    });
                });
            }
            return true;
        } else if item.button(cx, ids!(form_delete)).clicked(actions) {
            if let Form::Group(id) = self.persona_ui.form.clone() {
                self.change_personas(cx, "Группа удалена", |next, _| next.remove_group(&id));
            }
            return true;
        }
        if save {
            self.save_persona_form(cx);
        }
        save
    }

    /// Takes the password of a group's file out of its field; says what is wrong with a short one.
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    fn group_password(&mut self, cx: &mut Cx) -> Option<zeroize::Zeroizing<String>> {
        let field = self.ui.text_input(cx, ids!(group_password));
        let password = zeroize::Zeroizing::new(field.text());
        let long = password.chars().count() >= 8;
        let status = if long {
            field.set_text(cx, "");
            "Выберите файл…"
        } else {
            "Введите пароль файла вверху, не короче 8 символов"
        };
        self.ui.label(cx, ids!(persona_status)).set_text(cx, status);
        self.ui.redraw(cx);
        long.then_some(password)
    }

    fn open_persona_form(&mut self, id: &str) {
        let Some((_, persona)) = self.personas.persona(id) else { return };
        let (name, sleep, ghost) = (persona.name.clone(), persona.passport.sleep, persona.passport.ghost);
        self.persona_ui.open(Form::Persona(id.to_owned()), &name);
        self.persona_ui.sleep = sleep;
        self.persona_ui.ghost = ghost;
    }

    /// Applies `edit` to a copy of the list and saves it; the form closes only on success.
    fn change_personas<T>(
        &mut self,
        cx: &mut Cx,
        done: &str,
        edit: impl FnOnce(&mut Registry, &PersonaUi) -> Result<T, &'static str>,
    ) -> Option<T> {
        let mut next = self.personas.clone();
        let result = edit(&mut next, &self.persona_ui)
            .map_err(str::to_owned)
            .and_then(|value| save_registry(&next).map(|()| value));
        let status = result.as_ref().map_or_else(String::as_str, |_| done);
        self.ui.label(cx, ids!(persona_status)).set_text(cx, status);
        if result.is_ok() {
            self.personas = next;
            self.persona_ui.close();
        }
        self.show_personas(cx);
        result.ok()
    }

    pub(super) fn save_persona_form(&mut self, cx: &mut Cx) {
        match self.persona_ui.form.clone() {
            Form::Closed => {}
            Form::NewGroup => {
                // The next step is a person in it.
                if let Some(id) = self.change_personas(cx, "Группа создана", |next, form| next.add_group(&form.name)) {
                    self.persona_ui.open(Form::New(id), "");
                }
            }
            Form::Group(id) => {
                self.change_personas(cx, "Группа сохранена", |next, form| next.rename_group(&id, &form.name));
            }
            Form::New(group) => {
                let created = self.change_personas(cx, "Персона создана", |next, form| {
                    let group = next.groups.iter().find(|existing| existing.id == group).ok_or("Группа не найдена")?;
                    let group = group.name.clone();
                    next.add(&group, &form.name)
                });
                if let Some(id) = created {
                    self.open_persona_form(&id);
                }
            }
            Form::Persona(id) => {
                let before = self.form_passport();
                let saved = self.change_personas(cx, "Персона сохранена", |next, form| form.apply(next, &id));
                if saved.is_none() || id != self.personas.active {
                    return;
                }
                self.chat.sleep_confirmed = None;
                let after = self.persona_passport();
                if (before.proxy, before.ghost) != (after.proxy, after.ghost) {
                    self.restart_persona_session(cx);
                }
            }
        }
    }

    /// Deletes a Persona with all its local data; the second click confirms.
    fn remove_persona(&mut self, cx: &mut Cx, id: String) {
        if !self.persona_ui.confirm {
            self.persona_ui.confirm = true;
            self.ui.label(cx, ids!(persona_status)).set_text(
                cx,
                "Сообщения, медиа и вход этой персоны будут стёрты с диска. \
                 Сессию Telegram на сервере завершите в настройках Telegram.",
            );
            return;
        }
        // Synchronous: the folder goes only after the list without it is on disk. Queued writes
        // land first, so an older one cannot overwrite this.
        if !flush_registry() {
            self.ui.label(cx, ids!(persona_status)).set_text(cx, "Диск не отвечает, персона не удалена. Повторите позже");
            return;
        }
        let root = chat_worker::profile();
        let mut next = self.personas.clone();
        let status = match next.remove(&id).map_err(str::to_owned).and_then(|()| {
            next.save(&root).map_err(|error| format!("Не удалось сохранить: {error}"))
        }) {
            Ok(()) => {
                self.personas = next;
                // Gigabytes of media: erased off the UI thread. The folder is no longer listed.
                let directory = Registry::directory(&root, &id);
                std::thread::spawn(move || {
                    report(match erase(&directory) {
                        Ok(()) => "Персона удалена".to_owned(),
                        Err(error) => format!(
                            "Персона убрана из списка, но её файлы остались на диске: {error}. Удалите папку вручную: {}",
                            directory.display()
                        ),
                    });
                });
                self.persona_ui.close();
                "Стираю файлы персоны…".to_owned()
            }
            Err(error) => error,
        };
        self.ui.label(cx, ids!(persona_status)).set_text(cx, &status);
        self.show_personas(cx);
    }

    /// Stops the current Persona's workers and starts the picked one's from its own folder.
    pub(super) fn switch_persona(&mut self, cx: &mut Cx, id: String) {
        if id == self.personas.active {
            return;
        }
        let previous = std::mem::replace(&mut self.personas.active, id);
        if let Err(error) = save_registry(&self.personas) {
            self.personas.active = previous;
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &error);
            self.show_personas(cx);
            return;
        }
        self.restart_persona_session(cx);
    }

    /// Stops the active Persona's worker and starts it again with the current settings.
    fn restart_persona_session(&mut self, cx: &mut Cx) {
        let (width, height, compact) = (self.chat.window_width, self.chat.window_height, self.chat.compact);
        let managing = self.chat.settings == Some(super::settings::SettingsPage::Personas);
        self.finish_note(cx);
        self.drop_chat_state(cx, true);
        // The window did not change with the Persona.
        (self.chat.window_width, self.chat.window_height, self.chat.compact) = (width, height, compact);
        self.start_session(cx);
        if managing {
            self.open_settings(cx, super::settings::SettingsPage::Personas);
        }
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Vault lock: every worker (chats, Discord sign-in, Spotify) and everything they decrypted
    /// goes; `start_session` brings them back after the unlock.
    pub(crate) fn end_session(&mut self, cx: &mut Cx) {
        self.finish_note(cx);
        // Queued list writes land before the keys go: sealing fails once locked.
        if !flush_registry() {
            report("Диск не ответил вовремя: последние изменения списка персон могли не сохраниться".into());
        }
        self.drop_chat_state(cx, false);
        // The rows keep their text while the vault is locked: empty them.
        self.render_home(cx);
        self.persona_ui.close();
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Replaces the chat state with a fresh one. Dropping the old state drops its worker queue:
    /// the worker and its Telegram connection stop.
    /// `keep_music`: Spotify is shared by all Personas, so a Persona switch keeps it; a lock does not.
    fn drop_chat_state(&mut self, cx: &mut Cx, keep_music: bool) {
        // Queued before the worker queue drops, so the old worker stores it before it stops.
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            self.save_open_draft(cx);
        }
        // Makepad keeps the widget tree when ChatUi is replaced.
        self.close_persona_menu(cx);
        self.close_palette(cx);
        self.show_keys_help(cx, false);
        self.dismiss_message_menu(cx);
        #[cfg(feature = "telegram")]
        {
            self.close_dialog_menu(cx);
            self.close_modal(cx);
            self.close_profile(cx);
            for menu in [ids!(send_options), ids!(attach_options), ids!(schedule_menu)] {
                self.ui.view(cx, menu).set_visible(cx, false);
            }
            self.close_lightbox(cx);
            self.clear_share(cx);
            self.cancel_recording(cx);
            self.chat.voice.shutdown(cx);
        }
        super::custom_emoji::clear();
        self.clear_board(cx);
        // So does the text typed into the forms: it must not wait there for the next Persona.
        for field in [
            ids!(login_name), ids!(login_password), ids!(mfa_code), ids!(token_input),
            ids!(telegram_api_id), ids!(telegram_api_hash), ids!(telegram_phone), ids!(telegram_code), ids!(telegram_password),
            ids!(own_first), ids!(own_last), ids!(own_username), ids!(own_about),
            ids!(new_chat_title), ids!(new_chat_username), ids!(new_chat_about), ids!(topic_new_name),
            ids!(poll_question), ids!(forward_search), ids!(forward_comment), ids!(quote_source),
            ids!(draft), ids!(search), ids!(chat_search), ids!(emoji_search),
        ] {
            self.ui.text_input(cx, field).set_text(cx, "");
        }
        #[cfg_attr(not(all(windows, feature = "spotify")), allow(unused_mut))]
        let mut old = std::mem::take(&mut self.chat);
        #[cfg(not(all(windows, feature = "spotify")))]
        let _ = keep_music;
        #[cfg(all(windows, feature = "spotify"))]
        if keep_music {
            self.chat.music = std::mem::take(&mut old.music);
        }
        #[cfg(feature = "telegram")]
        {
            self.chat.island = old.island;
            // Its message belongs to the old session: a click would open it in the new one.
            self.chat.island.chat = None;
        }
        drop(old.outgoing);
        self.stop_login(cx);
    }
}

/// A write for the Persona list's own thread: the UI never waits on seal + fsync.
enum Save {
    Write(PathBuf, Registry),
    Boards(PathBuf, Vec<napas_core::board::Board>),
    Flush(std::sync::mpsc::SyncSender<()>),
}

/// The last word of a background write or deletion, shown in the Persona settings.
static REPORT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn report(text: String) {
    *REPORT.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(text);
    SignalToUI::set_ui_signal();
}

/// Removes a Persona's folder. A file still held by a closing worker or an antivirus gets a
/// few more tries.
fn erase(directory: &std::path::Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::remove_dir_all(directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            result => return result,
        }
    }
}

fn saver() -> &'static std::sync::mpsc::Sender<Save> {
    static SAVER: std::sync::OnceLock<std::sync::mpsc::Sender<Save>> = std::sync::OnceLock::new();
    SAVER.get_or_init(|| {
        let (send, receive) = std::sync::mpsc::channel();
        // One thread, in order: a later setting never lands before an earlier one.
        std::thread::Builder::new()
            .name("napas-personas".into())
            .spawn(move || {
                for save in receive {
                    match save {
                        Save::Write(root, registry) => {
                            if let Err(error) = registry.save(&root) {
                                report(format!("Не удалось сохранить список персон: {error}"));
                            }
                        }
                        Save::Boards(folder, boards) => {
                            if let Err(error) = napas_core::board::save(&boards, &folder) {
                                report(format!("Не удалось сохранить доску: {error}"));
                            }
                        }
                        Save::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
            .expect("persona list thread");
        send
    })
}

/// Queues the list for writing; the UI already shows the new state.
fn save_registry(next: &Registry) -> Result<(), String> {
    saver()
        .send(Save::Write(chat_worker::profile(), next.clone()))
        .map_err(|_| "Не удалось сохранить: поток записи остановлен".to_owned())
}

/// Queues the boards for writing on the same thread, so `flush_registry` waits for it too.
pub(super) fn save_boards(folder: PathBuf, boards: Vec<napas_core::board::Board>) -> Result<(), String> {
    saver().send(Save::Boards(folder, boards)).map_err(|_| "Не удалось сохранить доску: поток записи остановлен".to_owned())
}

/// Waits (up to 5 s) for queued list writes: before the vault locks and before exit.
/// Whether every queued write has finished. A stuck disk may hold the UI for two seconds at most.
pub(crate) fn flush_registry() -> bool {
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    saver().send(Save::Flush(done)).is_ok() && wait.recv_timeout(std::time::Duration::from_secs(2)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_proxy_and_zone_survive_a_rename() {
        let mut registry = Registry::default();
        registry.set_proxy("main", "socks5://u:p@127.0.0.1:1080").unwrap();
        registry.set_zone("main", Some("Europe/Kyiv")).unwrap();
        let mut form = PersonaUi::default();
        form.open(Form::Persona("main".into()), "Аня");
        form.apply(&mut registry, "main").unwrap();
        let persona = registry.persona("main").unwrap().1.clone();
        assert_eq!(persona.name, "Аня");
        assert_eq!(persona.passport.proxy.as_deref(), Some("socks5://u:p@127.0.0.1:1080"));
        assert_eq!(persona.passport.zone.as_deref(), Some("Europe/Kyiv"));
        form.drop_proxy = true;
        form.zone = Some(None);
        form.apply(&mut registry, "main").unwrap();
        assert_eq!(registry.persona("main").unwrap().1.passport, Passport::default());
    }

    #[test]
    fn the_open_form_follows_its_row() {
        let mut registry = Registry::default();
        let games = registry.add_group("Игры").unwrap();
        assert_eq!(list_rows(&registry, &Form::Closed), [Row::Group(0), Row::Person(0, 0), Row::Group(1)]);
        assert_eq!(
            list_rows(&registry, &Form::Persona("main".into())),
            [Row::Group(0), Row::Person(0, 0), Row::PersonForm(0, 0), Row::Group(1)]
        );
        assert_eq!(list_rows(&registry, &Form::New(games)).last(), Some(&Row::PersonNew(1)));
        assert_eq!(list_rows(&registry, &Form::NewGroup)[0], Row::GroupNew);
    }
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
mod session_tests {
    use super::*;

    #[test]
    fn no_form_keeps_its_text_for_the_next_persona() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let fields = [
            ids!(login_name), ids!(login_password), ids!(mfa_code), ids!(token_input), ids!(telegram_phone),
            ids!(telegram_code), ids!(telegram_password), ids!(telegram_api_hash), ids!(location_lat), ids!(location_lon),
            ids!(contact_phone), ids!(contact_first), ids!(contact_last), ids!(own_about), ids!(draft),
        ];
        for field in fields {
            app.ui.text_input(&cx, field).set_text(&mut cx, "secret");
            assert_eq!(app.ui.text_input(&cx, field).text(), "secret", "{field:?} exists");
        }
        app.drop_chat_state(&mut cx, false);
        for field in fields {
            assert_eq!(app.ui.text_input(&cx, field).text(), "", "{field:?}");
        }
    }

    #[test]
    fn a_persona_folder_is_erased_with_everything_inside() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("persona");
        std::fs::create_dir_all(folder.join("telegram")).unwrap();
        std::fs::write(folder.join("telegram/messages"), "x").unwrap();
        erase(&folder).unwrap();
        assert!(!folder.exists() && root.path().exists());
        erase(&folder).expect("already gone is fine");
    }
}
