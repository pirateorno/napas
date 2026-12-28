//! Сайт Napas: главная, «Как работает», «Безопасность», «Готовность» и «Что нового» (из `CHANGELOG.md`);
//! картинки и видео — из `static/`.
//! Запуск: `cargo run --release` в этой папке; адрес — `NAPAS_SITE_ADDR` (по умолчанию 127.0.0.1:8080).

mod home;
mod how;
mod progress;
mod security;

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
static CHANGELOG: LazyLock<String> =
    LazyLock::new(|| changelog_html(include_str!("../../CHANGELOG.md")));
/// Последняя выпущенная версия — первая датированная запись.
static VERSION: LazyLock<&'static str> =
    LazyLock::new(|| latest_version(include_str!("../../CHANGELOG.md")));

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

/// Кусок настоящего кода Napas. Тест сверяет каждую строку с файлом; `…` — пропуск.
struct Snippet {
    file: &'static str,
    code: &'static str,
}

impl Snippet {
    fn html(&self) -> Markup {
        html! {
            figure.code {
                figcaption { (self.file) }
                pre tabindex="0" { code { (self.code) } }
            }
        }
    }
}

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
                meta property="og:image" content="/static/media/hero.jpg";
                meta name="theme-color" content="#10131f";
                link rel="icon" href="/static/favicon.svg" type="image/svg+xml";
                link rel="stylesheet" href="/static/site.css";
                script src="/static/site.js" defer {}
            }
            body {
                canvas #sky aria-hidden="true" {}
                a.skip href="#main" { "К содержимому" }
                header.top {
                    div.wrap.bar {
                        a.mark href="/" { span.dot {} "Napas" }
                        nav aria-label="Разделы" {
                            a href="/#telegram" { "Возможности" }
                            a href="/how" { "Как работает" }
                            a href="/security" { "Безопасность" }
                            a href="/progress" { "Готовность" }
                            a href="/changelog" { "Что нового" }
                            a.nav-cta href="/#start" { "Установить" }
                        }
                    }
                }
                main #main { (main) }
                div.dock role="group" aria-label="Оформление страницы" hidden {
                    button type="button" data-skin="glass" { "Стекло" }
                    button type="button" data-skin="retro" { "90-е" }
                    button type="button" data-skin="aero" { "Win 7" }
                    i {}
                    button type="button" data-weather="snow" { "Снег" }
                    button type="button" data-weather="rain" { "Дождь" }
                }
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
    let assets = std::env::var("NAPAS_SITE_STATIC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let here = PathBuf::from("static");
            if here.is_dir() {
                here
            } else {
                PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/static"))
            }
        });

    let header =
        |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    // Браузер переспрашивает по Last-Modified: после обновления сайта не остаётся старых стилей и видео.
    let statics = Router::new()
        .fallback_service(ServeDir::new(assets))
        .layer(header(header::CACHE_CONTROL, "no-cache"));
    let app = Router::new()
        .route("/", get(home::page))
        .route("/how", get(how::page))
        .route("/security", get(security::page))
        .route("/progress", get(progress::page))
        .route("/changelog", get(changelog))
        .nest("/static", statics)
        .fallback(not_found)
        .layer(header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'",
        ))
        .layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header(
            header::REFERRER_POLICY,
            "strict-origin-when-cross-origin",
        ));

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|error| panic!("{addr}: {error}"));
    println!("Napas site: http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async { _ = tokio::signal::ctrl_c().await })
        .await
        .expect("server stopped with an error");
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str =
        "# Changelog\n\nintro\n\n## [Unreleased]\n\n## [0.4.0] - 2026-12-27\n\n- Доска\n";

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

    #[test]
    fn snippets_are_the_real_code() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for snippet in crate::how::snippets().chain(crate::security::snippets()) {
            let source = std::fs::read_to_string(root.join(snippet.file)).expect(snippet.file);
            let lines: std::collections::HashSet<&str> = source.lines().map(str::trim).collect();
            for line in snippet
                .code
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && *line != "…")
            {
                assert!(
                    lines.contains(line),
                    "{}: нет строки «{line}»",
                    snippet.file
                );
            }
        }
    }
}
