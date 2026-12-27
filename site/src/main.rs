//! Сайт Napas: главная и «Что нового» (из `CHANGELOG.md`), картинки и видео — из `static/`.
//! Запуск: `cargo run --release` в этой папке; адрес — `NAPAS_SITE_ADDR` (по умолчанию 127.0.0.1:8080).

use std::{path::PathBuf, sync::LazyLock};

use axum::{
    Router,
    http::{HeaderValue, StatusCode, header},
    routing::get,
};
use maud::{DOCTYPE, Markup, PreEscaped, html};
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};

const GITHUB: &str = "https://github.com/pirateorno/napas";

/// Записи `CHANGELOG.md` без вступления; заголовок `## [0.4.0] - 2026-12-27` становится `0.4.0 · 2026-12-27`.
static CHANGELOG: LazyLock<String> = LazyLock::new(|| changelog_html(include_str!("../../CHANGELOG.md")));
/// Последняя выпущенная версия — первая датированная запись.
static VERSION: LazyLock<&'static str> = LazyLock::new(|| latest_version(include_str!("../../CHANGELOG.md")));

fn changelog_html(source: &str) -> String {
    let body = source.find("\n## ").map_or(source, |at| &source[at + 1..]);
    let markdown: String = body
        .lines()
        .map(|line| match line.strip_prefix("## [") {
            Some(rest) if rest.starts_with("Unreleased]") => "## Скоро".to_owned(),
            Some(rest) => format!("## {}", rest.replacen("] - ", " · ", 1).replace(']', "")),
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new(&markdown));
    html
}

fn latest_version(source: &str) -> &str {
    source
        .lines()
        .filter_map(|line| line.strip_prefix("## ["))
        .find(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .and_then(|rest| rest.split(']').next())
        .unwrap_or("")
}

struct Feature {
    id: &'static str,
    kicker: &'static str,
    title: &'static str,
    lead: &'static str,
    points: &'static [&'static str],
    shot: &'static str,
}

const FEATURES: &[Feature] = &[
    Feature {
        id: "telegram",
        kicker: "Telegram",
        title: "Почти всё, что в официальном клиенте",
        lead: "Папки, архив, «Избранное», форумы с темами и комментарии к постам. Тысячи сообщений листаются без рывков.",
        points: &[
            "Фото, видео, кружочки, голосовые, стикеры, GIF и альбомы",
            "Реакции, ответы, опросы, отложенные сообщения, кнопки ботов",
            "Анти-удаление: удалённые и изменённые сообщения остаются у тебя",
            "Перевод сообщений и проверка ссылок перед переходом",
        ],
        shot: "chats",
    },
    Feature {
        id: "board",
        kicker: "Доска",
        title: "Связи между людьми и сообщениями",
        lead: "Закрепляй сообщения и людей, пиши заметки и соединяй карточки линиями. Удалённое сообщение остаётся на доске с пометкой.",
        points: &[
            "График онлайна за 14 дней для тех, за кем ты следишь",
            "Хронология имён, @username и описаний",
            "Поиск ссылок, почты, телефонов и кошельков в тексте",
            "Экспорт доски в зашифрованный файл .napas",
        ],
        shot: "board",
    },
    Feature {
        id: "personas",
        kicker: "Персоны",
        title: "Несколько жизней в одном окне",
        lead: "У каждой Персоны свои аккаунты, переписка, настройки и свой прокси. Переключение — одним кликом.",
        points: &[
            "Telegram и Discord Персоны ходят только через её прокси",
            "Режим призрака: читай без «прочитано» и «печатает…»",
            "Режим сна: предупредит, если пишешь, когда Персона «спит»",
        ],
        shot: "personas",
    },
    Feature {
        id: "safe",
        kicker: "Сейф",
        title: "Без мастер-пароля с диска не прочитать ничего",
        lead: "Переписка, медиа и сессии зашифрованы. Скопированная папка профиля без пароля бесполезна.",
        points: &[
            "Быстрый вход по PIN, который хранит чип TPM",
            "Ctrl+Shift+L — блокировка, Ctrl+Alt+Shift+L — экстренный выход",
            "Сам блокируется через 10 минут простоя и вместе с Windows",
        ],
        shot: "vault",
    },
];

const EXTRAS: &[(&str, &str)] = &[
    ("Музыка", "Spotify прямо в приложении: обложка, управление и текст песни строчка за строчкой."),
    ("Остров", "Чёрная «пилюля» сверху экрана: трек и новые сообщения поверх всех окон, даже игр."),
    ("Discord", "Личный аккаунт рядом с Telegram, свой вход у каждой Персоны."),
    ("Оформление", "Стекло, плоская тема, Windows 95 и Windows 7 — со снегом или дождём на обоях."),
    ("Командная палитра", "Ctrl+P — любой чат и любое действие с клавиатуры."),
    ("Rust и видеокарта", "Нативное окно на Makepad: мгновенный запуск и мало памяти."),
];

fn page(title: &str, main: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="ru" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) }
                meta name="description" content="Napas — нативный клиент для Windows: Telegram, Discord и Spotify в одном быстром окне. Без браузера, без слежки, без лишней памяти.";
                meta property="og:title" content=(title);
                meta property="og:image" content="/static/media/poster.jpg";
                meta name="theme-color" content="#10131f";
                link rel="icon" href="/static/favicon.svg" type="image/svg+xml";
                link rel="stylesheet" href="/static/style.css";
                script src="/static/app.js" defer {}
            }
            body {
                a.skip href="#main" { "К содержимому" }
                header.top {
                    div.wrap.bar {
                        a.mark href="/" { span.dot {} "Napas" }
                        nav aria-label="Разделы" {
                            a href="/#telegram" { "Возможности" }
                            a href="/#safe" { "Безопасность" }
                            a href="/changelog" { "Что нового" }
                            a.nav-cta href="/#start" { "Скачать" }
                        }
                    }
                }
                main #main { (main) }
                footer.foot {
                    div.wrap {
                        p { "Napas " (*VERSION) " · " a href=(GITHUB) { "Исходники на GitHub" } }
                        p.fine { "Telegram, Discord и Spotify — товарные знаки их владельцев. Napas не связан с ними." }
                    }
                }
            }
        }
    }
}

async fn home() -> Markup {
    page(
        "Napas — все чаты в одном окне",
        html! {
            section.hero {
                div.wrap {
                    p.badge { "Версия " (*VERSION) " · Windows" }
                    h1 { "Все твои чаты" br; span.grad { "в одном быстром окне" } }
                    p.lead { "Telegram, Discord и Spotify в одном нативном приложении. Без браузера, без слежки, без лишней памяти." }
                    div.actions {
                        a.btn href="#start" { "Как установить" }
                        a.btn.ghost href="#tour" { "Смотреть видео" }
                    }
                }
                div.wrap #tour {
                    figure.window.reveal {
                        div.chrome aria-hidden="true" { i {} i {} i {} }
                        video src="/static/media/tour.mp4" poster="/static/media/poster.jpg" autoplay muted loop playsinline preload="metadata"
                            aria-label="Napas в работе: чаты, доска, Персоны и настройки" {}
                    }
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
                        }
                        figure.shot.reveal {
                            img src=(format!("/static/media/{}.jpg", feature.shot)) alt=(format!("Экран «{}» в Napas", feature.kicker)) width="1600" height="1021" loading="lazy" decoding="async";
                        }
                    }
                }
            }
            section.extras {
                div.wrap {
                    h2.center { "И ещё" }
                    div.grid {
                        @for (title, text) in EXTRAS {
                            div.card.reveal { h3 { (title) } p { (text) } }
                        }
                    }
                }
            }
            section.start #start {
                div.wrap.narrow {
                    h2.center { "Как установить" }
                    p.center.muted { "Пока Napas собирается из исходников — это три шага." }
                    ol.steps {
                        li { "Установи " a href="https://rustup.rs" { "Rust" } "." }
                        li { "Скопируй " code { ".env.example" } " в " code { ".env" } " и впиши ключи Telegram с " a href="https://my.telegram.org" { "my.telegram.org" } "." }
                        li { "Запусти:" pre { code { "cargo run --release -p napas-client" } } }
                    }
                    p.center.muted { "При первом запуске Napas попросит придумать мастер-пароль. Запомни его: восстановить нельзя." }
                    p.center { a.btn href=(GITHUB) { "Открыть на GitHub" } }
                }
            }
        },
    )
}

async fn changelog() -> Markup {
    page(
        "Что нового — Napas",
        html! {
            section.prose {
                div.wrap.narrow {
                    h1 { "Что нового" }
                    (PreEscaped(CHANGELOG.as_str()))
                }
            }
        },
    )
}

async fn not_found() -> (StatusCode, Markup) {
    let body = html! {
        section.hero {
            div.wrap.narrow {
                h1 { "404" }
                p.lead { "Такой страницы нет." }
                a.btn href="/" { "На главную" }
            }
        }
    };
    (StatusCode::NOT_FOUND, page("Не найдено — Napas", body))
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("NAPAS_SITE_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    // Запуск из папки сайта или из любой другой: тогда — папка рядом с исходниками.
    let assets = std::env::var("NAPAS_SITE_STATIC").map(PathBuf::from).unwrap_or_else(|_| {
        let here = PathBuf::from("static");
        if here.is_dir() { here } else { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/static")) }
    });

    let header = |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    let statics = Router::new()
        .fallback_service(ServeDir::new(assets))
        .layer(header(header::CACHE_CONTROL, "public, max-age=86400"));
    let app = Router::new()
        .route("/", get(home))
        .route("/changelog", get(changelog))
        .nest("/static", statics)
        .fallback(not_found)
        .layer(header(header::CONTENT_SECURITY_POLICY, "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'"))
        .layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header(header::REFERRER_POLICY, "strict-origin-when-cross-origin"));

    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap_or_else(|error| panic!("{addr}: {error}"));
    println!("Napas site: http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async { _ = tokio::signal::ctrl_c().await })
        .await
        .expect("server stopped with an error");
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Changelog\n\nintro\n\n## [Unreleased]\n\n## [0.4.0] - 2026-12-27\n\n- Доска\n";

    #[test]
    fn changelog_drops_intro_and_formats_headings() {
        let html = changelog_html(SAMPLE);
        assert!(!html.contains("intro"));
        assert!(html.contains("<h2>Скоро</h2>"));
        assert!(html.contains("<h2>0.4.0 · 2026-12-27</h2>"));
        assert!(html.contains("<li>Доска</li>"));
    }

    #[test]
    fn version_is_first_dated_entry() {
        assert_eq!(latest_version(SAMPLE), "0.4.0");
    }
}
