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
                        qr: None,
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
        if self.ui.button(cx, ids!(telegram_qr_toggle)).clicked(actions) {
            let qr = step != TelegramStep::Qr;
            self.send_telegram_login(cx, TelegramCommand::Qr(qr));
            return true;
        }
        let entry = match step {
            TelegramStep::Connecting => return true,
            TelegramStep::Retry | TelegramStep::Qr => None,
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
                TelegramStep::Qr => TelegramCommand::Qr(true),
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
            self.send_telegram_login(cx, command);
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
        self.chat.leave_service();
        self.chat.service = service;
        self.show_home(cx, false);
        self.chat_response(cx, crate::chat_worker::Response::Ready(Box::default()));
        if service == Service::Telegram {
            self.telegram_login(
                cx,
                TelegramLogin {
                    step: TelegramStep::Connecting,
                    text: "Открываю Telegram…".into(),
                        qr: None,
                },
            );
        } else {
            self.clear_telegram_secrets(cx);
            self.show_telegram(cx, false);
            self.status(cx, "Открываю чаты Discord…");
        }
    }

    fn send_telegram_login(&mut self, cx: &mut Cx, command: TelegramCommand) {
        if self.chat.send(Request::Telegram(command)) {
            self.clear_telegram_secrets(cx);
            self.telegram_login(
                cx,
                TelegramLogin {
                    step: TelegramStep::Connecting,
                    text: "Ожидаю ответ Telegram…".into(),
                    qr: None,
                },
            );
        } else {
            self.ui
                .label(cx, ids!(telegram_status))
                .set_text(cx, "Очередь Telegram занята");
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
        self.ui
            .view(cx, ids!(telegram_qr_row))
            .set_visible(cx, step == TelegramStep::Qr);
        let texture = update.qr.as_deref().and_then(|url| qr_texture(cx, url));
        // An error on the QR step has no code to show: only the refresh button stays.
        self.ui
            .view(cx, ids!(telegram_qr_box))
            .set_visible(cx, texture.is_some());
        self.ui.image(cx, ids!(telegram_qr)).set_texture(cx, texture);
        let toggle = self.ui.button(cx, ids!(telegram_qr_toggle));
        toggle.set_visible(cx, matches!(step, TelegramStep::Phone | TelegramStep::Qr));
        toggle.set_text(
            cx,
            if step == TelegramStep::Qr { "Войти по номеру" } else { "Войти по QR-коду" },
        );
        let submit = self.ui.button(cx, ids!(telegram_submit));
        submit.set_visible(cx, step != TelegramStep::Connecting);
        submit.set_text(
            cx,
            match step {
                TelegramStep::Retry => "Повторить",
                TelegramStep::Qr => "Обновить QR-код",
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

/// Pixels per QR module: sharp edges without relying on texture filtering.
const QR_MODULE_PX: usize = 6;
/// White border around the code, in modules (the QR standard asks for 4).
const QR_QUIET: usize = 4;

/// Black-on-white BGRA pixels of `text` as a QR code, and the side in pixels.
fn qr_pixels(text: &str) -> Option<(Vec<u32>, usize)> {
    let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).ok()?;
    let modules = code.size() as usize;
    let side = (modules + 2 * QR_QUIET) * QR_MODULE_PX;
    let mut pixels = vec![0xffff_ffff; side * side];
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = (index % side / QR_MODULE_PX, index / side / QR_MODULE_PX);
        let inside = |v: usize| v.checked_sub(QR_QUIET).filter(|&v| v < modules);
        if let (Some(x), Some(y)) = (inside(x), inside(y))
            && code.get_module(x as i32, y as i32)
        {
            *pixel = 0xff00_0000;
        }
    }
    Some((pixels, side))
}

fn qr_texture(cx: &mut Cx, text: &str) -> Option<Texture> {
    let (pixels, side) = qr_pixels(text)?;
    Some(Texture::new_with_format(
        cx,
        TextureFormat::VecBGRAu8_32 {
            width: side,
            height: side,
            data: Some(pixels),
            updated: TextureUpdated::Full,
        },
    ))
}

#[cfg(test)]
mod qr_tests {
    #[test]
    fn qr_link_renders_with_quiet_zone_and_finder_pattern() {
        let (pixels, side) = super::qr_pixels("tg://login?token=AAAA").unwrap();
        assert_eq!(side % super::QR_MODULE_PX, 0);
        assert_eq!(pixels.len(), side * side);
        let at = |x: usize, y: usize| pixels[y * side + x];
        let quiet = super::QR_QUIET * super::QR_MODULE_PX;
        assert_eq!(at(0, 0), 0xffff_ffff);
        assert_eq!(at(quiet - 1, quiet - 1), 0xffff_ffff);
        // Top-left finder pattern starts with a dark module right after the quiet zone.
        assert_eq!(at(quiet, quiet), 0xff00_0000);
    }
}
