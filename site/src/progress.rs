//! «Готовность»: функции Telegram и Discord по пунктам. Проценты считаются из этих списков.
//! Сверено с кодом, `PLAN.txt` и `TELEGRAM_METHODS.txt`; сделал функцию — поменяй её строку здесь.

use maud::{Markup, html};

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Done,
    /// Работает не полностью; у Discord — ещё и «проверено только на тестовом сервере».
    Part,
    No,
}
use State::{Done, No, Part};

type Group = (&'static str, &'static [(State, &'static str)]);

pub struct Service {
    pub id: &'static str,
    pub name: &'static str,
    note: &'static str,
    groups: &'static [Group],
}

pub const SERVICES: &[Service] = &[
    Service {
        id: "tg",
        name: "Telegram",
        note: "Для обычной переписки готов. Нет звонков, секретных чатов, звёзд и мини-приложений.",
        groups: &[
            (
                "Вход и аккаунт",
                &[
                    (Done, "Вход по номеру и коду"),
                    (Done, "Вход по QR-коду"),
                    (Done, "Облачный пароль (2FA) при входе"),
                    (Done, "Активные сессии: список и завершение"),
                    (Done, "Имя, @username, описание и фото"),
                    (Done, "Настройки уведомлений"),
                    (
                        Part,
                        "Приватность: правила меняются, исключения только видны",
                    ),
                    (No, "Смена облачного пароля"),
                    (No, "Смена номера"),
                    (No, "Эмодзи-статус"),
                ],
            ),
            (
                "Сообщения",
                &[
                    (Done, "Отправка текста с форматированием"),
                    (Done, "Ответы и цитаты"),
                    (Done, "Правка и удаление"),
                    (Done, "Пересылка, в том числе без автора"),
                    (Done, "Реакции"),
                    (Done, "Закреплённые сообщения"),
                    (Done, "Отложенная и тихая отправка"),
                    (Done, "Черновики"),
                    (Done, "Поиск в чате и по всем чатам"),
                    (Done, "Перевод"),
                    (Done, "Опросы: создание и голосование"),
                    (Done, "Контакты и геопозиция"),
                    (Done, "Анти-удаление и история правок"),
                    (Part, "Премиум-эмодзи: анимированные показаны первым кадром"),
                    (No, "Просмотр уже отложенных сообщений"),
                    (No, "Списки задач"),
                ],
            ),
            (
                "Медиа",
                &[
                    (Done, "Фото и альбомы"),
                    (Done, "Видео с перемоткой"),
                    (Done, "Файлы: прогресс и отмена"),
                    (Done, "Голосовые: запись, волна, скорость"),
                    (Done, "Кружочки: просмотр и запись"),
                    (Done, "Стикеры, включая анимированные"),
                    (Done, "GIF"),
                    (Done, "Медиа под спойлером"),
                    (Done, "Галерея чата"),
                    (Done, "Автозагрузка по типу и размеру"),
                    (No, "Расшифровка голосовых в текст"),
                    (No, "Редактор фото"),
                ],
            ),
            (
                "Чаты, группы и каналы",
                &[
                    (Done, "Папки и архив"),
                    (Done, "Закрепление и отключение звука"),
                    (Done, "Создание чатов, групп и каналов"),
                    (Done, "Форумы и темы"),
                    (Done, "Комментарии к постам"),
                    (Done, "Назначение админов и ограничения участников"),
                    (Done, "Вступление по ссылке-приглашению"),
                    (Done, "Список контактов"),
                    (No, "Добавление людей в готовую группу"),
                    (No, "Создание ссылок-приглашений"),
                    (No, "Чёрный список и жалобы"),
                    (No, "Журнал действий админов"),
                    (No, "Статистика каналов и бусты"),
                    (No, "Автоудаление сообщений"),
                ],
            ),
            (
                "Истории",
                &[
                    (Done, "Просмотр"),
                    (No, "Публикация"),
                    (No, "Реакции на истории"),
                ],
            ),
            (
                "Боты",
                &[
                    (Done, "Кнопки под сообщениями"),
                    (Done, "Инлайн-боты (@gif и другие)"),
                    (No, "Меню команд бота"),
                    (No, "Мини-приложения"),
                ],
            ),
            (
                "Звёзды и Premium",
                &[
                    (No, "Баланс звёзд"),
                    (No, "Платные реакции"),
                    (No, "Подарки"),
                    (No, "Платежи"),
                ],
            ),
            (
                "Звонки и секретные чаты",
                &[
                    (No, "Звонки один на один"),
                    (No, "Групповые звонки"),
                    (No, "Секретные чаты"),
                ],
            ),
        ],
    },
    Service {
        id: "ds",
        name: "Discord",
        note: "Только начат. Всё, что ходит в сеть, проверено на тестовом сервере, а с настоящим Discord ещё нет — поэтому стоит «частично».",
        groups: &[
            (
                "Вход и соединение",
                &[
                    (Part, "Вход по почте и паролю, коды 2FA"),
                    (Part, "Постоянное соединение и восстановление после обрыва"),
                    (Part, "Соблюдение лимитов запросов"),
                    (Done, "Свой аккаунт и прокси у каждой Персоны"),
                    (No, "Окно капчи"),
                    (No, "Вход по QR-коду"),
                ],
            ),
            (
                "Серверы и каналы",
                &[
                    (Part, "Список серверов, папок и каналов"),
                    (Part, "Личные и групповые чаты"),
                    (Part, "Непрочитанное и упоминания"),
                    (No, "Права доступа к каналам"),
                    (No, "Категории и форумы"),
                    (No, "Отключение звука каналов"),
                ],
            ),
            (
                "Сообщения",
                &[
                    (Part, "История и отправка"),
                    (Part, "Правка и удаление"),
                    (Part, "Ответы"),
                    (Done, "Разметка, спойлеры и блоки кода"),
                    (No, "Подсказки при @упоминании"),
                    (No, "Индикатор «печатает» от других"),
                    (No, "Закреплённые и пересылка"),
                    (No, "Поиск по серверу"),
                    (No, "Ветки"),
                ],
            ),
            (
                "Медиа и реакции",
                &[
                    (No, "Картинки и аватарки"),
                    (No, "Отправка файлов"),
                    (No, "Карточки ссылок"),
                    (No, "Эмодзи серверов и стикеры"),
                    (No, "Реакции"),
                    (No, "Опросы и кнопки ботов"),
                ],
            ),
            (
                "Люди",
                &[
                    (Part, "Список друзей со статусами"),
                    (No, "Заявки в друзья и чёрный список"),
                    (No, "Карточка профиля"),
                    (No, "Свой статус и активность"),
                ],
            ),
            (
                "Голос",
                &[
                    (No, "Голосовые каналы"),
                    (No, "Звонки"),
                    (No, "Демонстрация экрана"),
                ],
            ),
        ],
    },
];

/// Готовых, частичных и всех; частичная в процентах идёт за половину.
fn count<'a>(items: impl Iterator<Item = &'a (State, &'static str)>) -> (usize, usize, usize) {
    items.fold((0, 0, 0), |(done, part, all), (state, _)| {
        (
            done + usize::from(*state == Done),
            part + usize::from(*state == Part),
            all + 1,
        )
    })
}

fn percent((done, part, all): (usize, usize, usize)) -> usize {
    (done * 2 + part) * 100 / (all * 2)
}

impl Service {
    fn count(&self) -> (usize, usize, usize) {
        count(self.groups.iter().flat_map(|(_, items)| *items))
    }

    pub fn percent(&self) -> usize {
        percent(self.count())
    }
}

pub async fn page() -> Markup {
    crate::page(
        "Готовность — Napas",
        html! {
            section.hero.small {
                div.wrap.narrow {
                    h1 { "Что уже готово" }
                    p.lead { "Каждая функция отдельной строкой. Процент — доля готовых функций из списка, частично готовая считается за половину." }
                    div.filter role="group" aria-label="Показать" hidden {
                        button type="button" data-show="all" aria-pressed="true" { "Все" }
                        button type="button" data-show="done" aria-pressed="false" { "Готово" }
                        button type="button" data-show="part" aria-pressed="false" { "Частично" }
                        button type="button" data-show="no" aria-pressed="false" { "Ещё нет" }
                    }
                }
            }
            @for service in SERVICES {
                @let (done, part, all) = service.count();
                section.service id=(service.id) {
                    div.wrap {
                        header.service-head {
                            h2 { (service.name) }
                            span.num { (service.percent()) "%" }
                            progress max="100" value=(service.percent()) aria-label=(format!("Готовность {}", service.name)) {}
                            p.muted { "Готово " (done) ", частично " (part) ", ещё нет " (all - done - part) ". " (service.note) }
                        }
                        div.groups {
                            @for (title, items) in service.groups {
                                div.card.group {
                                    h3 { (title) span.muted { (percent(count(items.iter()))) "%" } }
                                    ul.checks {
                                        @for (state, text) in *items {
                                            @let (class, label) = match state { Done => ("done", "готово"), Part => ("part", "частично"), No => ("no", "ещё нет") };
                                            li class=(class) { (text) span.sr { " — " (label) } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn partial_counts_as_half() {
        assert_eq!(super::percent((1, 1, 4)), 37);
        assert_eq!(super::percent((4, 0, 4)), 100);
        assert_eq!(super::percent((0, 0, 3)), 0);
    }
}
