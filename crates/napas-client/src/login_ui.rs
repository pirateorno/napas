//! Sign-in screen: saved-login restore, email/phone + password, MFA and "sign in with a token".

use std::{sync::mpsc::SyncSender, time::Instant};

use makepad_widgets::*;
use napas_discord::auth::{AuthError, AuthRequest, LoginFlow, MfaMethod, Phase};

use crate::{
    App,
    login_worker::{self, Account, ConnectedAccount, LoginCommand, LoginEvent, Lookup},
};

/// The UI stops waiting for the saved-login lookup after this many seconds.
const LOOKUP_WAIT_SECS: f64 = 10.0;

#[derive(Default)]
pub struct LoginUi {
    pub(super) outgoing: Option<SyncSender<LoginCommand>>,
    pub(super) incoming: ToUIReceiver<LoginEvent>,
    pub(super) flow: LoginFlow,
    pub(super) account: Option<Account>,
    pub(super) screen_visible: bool,
    /// Late lookup or restore answers carry an older generation and are dropped.
    generation: u64,
    awaiting_lookup: bool,
    lookup_timer: Timer,
    cooldown_timer: Timer,
    method: Option<MfaMethod>,
    status: String,
}

impl LoginUi {
    fn send(&self, command: LoginCommand) -> bool {
        self.outgoing
            .as_ref()
            .is_some_and(|queue| queue.try_send(command).is_ok())
    }

    fn method(&self) -> MfaMethod {
        if let Phase::Mfa { options, .. } = self.flow.phase() {
            if let Some(method) = self.method.filter(|method| options.allows(*method)) {
                return method;
            }
            for method in [MfaMethod::Totp, MfaMethod::Backup, MfaMethod::Sms] {
                if options.allows(method) {
                    return method;
                }
            }
        }
        MfaMethod::Totp
    }
}

impl App {
    /// Starts sign-in. Returns `false` when this build has no network sign-in.
    pub(super) fn start_login(&mut self, cx: &mut Cx) -> bool {
        let persona = Some(self.personas.active.clone()).filter(|id| id != napas_core::personas::MAIN);
        let proxy = self.persona_passport().proxy;
        let Some(sender) = login_worker::start(self.login.incoming.sender(), persona, proxy) else {
            return false;
        };
        self.login.outgoing = Some(sender);
        self.login.generation += 1;
        self.login.awaiting_lookup = true;
        self.login.lookup_timer = cx.start_timeout(LOOKUP_WAIT_SECS);
        self.login
            .send(LoginCommand::Restore(self.login.generation));
        self.set_login_status("Ищу сохранённый вход…");
        self.show_login(cx, true);
        true
    }

    pub(super) fn stop_login(&mut self, cx: &mut Cx) {
        self.login.outgoing = None;
        // The old worker may still finish a sign-in: its answer belongs to the Persona just left.
        self.login.incoming = Default::default();
        self.login.generation += 1;
        self.login.awaiting_lookup = false;
        cx.stop_timer(self.login.lookup_timer);
        self.login.lookup_timer = Timer::default();
        cx.stop_timer(self.login.cooldown_timer);
        self.login.cooldown_timer = Timer::default();
        self.login.flow = LoginFlow::default();
        self.login.account = None;
        self.show_login(cx, false);
    }

    pub(super) fn login_event(&mut self, cx: &mut Cx, event: &Event) {
        if self.login.outgoing.is_none() {
            return;
        }
        match event {
            Event::Signal => {
                while let Ok(response) = self.login.incoming.try_recv() {
                    self.login_response(cx, response);
                }
            }
            Event::Actions(actions) if !self.chat.home => self.login_actions(cx, actions),
            _ if self.login.lookup_timer.is_event(event).is_some()
                && self.login.awaiting_lookup =>
            {
                // Discard the late lookup and let the owner sign in by hand.
                self.login.awaiting_lookup = false;
                self.login.generation += 1;
                self.set_login_status("Системное хранилище не ответило за 10 с, войдите вручную");
                self.open_form(cx);
            }
            _ if self.login.cooldown_timer.is_event(event).is_some() => {
                if self.login.flow.wait(Instant::now()).is_none() {
                    self.login.cooldown_timer = Timer::default();
                    self.set_login_status("");
                }
                self.refresh_login(cx);
            }
            _ => {}
        }
    }

    fn login_response(&mut self, cx: &mut Cx, response: LoginEvent) {
        let now = Instant::now();
        match response {
            LoginEvent::Unavailable(text) => {
                self.login.awaiting_lookup = false;
                self.set_login_status(&text);
            }
            LoginEvent::Lookup(generation, lookup) if generation == self.login.generation => {
                match lookup {
                    Lookup::Found => {
                        // The timer is for the store only; the network check has its own limits.
                        self.login.awaiting_lookup = false;
                        self.set_login_status("Сохранённый вход найден, подключаюсь к Discord…")
                    }
                    Lookup::Absent => {
                        self.login.awaiting_lookup = false;
                        self.set_login_status("Сохранённого входа нет");
                        self.open_form(cx);
                    }
                    Lookup::Failed(text) => {
                        self.login.awaiting_lookup = false;
                        self.set_login_status(&format!("Сохранённый вход недоступен: {text}"));
                        self.open_form(cx);
                    }
                }
            }
            LoginEvent::Restored(generation, result) if generation == self.login.generation => {
                self.login.awaiting_lookup = false;
                match result {
                    Ok(account) => self.signed_in(cx, account),
                    Err(AuthError::Unauthorized) => {
                        self.set_login_status("Сохранённая сессия отозвана, войдите снова");
                        self.open_form(cx);
                    }
                    Err(error) => {
                        self.set_login_status(&format!("Не удалось восстановить вход: {error}"));
                        self.open_form(cx);
                    }
                }
            }
            LoginEvent::Lookup(..) | LoginEvent::Restored(..) => {}
            LoginEvent::Reply(reply) => match self.login.flow.on_reply(reply, now) {
                Ok(Some(next)) => self.run(cx, next),
                Ok(None) => {
                    let sms_only = matches!(
                        self.login.flow.phase(),
                        Phase::Mfa {
                            sms_sent: false,
                            ..
                        }
                    ) && {
                        self.login.method = None;
                        self.login.method() == MfaMethod::Sms
                    };
                    let text = match self.login.flow.phase() {
                        Phase::Mfa { sms_sent: true, .. } => "Код отправлен по SMS".to_owned(),
                        Phase::Mfa { .. } => "Введите код двухфакторной аутентификации".to_owned(),
                        Phase::Captcha(_) => {
                            // Napas has no CAPTCHA view yet; the attempt ends here and the
                            // password is wiped with it.
                            let _ = self.login.flow.cancel();
                            AuthError::CaptchaUnavailable.to_string()
                        }
                        _ => String::new(),
                    };
                    self.set_login_status(&text);
                    self.clear_password(cx);
                    if sms_only && let Ok(request) = self.login.flow.request_sms(now) {
                        self.run(cx, request);
                    }
                }
                Err(AuthError::NoAttempt) => {}
                Err(error) => {
                    self.set_login_status(&error.to_string());
                    self.clear_password(cx);
                }
            },
            LoginEvent::Validated(result) => {
                let outcome = result.as_ref().map(|_| ()).map_err(Clone::clone);
                match (self.login.flow.on_validated(outcome, now), result) {
                    (Ok(()), Ok(account)) => self.signed_in(cx, account),
                    (Err(AuthError::UnexpectedReply), _) => {
                        self.set_login_status(
                            "Неожиданный ответ Discord. Подробности в discord-login.log",
                        );
                    }
                    (Err(error), _) => self.set_login_status(&error.to_string()),
                    _ => {}
                }
            }
            LoginEvent::LoggedOut(result) => match result {
                Ok(()) => self.set_login_status(
                    "Вы вышли. Сохранённый вход удалён; сессия на сервере не отзывалась",
                ),
                Err(text) => self.set_login_status(&format!(
                    "Вы вышли, но сохранённый вход удалить не удалось: {text}"
                )),
            },
        }
        self.refresh_login(cx);
    }

    fn login_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let now = Instant::now();
        if self.ui.button(cx, ids!(logout)).clicked(actions) {
            #[cfg(feature = "discord-login")]
            self.switch_chat_session(cx, None);
            self.login.generation += 1;
            self.login.account = None;
            self.login.flow.sign_out();
            self.login.send(LoginCommand::Logout);
            self.ui
                .check_box(cx, ids!(login_ack))
                .set_active(cx, false, Animate::No);
            self.open_form(cx);
            return;
        }
        if !self.ui.view(cx, ids!(login_screen)).visible() {
            return;
        }
        if let Some(active) = self.ui.check_box(cx, ids!(login_ack)).changed(actions) {
            self.login.flow.set_acknowledged(active);
        }
        if self.ui.button(cx, ids!(login_preview)).clicked(actions) {
            self.login.generation += 1;
            self.login.awaiting_lookup = false;
            self.show_login(cx, false);
            self.status(cx, "Локальный просмотр без входа");
            return;
        }
        if self.ui.button(cx, ids!(login_cancel)).clicked(actions) {
            match self.login.flow.cancel() {
                Ok(()) => self.set_login_status(&AuthError::Cancelled.to_string()),
                Err(error) => self.set_login_status(&error.to_string()),
            }
        }
        for (button, method) in [
            (ids!(mfa_totp), MfaMethod::Totp),
            (ids!(mfa_sms), MfaMethod::Sms),
            (ids!(mfa_backup), MfaMethod::Backup),
        ] {
            if self.ui.button(cx, button).clicked(actions) {
                self.login.method = Some(method);
            }
        }
        let password = self.ui.text_input(cx, ids!(login_password));
        let submit_password = self.ui.button(cx, ids!(login_submit)).clicked(actions)
            || password.returned(actions).is_some();
        let code_input = self.ui.text_input(cx, ids!(mfa_code));
        let submit_code = self.ui.button(cx, ids!(mfa_submit)).clicked(actions)
            || code_input.returned(actions).is_some();
        let token_input = self.ui.text_input(cx, ids!(token_input));
        let submit_token = self.ui.button(cx, ids!(token_submit)).clicked(actions)
            || token_input.returned(actions).is_some();
        let request = if submit_password {
            let login = self.ui.text_input(cx, ids!(login_name)).text();
            let secret = zeroize::Zeroizing::new(password.text());
            Some(self.login.flow.submit_password(&login, &secret, now))
        } else if submit_code {
            let code = zeroize::Zeroizing::new(code_input.text());
            let method = self.login.method();
            Some(self.login.flow.submit_mfa(method, &code, now))
        } else if self.ui.button(cx, ids!(mfa_send_sms)).clicked(actions) {
            Some(self.login.flow.request_sms(now))
        } else if submit_token {
            let token = zeroize::Zeroizing::new(token_input.text());
            let request = self.login.flow.submit_token(&token, now);
            if request.is_ok() {
                token_input.set_text(cx, "");
            }
            Some(request)
        } else {
            None
        };
        match request {
            Some(Ok(request)) => {
                self.login.generation += 1;
                self.login.awaiting_lookup = false;
                if matches!(request, AuthRequest::Mfa { .. }) {
                    code_input.set_text(cx, "");
                }
                self.run(cx, request);
            }
            Some(Err(error)) => self.set_login_status(&error.to_string()),
            None => {}
        }
        self.refresh_login(cx);
    }

    fn run(&mut self, _cx: &mut Cx, request: AuthRequest) {
        let label = match &request {
            AuthRequest::Validate(_) => "Проверяю сессию и жду READY…",
            AuthRequest::SendSms { .. } => "Отправляю SMS…",
            _ => "Отправляю запрос…",
        };
        if self.login.send(LoginCommand::Run(request)) {
            self.set_login_status(label);
        } else {
            // The worker cannot take it: the request never left, so the attempt ends here.
            self.login.flow.abandon();
            self.set_login_status(&AuthError::Busy.to_string());
        }
    }

    fn open_form(&mut self, cx: &mut Cx) {
        self.login.send(LoginCommand::Prepare);
        self.show_login(cx, true);
        self.refresh_login(cx);
    }

    fn signed_in(&mut self, cx: &mut Cx, connected: ConnectedAccount) {
        #[cfg(feature = "discord-login")]
        if let Some(session) = connected.session {
            self.switch_chat_session(cx, Some(session));
        }
        let account = connected.account;
        let storage = match account.saved {
            Some(true) => "вход сохранён в системном хранилище",
            Some(false) => "сохранить вход не удалось, он действует до закрытия Napas",
            None => "системное хранилище не ответило: вход может остаться сохранённым. Чтобы стереть его, нажмите «Выйти»",
        };
        self.status(cx, &format!("Вход выполнен: {}, {storage}", account.name));
        self.ui
            .label(cx, ids!(account_badge))
            .set_text(cx, &account.name);
        self.ui
            .label(cx, ids!(discord_account_badge))
            .set_text(cx, &account.name);
        self.login.account = Some(account);
        self.refresh_chat(cx);
        self.clear_password(cx);
        self.show_login(cx, false);
    }

    fn clear_password(&mut self, cx: &mut Cx) {
        if !matches!(
            self.login.flow.phase(),
            Phase::Submitting | Phase::Captcha(_)
        ) {
            self.ui
                .text_input(cx, ids!(login_password))
                .set_text(cx, "");
        }
    }

    pub(super) fn show_login(&mut self, cx: &mut Cx, visible: bool) {
        self.login.screen_visible = visible;
        self.refresh_screen(cx);
        if self.chat.is_telegram() {
            return;
        }
        self.ui
            .button(cx, ids!(logout))
            .set_visible(cx, self.login.account.is_some());
        if self.login.account.is_none() {
            self.ui.label(cx, ids!(account_badge)).set_text(cx, "Local");
            self.ui
                .label(cx, ids!(discord_account_badge))
                .set_text(cx, "Local");
        }
        self.ui.redraw(cx);
    }

    fn set_login_status(&mut self, text: &str) {
        self.login.status = text.to_owned();
    }

    fn refresh_login(&mut self, cx: &mut Cx) {
        let phase = self.login.flow.phase().clone();
        let busy = self.login.flow.is_busy() || self.login.awaiting_lookup;
        let mfa = matches!(phase, Phase::Mfa { .. });
        self.ui
            .view(cx, ids!(credentials_form))
            .set_visible(cx, !mfa);
        self.ui.view(cx, ids!(mfa_form)).set_visible(cx, mfa);
        self.ui
            .button(cx, ids!(login_cancel))
            .set_visible(cx, mfa && !busy);
        if let Phase::Mfa { options, sms_sent } = phase {
            let method = self.login.method();
            for (button, candidate, label) in [
                (ids!(mfa_totp), MfaMethod::Totp, "Приложение"),
                (ids!(mfa_sms), MfaMethod::Sms, "SMS"),
                (ids!(mfa_backup), MfaMethod::Backup, "Резервный"),
            ] {
                let button = self.ui.button(cx, button);
                button.set_visible(cx, options.allows(candidate));
                let marker = if candidate == method { "› " } else { "" };
                button.set_text(cx, &format!("{marker}{label}"));
            }
            self.ui
                .button(cx, ids!(mfa_send_sms))
                .set_visible(cx, method == MfaMethod::Sms);
            self.ui.button(cx, ids!(mfa_send_sms)).set_text(
                cx,
                if sms_sent {
                    "Отправить ещё раз"
                } else {
                    "Отправить SMS"
                },
            );
        }
        let mut status = self.login.status.clone();
        if let Some(wait) = self.login.flow.wait(Instant::now()) {
            status = AuthError::RateLimited(wait).to_string();
            cx.stop_timer(self.login.cooldown_timer);
            self.login.cooldown_timer = cx.start_timeout(1.0);
        } else {
            cx.stop_timer(self.login.cooldown_timer);
            self.login.cooldown_timer = Timer::default();
            if busy && status.is_empty() {
                status = "Подождите…".into();
            }
        }
        self.ui.label(cx, ids!(login_status)).set_text(cx, &status);
        self.ui.redraw(cx);
    }
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
mod tests {
    use std::sync::mpsc;

    use makepad_widgets::button::ButtonAction;

    use super::*;

    fn click(app: &mut App, cx: &mut Cx, path: &[LiveId]) {
        let widget = app.ui.widget(cx, path);
        assert!(!widget.is_empty());
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(
                widget.widget_uid(),
                ButtonAction::Clicked(KeyModifiers::default()),
            )
        });
        app.handle_event(cx, &Event::Actions(actions));
    }

    #[test]
    fn token_sign_in_needs_acknowledgement_and_logout_returns_to_the_form() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (sender, commands) = mpsc::sync_channel(8);
        app.login.outgoing = Some(sender);
        app.show_login(&mut cx, true);
        assert!(app.ui.view(&cx, ids!(login_screen)).visible());
        assert!(!app.ui.view(&cx, ids!(chat_root)).visible());
        assert!(app.ui.text_input(&cx, ids!(login_password)).is_password());

        app.ui
            .text_input(&cx, ids!(token_input))
            .set_text(&mut cx, "  \"synthetic.owner.token\" ");
        click(&mut app, &mut cx, ids!(token_submit));
        assert!(commands.try_recv().is_err());
        assert_eq!(
            app.ui.label(&cx, ids!(login_status)).text(),
            AuthError::OwnerAcknowledgement.to_string()
        );

        app.login.flow.set_acknowledged(true);
        click(&mut app, &mut cx, ids!(token_submit));
        let Ok(LoginCommand::Run(AuthRequest::Validate(secret))) = commands.try_recv() else {
            panic!("expected the token to be validated");
        };
        assert_eq!(secret.expose(), "synthetic.owner.token");
        assert_eq!(app.ui.text_input(&cx, ids!(token_input)).text(), "");
        assert_eq!(app.login.flow.phase(), &Phase::Validating);

        app.login
            .incoming
            .sender()
            .send(LoginEvent::Validated(Ok(ConnectedAccount {
                account: Account {
                    name: "Мира".into(),
                    saved: Some(true),
                },
                #[cfg(feature = "discord-login")]
                session: None,
            })))
            .unwrap();
        app.handle_event(&mut cx, &Event::Signal);
        assert!(!app.ui.view(&cx, ids!(login_screen)).visible());
        assert!(app.ui.view(&cx, ids!(chat_root)).visible());
        assert_eq!(app.ui.label(&cx, ids!(account_badge)).text(), "Мира");
        assert!(app.ui.widget(&cx, ids!(logout)).visible());

        click(&mut app, &mut cx, ids!(logout));
        assert!(matches!(commands.try_recv(), Ok(LoginCommand::Logout)));
        assert!(app.ui.view(&cx, ids!(login_screen)).visible());
        assert!(!app.login.flow.acknowledged());
        assert!(matches!(commands.try_recv(), Ok(LoginCommand::Prepare)));
    }

    #[test]
    fn a_late_sign_in_answer_does_not_reach_the_next_persona() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (sender, _old) = mpsc::sync_channel(8);
        app.login.outgoing = Some(sender);
        let late = app.login.incoming.sender();
        app.stop_login(&mut cx);
        let (sender, _new) = mpsc::sync_channel(8);
        app.login.outgoing = Some(sender);
        app.show_login(&mut cx, true);
        // Another sign-in waits for exactly this kind of answer.
        app.login.flow.set_acknowledged(true);
        app.login.flow.submit_token("synthetic.owner.token", std::time::Instant::now()).unwrap();
        let _ = late.send(LoginEvent::Validated(Ok(ConnectedAccount {
            account: Account { name: "Чужой".into(), saved: Some(true) },
            #[cfg(feature = "discord-login")]
            session: None,
        })));
        app.handle_event(&mut cx, &Event::Signal);
        assert!(app.login.account.is_none());
        assert!(app.ui.view(&cx, ids!(login_screen)).visible());
    }

    #[test]
    fn sms_only_mfa_automatically_requests_sms_code() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (sender, commands) = mpsc::sync_channel(8);
        app.login.outgoing = Some(sender);
        app.show_login(&mut cx, true);
        app.login.flow.set_acknowledged(true);

        app.ui
            .text_input(&cx, ids!(login_name))
            .set_text(&mut cx, "owner@example.test");
        app.ui
            .text_input(&cx, ids!(login_password))
            .set_text(&mut cx, "pw");
        click(&mut app, &mut cx, ids!(login_submit));
        assert!(matches!(
            commands.try_recv(),
            Ok(LoginCommand::Run(AuthRequest::Login { .. }))
        ));

        app.login
            .incoming
            .sender()
            .send(LoginEvent::Reply(Ok(
                napas_discord::auth::LoginReply::Mfa {
                    ticket: zeroize::Zeroizing::new("sms.ticket".into()),
                    instance: None,
                    options: napas_discord::auth::MfaOptions {
                        totp: false,
                        sms: true,
                        backup: false,
                    },
                },
            )))
            .unwrap();
        app.handle_event(&mut cx, &Event::Signal);

        let Ok(LoginCommand::Run(AuthRequest::SendSms { ticket })) = commands.try_recv() else {
            panic!("expected automatic SMS request when SMS is the only MFA option");
        };
        assert_eq!(&*ticket, "sms.ticket");
    }
}
