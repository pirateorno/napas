//! Главная: петля сверху, ролик у каждой функции, установка.

use maud::{Markup, html};

use crate::{GITHUB, VERSION, progress};

struct Feature {
    /// Якорь блока и имя ролика `static/media/<id>.mp4`.
    id: &'static str,
    kicker: &'static str,
    title: &'static str,
    lead: &'static str,
    points: &'static [&'static str],
    more: Option<(&'static str, &'static str)>,
}

const FEATURES: &[Feature] = &[
    Feature {
        id: "telegram",
        kicker: "Telegram",
        title: "Telegram, в котором можно жить",
        lead: "Папки, архив, форумы с темами, комментарии к постам, стикеры и кружочки.",
        points: &[
            "Реакции, цитаты, опросы, отложенные сообщения, кнопки ботов",
            "Анти-удаление: удалённое и изменённое собеседником остаётся у тебя",
            "Перевод сообщений и проверка ссылок перед переходом",
        ],
        more: Some(("/progress", "Что уже готово, по пунктам")),
    },
    Feature {
        id: "board",
        kicker: "Доска",
        title: "Связи между людьми и сообщениями",
        lead: "Закрепляй сообщения и людей, пиши заметки и соединяй карточки линиями.",
        points: &[
            "Удалённое сообщение остаётся на доске с пометкой",
            "График онлайна за 14 дней для тех, за кем включено наблюдение",
            "Поиск ссылок, телефонов и кошельков в тексте карточек",
        ],
        more: None,
    },
    Feature {
        id: "personas",
        kicker: "Персоны",
        title: "Несколько жизней в одном окне",
        lead: "У каждой Персоны свои аккаунты, переписка и свой прокси.",
        points: &[
            "Прокси не отвечает — Napas не пойдёт в сеть напрямую",
            "Режим призрака: без «прочитано» и «печатает»",
            "Режим сна: предупредит, если пишешь, когда Персона «спит»",
        ],
        more: None,
    },
    Feature {
        id: "vault",
        kicker: "Сейф",
        title: "Без пароля с диска не прочитать ничего",
        lead: "Переписка, медиа и входы в аккаунты лежат на диске зашифрованными.",
        points: &[
            "Быстрый вход по PIN, который проверяет чип TPM",
            "Ctrl+Shift+L — блокировка, Ctrl+Alt+Shift+L — экстренный выход",
            "Сам блокируется через 10 минут простоя и вместе с Windows",
        ],
        more: Some(("/security", "Безопасность простыми словами")),
    },
    Feature {
        id: "skins",
        kicker: "Оформление",
        title: "Стекло, 90-е или Windows 7",
        lead: "Меняется всё окно целиком: рамки, кнопки, сообщения и остров.",
        points: &[
            "Четыре стиля, у каждого тёмный и светлый вариант",
            "Эту страницу тоже можно переодеть — кнопки внизу экрана",
        ],
        more: None,
    },
    Feature {
        id: "weather",
        kicker: "Погода",
        title: "Снег и дождь за стеклом",
        lead: "Идёт под панелями, рисует видеокарта.",
        points: &["Останавливается, когда окно не в фокусе, и не тратит батарею"],
        more: None,
    },
    Feature {
        id: "palette",
        kicker: "Командная палитра",
        title: "Всё с клавиатуры",
        lead: "Ctrl+P, пара букв, Enter — и ты в нужном чате, Персоне или настройке.",
        points: &["Список всех сочетаний — Ctrl+/"],
        more: None,
    },
];

const EXTRAS: &[(&str, &str)] = &[
    (
        "Музыка",
        "Spotify прямо в приложении: обложка, управление и текст песни строчка за строчкой.",
    ),
    (
        "Остров",
        "Чёрная «пилюля» сверху экрана: трек и новые сообщения поверх других окон.",
    ),
    (
        "Без браузера внутри",
        "Нативное окно на Rust и Makepad. Весь интерфейс рисует видеокарта.",
    ),
];

/// Без скрипта — обычное видео с кнопками; скрипт запускает ролик, только пока он на экране.
fn clip(name: &str, label: &str) -> Markup {
    html! {
        video.clip src=(format!("/static/media/{name}.mp4")) poster=(format!("/static/media/{name}.jpg"))
            width="1600" height="1020" muted loop playsinline controls preload="none" aria-label=(label) {}
    }
}

pub async fn page() -> Markup {
    let services = progress::SERVICES
        .iter()
        .take(2) // Telegram и Discord; остальное — на странице «Готовность»
        .map(|service| (service.name, service.id, service.percent()));
    crate::page(
        "Napas — все чаты в одном окне",
        html! {
            section.hero {
                div.wrap {
                    p.badge { "Версия " (*VERSION) " · Windows" }
                    h1 { "Все твои чаты" br; span.grad { "в одном быстром окне" } }
                    p.lead { "Telegram, Discord и Spotify в одном нативном приложении. Без браузера и без слежки." }
                    div.actions {
                        a.btn href="#start" { "Как установить" }
                        a.btn.ghost href="/progress" { "Что уже готово" }
                    }
                    figure.window { (clip("hero", "Napas: Telegram, доска, музыка и Discord в одном окне")) }
                }
            }
            @for (index, feature) in FEATURES.iter().enumerate() {
                section.feature.flip[index % 2 == 1] id=(feature.id) {
                    div.wrap.split {
                        div.copy.reveal {
                            p.kicker { (feature.kicker) }
                            h2 { (feature.title) }
                            p.lead { (feature.lead) }
                            ul.points { @for point in feature.points { li { (point) } } }
                            @if let Some((href, text)) = feature.more { a.more href=(href) { (text) " →" } }
                        }
                        figure.shot.reveal { (clip(feature.id, feature.title)) }
                    }
                }
            }
            section {
                div.wrap {
                    h2.center { "Сколько уже сделано" }
                    div.grid.two {
                        @for (name, id, percent) in services {
                            a.card.score href=(format!("/progress#{id}")) {
                                span.num { (percent) "%" }
                                h3 { (name) }
                                progress max="100" value=(percent) aria-label=(format!("Готовность {name}")) {}
                            }
                        }
                    }
                    p.center { a.more href="/progress" { "Сейф, доска, музыка и всё остальное →" } }
                    div.grid {
                        @for (title, text) in EXTRAS { div.card { h3 { (title) } p { (text) } } }
                    }
                }
            }
            section #start {
                div.wrap.narrow {
                    h2.center { "Как установить" }
                    p.center.muted { "Готового установщика пока нет: Napas собирается из исходников." }
                    ol.steps {
                        li { "Установи " a href="https://rustup.rs" { "Rust" } ", Git, CMake, NASM и LLVM." }
                        li { "Скопируй " code { ".env.example" } " в " code { ".env" } " и впиши ключи Telegram с " a href="https://my.telegram.org" { "my.telegram.org" } "." }
                        li { "Запусти:" pre { code { "cargo run --release -p napas-client" } } }
                    }
                    p.center.muted { "При первом запуске придумай мастер-пароль и запомни его: восстановить нельзя." }
                    p.center { a.btn href=(GITHUB) { "Открыть на GitHub" } }
                }
            }
        },
    )
}
