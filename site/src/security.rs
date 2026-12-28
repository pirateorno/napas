//! «Безопасность»: жизненные ситуации, пример шифрования в браузере и честный список того, от чего Napas не защищает.

use maud::{Markup, html};

use crate::Snippet;

struct Case {
    title: &'static str,
    /// Что увидит чужой человек.
    sees: &'static str,
    why: &'static str,
    you: &'static str,
    code: Snippet,
}

const CASES: &[Case] = &[
    Case {
        title: "Украли ноутбук",
        sees: "Файлы, которые нельзя прочитать. Чтобы их открыть, нужен мастер-пароль.",
        why: "Если был включён PIN, его проверяет чип внутри этого ноутбука. После пяти ошибок подряд PIN удаляется, и остаётся только пароль.",
        you: "С телефона открой Telegram → Настройки → Устройства и заверши сессию Napas.",
        code: Snippet {
            file: "crates/napas-client/src/vault_ui.rs",
            code: "const PIN_ATTEMPTS: u32 = 5;",
        },
    },
    Case {
        title: "Скопировали папку Napas",
        sees: "Имена и размеры файлов, но не то, что внутри. PIN на другом компьютере не сработает.",
        why: "База, фото, входы в аккаунты и список Персон зашифрованы. Каждый файл ещё и привязан к своему месту: подложить один вместо другого не выйдет.",
        you: "Придумай длинный пароль: копию можно перебирать сколько угодно. Napas принимает не короче 12 символов.",
        code: Snippet {
            file: "crates/napas-core/src/vault.rs",
            code: "const SEALED_AT: &[u8; 10] = b\"NAPAS-ENC2\";\n…\naad.extend(inside.to_string_lossy().replace('\\\\', \"/\").bytes());",
        },
    },
    Case {
        title: "Кто-то сел за твой компьютер",
        sees: "Экран блокировки, если Napas заблокирован. Если ты оставил его открытым — твои чаты.",
        why: "Napas блокируется вместе с Windows и через 10 минут без мыши и клавиатуры.",
        you: "Уходишь — нажми Win+L или Ctrl+Shift+L.",
        code: Snippet {
            file: "crates/napas-client/src/guard.rs",
            code: "locked || idle || debugged",
        },
    },
    Case {
        title: "Ты забыл мастер-пароль",
        sees: "Никто не откроет, и ты тоже. Кнопки «восстановить» нет.",
        why: "Пароль нигде не хранится, поэтому выдать его не может ни Napas, ни его автор. Копия сейфа спасает от потери файла, а не от забытого пароля.",
        you: "Запиши пароль на бумаге. Обычная переписка останется в облаке Telegram, а удалённые собеседником сообщения и доски пропадут.",
        code: Snippet {
            file: "crates/napas-core/src/vault.rs",
            code: "#[error(\"неверный пароль\")]\nWrongPassword,",
        },
    },
    Case {
        title: "Другая программа хочет прочитать память Napas",
        sees: "Обычной программе Windows откажет.",
        why: "При запуске Napas запрещает другим программам читать свою память и внедрять в неё код. Программа с правами администратора этот запрет обойдёт.",
        you: "Не запускай незнакомое от имени администратора.",
        code: Snippet {
            file: "crates/napas-client/src/guard.rs",
            code: "// but get no memory reads or writes, injected threads or handle duplication.\n// SYSTEM keeps full access; elevated admins with SeDebugPrivilege still pass.",
        },
    },
    Case {
        title: "Ты не хочешь светить свой IP",
        sees: "Telegram и Discord видят адрес прокси Персоны, а не твой.",
        why: "Если прокси перестал отвечать, Napas остаётся без связи и не идёт напрямую. Spotify общий для всех Персон и прокси не использует.",
        you: "Задай прокси в настройках Персоны до входа в аккаунт.",
        code: Snippet {
            file: "services/napas-discord/src/session.rs",
            code: "// socks5h: names resolve at the proxy, so DNS does not leak the real address either.\nSome(proxy) => builder.proxy(wreq::Proxy::all(proxy.replacen(\"socks5://\", \"socks5h://\", 1))?),",
        },
    },
];

const LIMITS: &[(&str, &str)] = &[
    (
        "Вирус на разблокированном компьютере",
        "Он может снимать экран и записывать клавиши, а с правами администратора — читать память.",
    ),
    (
        "Сам Telegram и Discord",
        "Обычные чаты хранятся на их серверах. Napas шифрует только то, что лежит у тебя.",
    ),
    (
        "Собеседник",
        "Он может сделать снимок экрана или переслать сообщение.",
    ),
    (
        "Слабый пароль",
        "«qwerty123456» подберут, как бы хорошо ни было зашифровано.",
    ),
    (
        "Спящий режим с открытым Napas",
        "Windows записывает память на диск, и ключ может попасть туда. Сначала заблокируй Napas.",
    ),
];

#[cfg(test)]
pub fn snippets() -> impl Iterator<Item = &'static Snippet> {
    CASES.iter().map(|case| &case.code)
}

pub async fn page() -> Markup {
    crate::page(
        "Безопасность — Napas",
        html! {
            section.hero.small {
                div.wrap.narrow {
                    h1 { "Безопасность простыми словами" }
                    p.lead { "Всё, что Napas хранит на диске, лежит в сейфе. Сейф открывает только твой мастер-пароль." }
                }
            }
            section.sim-section {
                div.wrap {
                    h2.center { "Попробуй сам" }
                    p.center.muted { "Зашифруй сообщение, потом поменяй в пароле одну букву и попробуй открыть." }
                    noscript { p.center.muted { "Для примера нужен JavaScript." } }
                    div.sim #crypt hidden {
                        form.sim-form {
                            label { "Сообщение" input type="text" name="text" value="Встречаемся в семь у фонтана" maxlength="200" autocomplete="off"; }
                            label { "Пароль" input type="text" name="password" value="синий кит играет джаз" maxlength="100" autocomplete="off"; }
                            div.actions {
                                button.btn type="submit" { "Зашифровать" }
                                button.btn.ghost type="button" name="open" disabled { "Открыть" }
                            }
                            p.fine { "Пример считает твой браузер, ничего не отправляя. Он использует AES-GCM, а Napas — XChaCha20-Poly1305: принцип тот же. Свой настоящий пароль сюда не вводи." }
                        }
                        div.disk {
                            p.kicker { "Так это лежит на диске" }
                            pre.bytes { "…" }
                            p.result aria-live="polite" {}
                        }
                    }
                }
            }
            section {
                div.wrap {
                    h2.center { "Что будет, если…" }
                    div.cases {
                        @for case in CASES {
                            article.card.case {
                                h3 { (case.title) }
                                p.sees { (case.sees) }
                                p { (case.why) }
                                p.you { strong { "Что сделать тебе. " } (case.you) }
                                details { summary { "Как это в коде" } (case.code.html()) }
                            }
                        }
                    }
                }
            }
            section {
                div.wrap.narrow {
                    h2.center { "От чего Napas не защитит" }
                    dl.limits { @for (title, text) in LIMITS { dt { (title) } dd { (text) } } }
                    p.center { a.btn.ghost href="/how#login" { "Вход по шагам, с кодом" } }
                }
            }
        },
    )
}
