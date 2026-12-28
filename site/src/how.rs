//! «Как работает»: симулятор входа и отправки (шаги — в `static/site.js`) и разбор по шагам с настоящим кодом.

use maud::{Markup, html};

use crate::Snippet;

struct Step {
    title: &'static str,
    text: &'static str,
    code: Option<Snippet>,
}

struct Flow {
    id: &'static str,
    title: &'static str,
    lead: &'static str,
    steps: &'static [Step],
}

const VAULT: &str = "crates/napas-core/src/vault.rs";
const CHAT_UI: &str = "crates/napas-client/src/chat_ui.rs";
const COMPOSE: &str = "crates/napas-client/src/chat_ui/compose.rs";
const WORKER: &str = "crates/napas-client/src/chat_worker/telegram.rs";
const LIVE: &str = "crates/napas-client/src/chat_worker/telegram/live.rs";

const FLOWS: &[Flow] = &[
    Flow {
        id: "login",
        title: "Ты входишь",
        lead: "До правильного пароля Napas не открывает ни сеть, ни переписку.",
        steps: &[
            Step {
                title: "Пароль превращается в ключ",
                text: "Argon2id специально работает медленно и занимает 64 МБ памяти. Тебе это доля секунды, а тому, кто перебирает миллионы паролей, — годы. Сам пароль нигде не хранится.",
                code: Some(Snippet {
                    file: VAULT,
                    code: "/// 64 MiB, 3 passes, 1 lane (OWASP's Argon2id floor is 19 MiB / 2 passes).\nconst COST: [u32; 3] = [64 * 1024, 3, 1];\n…\nlet kek = derive(password, salt, cost)?;",
                }),
            },
            Step {
                title: "Этот ключ открывает другой, главный",
                text: "Данные зашифрованы случайным ключом, а он лежит в файле vault.bin под твоим паролем. Поэтому смена пароля занимает миг: перешифровать надо только 32 байта. Пароль неверный — файл просто не расшифруется.",
                code: Some(Snippet {
                    file: VAULT,
                    code: ".decrypt(XNonce::from_slice(nonce), Payload { msg: wrapped, aad: header })\n.map_err(|_| VaultError::WrongPassword)?,",
                }),
            },
            Step {
                title: "Napas читает список Персон",
                text: "В нём прокси, часовой пояс и режимы. Если список повреждён, неизвестно, через какой прокси идти, — и сеть не запускается совсем.",
                code: Some(Snippet {
                    file: CHAT_UI,
                    code: "if self.personas_broken {\n    // Fail closed: the Persona's proxy is unknown, so nothing may go online directly.\n    …\n    return;\n}\nlet passport = self.persona_passport();",
                }),
            },
            Step {
                title: "Подключение через прокси Персоны",
                text: "Прокси задаётся один раз, при подключении, и через него идёт всё: сообщения, фото и файлы. Запасного прямого пути нет.",
                code: Some(Snippet {
                    file: WORKER,
                    code: "Ok(config) => rpc(TelegramSession::with_config(&self.profile, config, self.passport.proxy.as_deref())).await,",
                }),
            },
            Step {
                title: "Проверка входа в Telegram",
                text: "Если вход уже был, Telegram узнаёт сессию и сразу показывает чаты. Если нет, Napas попросит номер или QR-код, а затем облачный пароль.",
                code: Some(Snippet {
                    file: WORKER,
                    code: "LoginCommand::Phone(phone) => rpc(session.request_code(&phone)).await,\nLoginCommand::Code(code) => rpc(session.submit_code(&code)).await.map(|_| ()),\nLoginCommand::Password(password) => {\n    rpc(session.submit_password(&password)).await\n}",
                }),
            },
        ],
    },
    Flow {
        id: "message",
        title: "Ты отправляешь сообщение",
        lead: "Между Enter и галочкой проходит пять шагов.",
        steps: &[
            Step {
                title: "Проверка текста",
                text: "Пустое не уходит, в чате только для чтения отправка закрыта. Предел — 4096 символов в Telegram и 2000 в Discord.",
                code: Some(Snippet {
                    file: COMPOSE,
                    code: "let limit = self.chat.message_limit();\nif body.chars().take(limit + 1).count() > limit {\n    self.status(cx, &format!(\"Максимум {limit} символов\"));\n    return;\n}",
                }),
            },
            Step {
                title: "Не спит ли Персона",
                text: "По легенде твоя Персона живёт в другом часовом поясе и сейчас спит? Napas остановит первое нажатие и предупредит. Второе отправит.",
                code: Some(Snippet {
                    file: COMPOSE,
                    code: "if !self.chat.schedule_open && self.legend_asleep(cx, &channel) {\n    return;\n}",
                }),
            },
            Step {
                title: "Сообщение сразу появляется в чате",
                text: "Окно не ждёт интернет: показывает сообщение как отправляемое и кладёт его в очередь фонового потока. Поэтому интерфейс не замирает на плохой связи.",
                code: Some(Snippet {
                    file: COMPOSE,
                    code: "if !self.chat.send(request) {\n    self.status(cx, \"Не удалось поставить сообщение в очередь\");\n    return;\n}\n…\nself.chat.pending.insert(id, row.clone());\nself.chat.rows.push(row);",
                }),
            },
            Step {
                title: "Фоновый поток отправляет его в Telegram",
                text: "Находит получателя, превращает разметку в формат Telegram и отправляет по уже открытому соединению — тому самому, через прокси Персоны.",
                code: Some(Snippet {
                    file: "services/napas-telegram/src/client.rs",
                    code: "let peer = self.peer_ref(channel).await?;\n…\nlet input = crate::markdown::input_message(text)\n    .reply_to(reply_to)\n    .silent(silent);\nlet message = self.client.send_message(peer, input).await?;",
                }),
            },
            Step {
                title: "Ответ сохраняется в зашифрованную базу",
                text: "Telegram подтвердил — сообщение получает настоящий номер и ложится в базу на диске. Не получилось — текст не пропадёт: он вернётся в черновик или в буфер обмена.",
                code: Some(Snippet {
                    file: LIVE,
                    code: "self.cache_after_mutation(&saved, output);\nOk(saved)",
                }),
            },
        ],
    },
    Flow {
        id: "incoming",
        title: "Тебе пишут",
        lead: "И что происходит, когда собеседник передумал.",
        steps: &[
            Step {
                title: "Сообщение приходит и сохраняется",
                text: "Фоновый поток кладёт его в зашифрованную базу, а потом показывает в чате, в уведомлении или на Острове.",
                code: Some(Snippet {
                    file: LIVE,
                    code: "TelegramEvent::NewMessage(mut message) | TelegramEvent::MessageEdited(mut message) => {",
                }),
            },
            Step {
                title: "Отметка «прочитано» — если ты не призрак",
                text: "В режиме призрака Napas не сообщает Telegram, что ты прочитал сообщение или печатаешь.",
                code: Some(Snippet {
                    file: LIVE,
                    code: "Request::Typing(_, _) if self.ghost => return,\n…\nif self.ghost || self.channel.as_ref() != Some(&channel) {\n    return;\n}",
                }),
            },
            Step {
                title: "Собеседник удалил сообщение",
                text: "Napas не стирает его, а помечает временем удаления. То, что пришло, пока Napas был выключен, и удалено до запуска, вернуть нельзя.",
                code: Some(Snippet {
                    file: "crates/napas-core/src/storage/anti_delete.sql",
                    code: "ALTER TABLE messages ADD COLUMN deleted_at_ms INTEGER;",
                }),
            },
        ],
    },
    Flow {
        id: "lock",
        title: "Ты блокируешь Napas",
        lead: "Это не шторка поверх окна: сессия закрывается целиком.",
        steps: &[
            Step {
                title: "Всё останавливается",
                text: "Telegram, Discord и музыка отключаются. Имена Персон и логины прокси уходят из памяти.",
                code: Some(Snippet {
                    file: "crates/napas-client/src/vault_ui.rs",
                    code: "self.end_session(cx);",
                }),
            },
            Step {
                title: "Ключи стираются",
                text: "Память с ключами заполняется нулями. С этого момента Napas и сам не может прочитать свои файлы, пока ты не введёшь пароль.",
                code: Some(Snippet {
                    file: VAULT,
                    code: "pub fn deactivate() {\n    *DATA_KEY.write().unwrap_or_else(|poison| poison.into_inner()) = None;\n    *DATABASE_KEY.write().unwrap_or_else(|poison| poison.into_inner()) = None;\n}",
                }),
            },
        ],
    },
];

#[cfg(test)]
pub fn snippets() -> impl Iterator<Item = &'static Snippet> {
    FLOWS
        .iter()
        .flat_map(|flow| flow.steps)
        .filter_map(|step| step.code.as_ref())
}

pub async fn page() -> Markup {
    crate::page(
        "Как работает Napas",
        html! {
            section.hero.small {
                div.wrap.narrow {
                    h1 { "Что происходит внутри" }
                    p.lead { "Нажми кнопку и посмотри по шагам, что делает Napas. Ниже — те же шаги с кодом из приложения." }
                }
            }
            section.sim-section {
                div.wrap {
                    noscript { p.center.muted { "Для симулятора нужен JavaScript. Разбор ниже работает и без него." } }
                    div.sim #sim hidden {
                        form.sim-form {
                            fieldset.tabs {
                                legend.sr { "Что показать" }
                                label { input type="radio" name="flow" value="message" checked; span { "Сообщение" } }
                                label { input type="radio" name="flow" value="login"; span { "Вход" } }
                            }
                            div data-flow="message" {
                                label { "Сообщение" input type="text" name="text" value="Привет! Уже дома?" maxlength="5000" autocomplete="off"; }
                                label.check { input type="checkbox" name="asleep"; "У Персоны сейчас ночь" }
                            }
                            div data-flow="login" hidden {
                                label.check { input type="checkbox" name="wrong"; "Ошибиться в пароле" }
                                label.check { input type="checkbox" name="broken"; "Список Персон повреждён" }
                            }
                            label { "Персона"
                                select name="persona" {
                                    option value="home" { "Основной — без прокси" }
                                    option value="work" { "Работа — через прокси" }
                                    option value="ghost" { "Призрак — через прокси, без «печатает»" }
                                }
                            }
                            label.check { input type="checkbox" name="down"; "Прокси не отвечает" }
                            button.btn type="submit" { "Запустить" }
                            p.fine { "Это модель в браузере: ничего никуда не отправляется." }
                        }
                        ol.trace aria-live="polite" aria-label="Шаги" { li.idle { "Здесь появятся шаги" } }
                    }
                }
            }
            nav.jump aria-label="Разборы" { @for flow in FLOWS { a href=(format!("#{}", flow.id)) { (flow.title) } } }
            @for flow in FLOWS {
                section.flow id=(flow.id) {
                    div.wrap {
                        h2 { (flow.title) }
                        p.lead { (flow.lead) }
                        ol.walk {
                            @for step in flow.steps {
                                li {
                                    div { h3 { (step.title) } p { (step.text) } }
                                    @if let Some(code) = &step.code { (code.html()) }
                                }
                            }
                        }
                    }
                }
            }
        },
    )
}
