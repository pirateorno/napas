use makepad_widgets::*;
use zeroize::Zeroizing;

use crate::{
    App,
    chat_worker::{Request, Service, TelegramCommand, TelegramLogin, TelegramStep},
};

pub(super) struct TelegramUi {
    step: TelegramStep,
    pub(super) screen_visible: bool,
}

impl Default for TelegramUi {
    fn default() -> Self {
        Self {
            step: TelegramStep::Connecting,
            screen_visible: false,
        }
    }
}

impl App {
    pub(super) fn telegram_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(telegram_service)).clicked(actions)
            && self.chat.enabled(Service::Telegram)
        {
            self.select_service(cx, Service::Telegram);
            return true;
        }
        if self.ui.button(cx, ids!(discord_service)).clicked(actions)
            && self.chat.enabled(Service::Discord)
        {
            self.select_service(cx, Service::Discord);
            return true;
        }
        if !self.chat.is_telegram() || self.chat.home {
            return false;
        }
        if self.ui.button(cx, ids!(telegram_back)).clicked(actions) {
            if self.chat.enabled(Service::Discord) {
                self.select_service(cx, Service::Discord);
            } else {
                self.show_home(cx, true);
            }
            return true;
        }
        if !self.chat.enabled(Service::Telegram) {
            return false;
        }
        if self.ui.button(cx, ids!(telegram_logout)).clicked(actions) {
            if self.chat.send(Request::Telegram(TelegramCommand::Logout)) {
                self.telegram_login(
                    cx,
                    TelegramLogin {
                        step: TelegramStep::Connecting,
                        text: "Выхожу из Telegram…".into(),
                    },
                );
            } else {
                self.status(cx, "Не удалось поставить выход в очередь");
            }
            return true;
        }
        if !self.ui.view(cx, ids!(telegram_screen)).visible() {
            return false;
        }
        let step = self.chat.telegram.step;
        let entry = match step {
            TelegramStep::Connecting => return true,
            TelegramStep::Retry => None,
            TelegramStep::Credentials => Some(ids!(telegram_api_hash)),
            TelegramStep::Phone => Some(ids!(telegram_phone)),
            TelegramStep::Code => Some(ids!(telegram_code)),
            TelegramStep::Password => Some(ids!(telegram_password)),
        };
        if self.ui.button(cx, ids!(telegram_submit)).clicked(actions)
            || entry.is_some_and(|id| self.ui.text_input(cx, id).returned(actions).is_some())
        {
            let text = |id| self.ui.text_input(cx, id).text();
            let command = match step {
                TelegramStep::Connecting => return true,
                TelegramStep::Retry => TelegramCommand::Retry,
                TelegramStep::Credentials => TelegramCommand::Credentials(
                    text(ids!(telegram_api_id)),
                    Zeroizing::new(text(ids!(telegram_api_hash))),
                ),
                TelegramStep::Phone => TelegramCommand::Phone(text(ids!(telegram_phone))),
                TelegramStep::Code => {
                    TelegramCommand::Code(Zeroizing::new(text(ids!(telegram_code))))
                }
                TelegramStep::Password => {
                    TelegramCommand::Password(Zeroizing::new(text(ids!(telegram_password))))
                }
            };
            if self.chat.send(Request::Telegram(command)) {
                self.clear_telegram_secrets(cx);
                self.telegram_login(
                    cx,
                    TelegramLogin {
                        step: TelegramStep::Connecting,
                        text: "Ожидаю ответ Telegram…".into(),
                    },
                );
            } else {
                self.ui
                    .label(cx, ids!(telegram_status))
                    .set_text(cx, "Очередь Telegram занята");
            }
        }
        true
    }

    pub(crate) fn select_service(&mut self, cx: &mut Cx, service: Service) {
        if self.chat.service == service && !self.chat.reopen_service {
            if self.chat.home {
                self.show_home(cx, false);
            }
            return;
        }
        self.stop_typing(cx);
        // The typing pause has not saved it yet: store the open chat's draft before it is cleared.
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            self.save_open_draft(cx);
        }
        if !self.chat.send(Request::Select(service)) {
            self.status(cx, "Не удалось переключить сервис");
            return;
        }
        self.chat.reopen_service = false;
        self.chat.service = service;
        self.show_home(cx, false);
        self.chat_response(cx, crate::chat_worker::Response::Ready(Box::default()));
        if service == Service::Telegram {
            self.telegram_login(
                cx,
                TelegramLogin {
                    step: TelegramStep::Connecting,
                    text: "Открываю Telegram…".into(),
                },
            );
        } else {
            self.clear_telegram_secrets(cx);
            self.show_telegram(cx, false);
            self.status(cx, "Открываю чаты Discord…");
        }
    }

    pub(super) fn telegram_login(&mut self, cx: &mut Cx, update: TelegramLogin) {
        self.chat.telegram.step = update.step;
        let step = update.step;
        self.ui
            .view(cx, ids!(telegram_api))
            .set_visible(cx, step == TelegramStep::Credentials);
        self.ui
            .view(cx, ids!(telegram_phone_row))
            .set_visible(cx, step == TelegramStep::Phone);
        self.ui
            .view(cx, ids!(telegram_code_row))
            .set_visible(cx, step == TelegramStep::Code);
        self.ui
            .view(cx, ids!(telegram_password_row))
            .set_visible(cx, step == TelegramStep::Password);
        let submit = self.ui.button(cx, ids!(telegram_submit));
        submit.set_visible(cx, step != TelegramStep::Connecting);
        submit.set_text(
            cx,
            match step {
                TelegramStep::Retry => "Повторить",
                TelegramStep::Phone => "Получить код",
                TelegramStep::Code | TelegramStep::Password => "Войти",
                _ => "Продолжить",
            },
        );
        self.ui
            .label(cx, ids!(telegram_status))
            .set_text(cx, &update.text);
        self.show_telegram(cx, true);
    }

    pub(super) fn show_telegram(&mut self, cx: &mut Cx, visible: bool) {
        self.chat.telegram.screen_visible = visible;
        self.refresh_screen(cx);
        if !visible {
            self.clear_telegram_secrets(cx);
        }
        self.ui.redraw(cx);
    }

    fn clear_telegram_secrets(&self, cx: &mut Cx) {
        for id in [
            ids!(telegram_api_hash),
            ids!(telegram_code),
            ids!(telegram_password),
        ] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
    }
}
