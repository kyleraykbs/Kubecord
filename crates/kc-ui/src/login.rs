//! The login page (also used to add another account): a token, or an email
//! (or phone number) and password, followed by a two-factor code when the
//! account has one.
//!
//! The steps are a small state machine (kc-app's [`advance`]) from Discord's answers
//! ([`kc_http::auth::AuthResponse`]) to the next screen and what to say on
//! it, kept free of widgets so every branch is tested. Either way in, only
//! the token is kept: it goes through the same [`Command::Login`] check and
//! is saved exactly as a pasted one. The password and codes are wiped once
//! sent ([`Password`]) and their fields cleared as soon as they are read.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gtk::prelude::*;
use kc_core::Token;
use kc_http::auth::{AuthClient, AuthResponse, MfaChallenge, Password, Rejection};
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_app::login::*;

use crate::session::Command;
use crate::shell::AppState;
use crate::video_setup::spawn_local;

// -- the page ---------------------------------------------------------------

/// The login page's widgets and the sign-in in progress.
pub(crate) struct LoginPage {
    pub page: adw::ToolbarView,
    pub mode: adw::ToggleGroup,
    pub forms: gtk::Stack,
    pub note: gtk::Label,
    pub login_row: adw::EntryRow,
    pub login_error: gtk::Label,
    pub password_row: adw::PasswordEntryRow,
    pub password_error: gtk::Label,
    pub code_hint: gtk::Label,
    pub code_row: adw::EntryRow,
    pub code_error: gtk::Label,
    pub sms_button: gtk::Button,
    pub back_button: gtk::Button,
    pub token_row: adw::PasswordEntryRow,
    pub label_list: gtk::ListBox,
    pub label_row: adw::EntryRow,
    pub submit: gtk::Button,
    pub submit_label: gtk::Label,
    pub spinner: adw::Spinner,
    pub cancel: gtk::Button,
    pub error: gtk::Label,
    pub step: RefCell<Step>,
    /// The logged-out client of the login page now shown: made when the
    /// page opens and kept for every attempt on it (its fingerprint and
    /// cookies too), as the web client's one page load is.
    pub client: RefCell<Option<AuthClient>>,
    pub busy: Cell<bool>,
    /// Bumped whenever the page is reset (Cancel, a new attempt), so a
    /// request still in flight from a cancelled attempt is dropped instead of
    /// signing the user in after they backed out.
    pub generation: Cell<u64>,
}

fn field_error() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("error");
    label.add_css_class("caption");
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_margin_start(6);
    label.set_visible(false);
    label
}

fn boxed(rows: &[&gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for row in rows {
        list.append(*row);
    }
    list
}

impl LoginPage {
    pub(crate) fn new() -> Self {
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(440);
        clamp.set_valign(gtk::Align::Center);
        let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
        form.set_margin_start(24);
        form.set_margin_end(24);
        form.set_margin_top(24);
        form.set_margin_bottom(24);

        let title = gtk::Label::new(Some("Kubecord"));
        title.add_css_class("title-1");
        let subtitle = gtk::Label::new(Some("Sign in to Discord"));
        subtitle.add_css_class("dim-label");

        let mode = adw::ToggleGroup::new();
        mode.set_homogeneous(true);
        mode.set_can_shrink(false);
        mode.set_margin_top(6);
        mode.add(
            adw::Toggle::builder()
                .name("password")
                .label("Email & Password")
                .build(),
        );
        mode.add(adw::Toggle::builder().name("token").label("Token").build());
        mode.set_active_name(Some("password"));

        // Email and password.
        let login_row = adw::EntryRow::new();
        login_row.set_title("Email or Phone Number");
        login_row.set_input_purpose(gtk::InputPurpose::Email);
        let login_error = field_error();
        let password_row = adw::PasswordEntryRow::new();
        password_row.set_title("Password");
        let password_error = field_error();
        let password_form = gtk::Box::new(gtk::Orientation::Vertical, 6);
        password_form.append(&boxed(&[login_row.upcast_ref()]));
        password_form.append(&login_error);
        password_form.append(&boxed(&[password_row.upcast_ref()]));
        password_form.append(&password_error);

        // Two-factor code.
        let code_title = gtk::Label::new(Some("Two-Factor Authentication"));
        code_title.add_css_class("title-4");
        code_title.set_xalign(0.0);
        let code_hint = gtk::Label::new(None);
        code_hint.set_wrap(true);
        code_hint.set_xalign(0.0);
        code_hint.add_css_class("dim-label");
        let code_row = adw::EntryRow::new();
        code_row.set_title("Code");
        code_row.set_input_purpose(gtk::InputPurpose::FreeForm);
        let code_error = field_error();
        let sms_button = gtk::Button::with_label("Text Me a Code Instead");
        sms_button.add_css_class("flat");
        sms_button.set_halign(gtk::Align::Start);
        let back_button = gtk::Button::from_icon_name("go-previous-symbolic");
        back_button.set_tooltip_text(Some("Back"));
        back_button.add_css_class("flat");
        let code_head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        code_head.append(&back_button);
        code_head.append(&code_title);
        let code_form = gtk::Box::new(gtk::Orientation::Vertical, 6);
        code_form.append(&code_head);
        code_form.append(&code_hint);
        code_form.append(&boxed(&[code_row.upcast_ref()]));
        code_form.append(&code_error);
        code_form.append(&sms_button);

        // Token.
        let token_row = adw::PasswordEntryRow::new();
        token_row.set_title("User Token");
        let token_form = gtk::Box::new(gtk::Orientation::Vertical, 6);
        token_form.append(&boxed(&[token_row.upcast_ref()]));

        let forms = gtk::Stack::new();
        forms.set_vhomogeneous(false);
        crate::motion::fade_pages(&forms);
        forms.add_named(&password_form, Some("password"));
        forms.add_named(&code_form, Some("code"));
        forms.add_named(&token_form, Some("token"));

        let label_row = adw::EntryRow::new();
        label_row.set_title("Label (optional)");
        let label_list = boxed(&[label_row.upcast_ref()]);

        let spinner = crate::widgets::loader(16);
        spinner.set_visible(false);
        let submit_label = gtk::Label::new(Some("Log In"));
        let submit_content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        submit_content.set_halign(gtk::Align::Center);
        submit_content.append(&spinner);
        submit_content.append(&submit_label);
        let submit = gtk::Button::new();
        submit.set_child(Some(&submit_content));
        submit.add_css_class("suggested-action");
        submit.add_css_class("pill");
        submit.set_halign(gtk::Align::Center);
        submit.set_margin_top(6);
        submit.set_width_request(160);

        let cancel = gtk::Button::with_label("Cancel");
        cancel.add_css_class("flat");
        cancel.set_halign(gtk::Align::Center);
        cancel.set_visible(false);

        let error = gtk::Label::new(None);
        error.add_css_class("error");
        error.set_wrap(true);
        error.set_justify(gtk::Justification::Center);
        error.set_visible(false);

        let note = gtk::Label::new(None);
        note.add_css_class("dim-label");
        note.add_css_class("caption");
        note.set_wrap(true);
        note.set_justify(gtk::Justification::Center);
        note.set_margin_top(6);

        form.append(&title);
        form.append(&subtitle);
        form.append(&mode);
        form.append(&forms);
        form.append(&label_list);
        form.append(&error);
        form.append(&submit);
        form.append(&cancel);
        form.append(&note);
        clamp.set_child(Some(&form));
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_child(Some(&clamp));

        let page = adw::ToolbarView::new();
        // Painted like the chat when the window is see-through (theme.rs).
        page.add_css_class("kc-login");
        page.add_top_bar(&adw::HeaderBar::new());
        page.set_content(Some(&scroll));

        let login = Self {
            page,
            mode,
            forms,
            note,
            login_row,
            login_error,
            password_row,
            password_error,
            code_hint,
            code_row,
            code_error,
            sms_button,
            back_button,
            token_row,
            label_list,
            label_row,
            submit,
            submit_label,
            spinner,
            cancel,
            error,
            step: RefCell::new(Step::Credentials),
            client: RefCell::new(None),
            busy: Cell::new(false),
            generation: Cell::new(0),
        };
        login.render();
        login
    }

    fn token_mode(&self) -> bool {
        self.mode.active_name().as_deref() == Some("token")
    }

    /// Shows the current mode and step (not the feedback).
    pub(crate) fn render(&self) {
        let step = self.step.borrow().clone();
        let token = self.token_mode();
        let code = matches!(step, Step::Code { .. }) && !token;
        self.mode.set_visible(!code);
        self.label_list.set_visible(!code);
        self.forms.set_visible_child_name(if token {
            "token"
        } else if code {
            "code"
        } else {
            "password"
        });
        self.submit_label
            .set_label(if code { "Continue" } else { "Log In" });
        if let Step::Code { challenge, sms } = &step {
            self.code_hint
                .set_label(&code_prompt(challenge, sms.is_some()).0);
            self.sms_button.set_visible(challenge.sms);
            self.sms_button.set_label(if sms.is_some() {
                "Text Me Another Code"
            } else {
                "Text Me a Code Instead"
            });
        }
        self.note.set_label(if token {
            "Paste a Discord user token. It is saved on this computer so the account stays \
             signed in."
        } else {
            "Discord may ask for a captcha, or email you to confirm a login from a new place, \
             when you sign in from a third-party client like this one. Your password is sent \
             only to Discord and is never saved: Kubecord keeps the resulting token, as when \
             you paste one."
        });
    }

    /// Shows messages beside the fields (and clears the others).
    pub(crate) fn show_feedback(&self, feedback: &Feedback) {
        let set = |label: &gtk::Label, row: Option<&gtk::Widget>, text: &Option<String>| {
            label.set_label(text.as_deref().unwrap_or(""));
            label.set_visible(text.is_some());
            if let Some(row) = row {
                if text.is_some() {
                    row.add_css_class("error");
                } else {
                    row.remove_css_class("error");
                }
            }
        };
        set(
            &self.login_error,
            Some(self.login_row.upcast_ref()),
            &feedback.login,
        );
        set(
            &self.password_error,
            Some(self.password_row.upcast_ref()),
            &feedback.password,
        );
        set(
            &self.code_error,
            Some(self.code_row.upcast_ref()),
            &feedback.code,
        );
        set(&self.error, None, &feedback.general);
    }

    /// Greys the form out while a request is out.
    pub(crate) fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        self.submit.set_sensitive(!busy);
        self.spinner.set_visible(busy);
        self.forms.set_sensitive(!busy);
        self.mode.set_sensitive(!busy);
        self.label_list.set_sensitive(!busy);
    }

    /// Back to an empty first step: after signing in, or on Cancel.
    pub(crate) fn reset(&self) {
        // Any request in flight from the attempt being reset is now stale.
        self.generation.set(self.generation.get().wrapping_add(1));
        *self.step.borrow_mut() = Step::Credentials;
        self.client.replace(None);
        for row in [
            self.login_row.upcast_ref::<gtk::Editable>(),
            self.password_row.upcast_ref(),
            self.code_row.upcast_ref(),
            self.token_row.upcast_ref(),
            self.label_row.upcast_ref(),
        ] {
            row.set_text("");
        }
        self.set_busy(false);
        self.show_feedback(&Feedback::default());
        self.render();
    }

    fn label(&self) -> Option<String> {
        let text = self.label_row.text();
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

// -- behaviour ----------------------------------------------------------------

impl AppState {
    pub(crate) fn connect_login(self: &Rc<Self>) {
        let login = &self.login;
        let app = self.clone();
        login.submit.connect_clicked(move |_| app.submit_login());
        for row in [
            login.login_row.upcast_ref::<adw::EntryRow>(),
            login.password_row.upcast_ref(),
            login.code_row.upcast_ref(),
            login.token_row.upcast_ref(),
            login.label_row.upcast_ref(),
        ] {
            let app = self.clone();
            row.connect_entry_activated(move |_| app.submit_login());
        }
        let app = self.clone();
        login.mode.connect_active_name_notify(move |_| {
            app.login.show_feedback(&Feedback::default());
            app.login.render();
            app.focus_login();
            if !app.login.token_mode() && app.stack.visible_child_name().as_deref() == Some("login") {
                app.open_login_page();
            }
        });
        let app = self.clone();
        login.back_button.connect_clicked(move |_| {
            *app.login.step.borrow_mut() = Step::Credentials;
            app.login.code_row.set_text("");
            app.login.show_feedback(&Feedback::default());
            app.login.render();
            app.focus_login();
        });
        let app = self.clone();
        login
            .sms_button
            .connect_clicked(move |_| app.send_login_sms());
        let app = self.clone();
        login.cancel.connect_clicked(move |_| {
            app.login.reset();
            app.stack.set_visible_child_name("chat");
        });
    }

    fn focus_login(&self) {
        let login = &self.login;
        if login.token_mode() {
            login.token_row.grab_focus();
        } else if matches!(*login.step.borrow(), Step::Code { .. }) {
            login.code_row.grab_focus();
        } else if login.login_row.text().is_empty() {
            login.login_row.grab_focus();
        } else {
            login.password_row.grab_focus();
        }
    }

    /// Opens the login page; `token` picks the token form (to replace a
    /// token Discord stopped taking), otherwise the last form used.
    pub(crate) fn show_login_with(self: &Rc<Self>, token: bool) {
        if !self.login.busy.get() {
            self.login.show_feedback(&Feedback::default());
        }
        if token {
            self.login.mode.set_active_name(Some("token"));
        }
        self.login.render();
        self.stack.set_visible_child_name("login");
        // Going back is only possible when an account is already signed in.
        let has_accounts = !self.model.borrow().accounts.is_empty();
        self.login.cancel.set_visible(has_accounts);
        self.focus_login();
        if !self.login.token_mode() {
            self.open_login_page();
        }
    }

    /// The password form is shown: the login page "loads", once per showing
    /// (see [`AuthClient::open_login_page`]), with the client every attempt
    /// on it then uses.
    fn open_login_page(self: &Rc<Self>) {
        if self.login.client.borrow().is_some() {
            return;
        }
        let client = auth_client();
        self.login.client.replace(Some(client.clone()));
        spawn_local(self, async move { client.open_login_page().await }, |_, ()| {});
    }

    /// The login page's client, made now if the page did not open one.
    fn login_client(self: &Rc<Self>) -> AuthClient {
        if let Some(client) = self.login.client.borrow().clone() {
            return client;
        }
        let client = auth_client();
        self.login.client.replace(Some(client.clone()));
        client
    }

    pub(crate) fn show_login(self: &Rc<Self>) {
        self.show_login_with(false);
    }

    pub(crate) fn submit_login(self: &Rc<Self>) {
        let login = &self.login;
        if login.busy.get() {
            return;
        }
        if login.token_mode() {
            let token = login.token_row.text();
            let token = token.trim();
            if token.is_empty() {
                login.show_feedback(&general("Enter a token."));
                return;
            }
            login.show_feedback(&Feedback::default());
            login.set_busy(true);
            let _ = self.cmd_tx.try_send(Command::Login {
                token: Token::new(token),
                label: login.label(),
            });
            return;
        }
        let step = login.step.borrow().clone();
        match step {
            Step::Credentials => {
                let name = login.login_row.text().trim().to_owned();
                let password = Password::new(login.password_row.text().as_str());
                if let Some(feedback) = check_credentials(&name, password.is_empty()) {
                    login.show_feedback(&feedback);
                    return;
                }
                // The field is emptied once read; a failed attempt asks again.
                login.password_row.set_text("");
                let password = Arc::new(password);
                let client = self.login_client();
                login.show_feedback(&Feedback::default());
                login.set_busy(true);
                let generation = login.generation.get();
                tracing::info!("signing in with a password");
                self.with_captcha(
                    "Discord wants a captcha before it signs you in.",
                    move |captcha| {
                        let (client, name, password) =
                            (client.clone(), name.clone(), password.clone());
                        async move { client.login(&name, &password, captcha.as_ref()).await }
                    },
                    move |app, result| app.login_answered_if_current(generation, result),
                );
            }
            Step::Code { challenge, sms } => {
                let text = login.code_row.text();
                let (method, code) = match code_method(&challenge, sms.is_some(), &text) {
                    Ok(found) => found,
                    Err(problem) => {
                        login.show_feedback(&Feedback {
                            code: Some(problem),
                            ..Feedback::default()
                        });
                        return;
                    }
                };
                login.code_row.set_text("");
                let Some(client) = login.client.borrow().clone() else {
                    return;
                };
                let code = Arc::new(code);
                let challenge = Arc::new(challenge);
                login.show_feedback(&Feedback::default());
                login.set_busy(true);
                let generation = login.generation.get();
                tracing::info!(?method, "sending a two-factor code");
                self.with_captcha(
                    "Discord wants a captcha before it signs you in.",
                    move |captcha| {
                        let (client, code, challenge) =
                            (client.clone(), code.clone(), challenge.clone());
                        async move {
                            client
                                .submit_code(method, &code, &challenge, captcha.as_ref())
                                .await
                        }
                    },
                    move |app, result| app.login_answered_if_current(generation, result),
                );
            }
        }
    }

    fn send_login_sms(self: &Rc<Self>) {
        let login = &self.login;
        let Step::Code { challenge, .. } = login.step.borrow().clone() else {
            return;
        };
        let Some(client) = login.client.borrow().clone() else {
            return;
        };
        login.show_feedback(&Feedback::default());
        login.set_busy(true);
        let generation = login.generation.get();
        let ticket = challenge.ticket.clone();
        self.with_captcha(
            "Discord wants a captcha before it texts you a code.",
            move |captcha| {
                let (client, ticket) = (client.clone(), ticket.clone());
                async move { client.send_sms(&ticket, captcha.as_ref()).await }
            },
            move |app, result| {
                // The user cancelled or started over while this was in flight.
                if app.login.generation.get() != generation {
                    return;
                }
                app.login.set_busy(false);
                match result {
                    Ok(Ok(phone)) => {
                        *app.login.step.borrow_mut() = Step::Code {
                            challenge,
                            sms: Some(phone.unwrap_or_default()),
                        };
                        app.login.render();
                        app.focus_login();
                    }
                    Ok(Err(rejection)) => {
                        app.login_answered(Ok(AuthResponse::Rejected(rejection)));
                    }
                    Err(error) => app.login_answered(Err(error)),
                }
            },
        );
    }

    /// Calls [`Self::login_answered`] only if the attempt that produced
    /// `result` has not been cancelled or superseded (its generation still
    /// matches). A stale result is dropped so a cancelled attempt cannot sign
    /// the user in.
    fn login_answered_if_current(
        self: &Rc<Self>,
        generation: u64,
        result: kc_http::Result<AuthResponse>,
    ) {
        if self.login.generation.get() == generation {
            self.login_answered(result);
        }
    }

    /// Discord answered the password or a code (after any captcha).
    pub(crate) fn login_answered(self: &Rc<Self>, result: kc_http::Result<AuthResponse>) {
        let step = self.login.step.borrow().clone();
        let next = advance(&step, result.map_err(|error| Failure::of(&error)));
        match next {
            Next::SignedIn(token) => {
                tracing::info!("password sign-in gave a token");
                // Checked and saved as a pasted token is; the page stays
                // busy until that answers (LoginSuccess / LoginFailed).
                *self.login.step.borrow_mut() = Step::Credentials;
                self.login.client.replace(None);
                let _ = self.cmd_tx.try_send(Command::Login {
                    token,
                    label: self.login.label(),
                });
            }
            Next::Show(next_step, feedback) => {
                tracing::info!(
                    step = if matches!(next_step, Step::Code { .. }) {
                        "code"
                    } else {
                        "password"
                    },
                    "sign-in continues"
                );
                *self.login.step.borrow_mut() = next_step;
                self.login.set_busy(false);
                self.login.render();
                self.login.show_feedback(&feedback);
                self.focus_login();
            }
        }
    }

    /// The token (pasted or from the password sign-in) was refused.
    pub(crate) fn login_failed(&self, message: &str) {
        self.login.set_busy(false);
        self.login.render();
        self.login.show_feedback(&general(message));
    }
}

/// The client for a new sign-in. Demo runs (`KUBECORD_DEMO`) get one that
/// points at an address nothing listens on, so nothing reaches Discord.
fn auth_client() -> AuthClient {
    if std::env::var_os("KUBECORD_DEMO").is_some() {
        AuthClient::with_base("https://127.0.0.1:9/api/v9")
    } else {
        AuthClient::new()
    }
}

impl AppState {
    /// `KUBECORD_DEMO=login-<what>`: the login page in one of its states,
    /// offline. `password` / `token` / `add` (with Cancel, as when adding
    /// an account) / `busy` / `errors` (invalid login) / `location` (new
    /// login location) / `code` / `code-sms` / `code-wrong` / `expired`
    /// (ticket expired, back at the password) / `submit` (a real submit
    /// against nowhere: the request fails).
    pub(crate) fn show_login_demo(self: &Rc<Self>, what: &str) {
        let login = &self.login;
        login.reset();
        login
            .mode
            .set_active_name(Some(if what == "token" { "token" } else { "password" }));
        self.show_login();
        let code = || Step::Code {
            challenge: MfaChallenge {
                ticket: "demo".into(),
                totp: true,
                sms: true,
                backup: true,
                webauthn: false,
                login_instance_id: None,
            },
            sms: None,
        };
        let answer = |step: Step, response: Result<AuthResponse, Failure>| {
            *login.step.borrow_mut() = step.clone();
            if let Next::Show(step, feedback) = advance(&step, response) {
                *login.step.borrow_mut() = step;
                login.render();
                login.show_feedback(&feedback);
            }
        };
        login.login_row.set_text("someone@example.com");
        match what {
            "add" => login.cancel.set_visible(true),
            "busy" => {
                login.password_row.set_text("password");
                login.set_busy(true);
            }
            "errors" => answer(
                Step::Credentials,
                Ok(AuthResponse::Rejected(Rejection::Fields {
                    login: Some("Login or password is invalid.".into()),
                    password: Some("Login or password is invalid.".into()),
                    code: None,
                })),
            ),
            "location" => answer(
                Step::Credentials,
                Ok(AuthResponse::Rejected(Rejection::NewLocation)),
            ),
            "code" => answer(
                Step::Credentials,
                Ok(AuthResponse::Mfa(match code() {
                    Step::Code { challenge, .. } => challenge,
                    Step::Credentials => unreachable!(),
                })),
            ),
            "code-sms" => {
                if let Step::Code { challenge, .. } = code() {
                    *login.step.borrow_mut() = Step::Code {
                        challenge,
                        sms: Some("+*******1234".into()),
                    };
                }
                login.render();
            }
            "code-wrong" => answer(code(), Ok(AuthResponse::Rejected(Rejection::InvalidCode))),
            "expired" => answer(code(), Ok(AuthResponse::Rejected(Rejection::TicketExpired))),
            "submit" => {
                login.password_row.set_text("not a real password");
                self.submit_login();
            }
            _ => {}
        }
        if what == "token" {
            login.token_row.set_text("not-a-real-token");
        }
        self.focus_login();
    }
}
