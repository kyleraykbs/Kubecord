//! Signing in with an email (or phone number) and password, then a
//! two-factor code when the account has one: the steps, free of any
//! interface, for every platform's login page.
//!
//! A small state machine ([`advance`]) goes from Discord's answers
//! ([`kc_http::auth::AuthResponse`]) to the next screen and what to say on
//! it. Either way in, only the token is kept.

use kc_core::Token;
use kc_http::auth::{AuthResponse, MfaChallenge, MfaMethod, Password, Rejection};

// -- the state machine -------------------------------------------------------

/// Where the email-and-password sign-in is.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Asking for the email (or phone number) and password.
    Credentials,
    /// Asking for a two-factor code. `sms` is the masked phone number once a
    /// code was texted: codes then go to the SMS check.
    Code {
        challenge: MfaChallenge,
        sms: Option<String>,
    },
}

/// What to show beside each field, and under the form.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feedback {
    pub login: Option<String>,
    pub password: Option<String>,
    pub code: Option<String>,
    pub general: Option<String>,
}

/// After an answer from Discord: signed in, or the step to show.
#[derive(Debug, PartialEq)]
pub enum Next {
    SignedIn(Token),
    Show(Step, Feedback),
}

/// A request that got no usable answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// Discord wanted a captcha and it was not solved here.
    Captcha,
    /// The request itself failed (no connection, ...).
    Network(String),
}

impl Failure {
    pub fn of(error: &kc_http::Error) -> Self {
        match error {
            kc_http::Error::Captcha { .. } => Self::Captcha,
            // wreq's message names the URL, never the body.
            other => Self::Network(other.to_string()),
        }
    }
}

pub fn general(text: impl Into<String>) -> Feedback {
    Feedback {
        general: Some(text.into()),
        ..Feedback::default()
    }
}

pub const CAPTCHA_UNSOLVED: &str = "Discord wants a captcha solved before it signs you in. \
     Turn on “Solve Captchas in Kubecord” (Settings → Advanced) and try again, or log in with a \
     token instead.";

/// The next step after `step` got `result`.
pub fn advance(step: &Step, result: Result<AuthResponse, Failure>) -> Next {
    let stay = |feedback: Feedback| Next::Show(step.clone(), feedback);
    let response = match result {
        Ok(response) => response,
        Err(Failure::Captcha) => return stay(general(CAPTCHA_UNSOLVED)),
        Err(Failure::Network(error)) => {
            return stay(general(format!("Could not reach Discord: {error}")));
        }
    };
    match response {
        AuthResponse::Token(token) => Next::SignedIn(token),
        AuthResponse::Mfa(challenge) => {
            if !(challenge.totp || challenge.backup || challenge.sms) {
                return Next::Show(
                    Step::Credentials,
                    general(
                        "This account signs in with a security key, which Kubecord cannot use. \
                         Log in with a token instead.",
                    ),
                );
            }
            Next::Show(
                Step::Code {
                    challenge,
                    sms: None,
                },
                Feedback::default(),
            )
        }
        // Captchas are answered before this; one that gets here was not.
        AuthResponse::Captcha { .. } => stay(general(CAPTCHA_UNSOLVED)),
        AuthResponse::Rejected(rejection) => match rejection {
            Rejection::Fields {
                login,
                password,
                code,
            } => match step {
                Step::Credentials => stay(Feedback {
                    login,
                    password,
                    general: code,
                    ..Feedback::default()
                }),
                Step::Code { .. } => stay(Feedback {
                    code: code.or(password).or(login),
                    ..Feedback::default()
                }),
            },
            Rejection::NewLocation => Next::Show(
                Step::Credentials,
                Feedback {
                    login: Some(
                        "Discord saw a login from a new location and emailed you. Approve it \
                         from that email, then log in again."
                            .into(),
                    ),
                    ..Feedback::default()
                },
            ),
            Rejection::Disabled(text) => Next::Show(Step::Credentials, general(text)),
            Rejection::RateLimited { retry_after } => stay(general(format!(
                "Too many attempts. Wait {} and try again.",
                wait_text(retry_after)
            ))),
            Rejection::TicketExpired => Next::Show(
                Step::Credentials,
                general(
                    "The two-factor step took too long and Discord's sign-in ticket expired. \
                     Enter your password again.",
                ),
            ),
            Rejection::InvalidCode => stay(Feedback {
                code: Some("That code is not valid. Check it and try again.".into()),
                ..Feedback::default()
            }),
            Rejection::Other(text) => stay(general(text)),
        },
    }
}

fn wait_text(seconds: f64) -> String {
    let seconds = seconds.ceil().max(1.0) as u64;
    match seconds {
        1 => "a second".to_owned(),
        2..=90 => format!("{seconds} seconds"),
        _ => format!("{} minutes", seconds.div_ceil(60)),
    }
}

/// Checks the email and password before anything is sent.
pub fn check_credentials(login: &str, password_empty: bool) -> Option<Feedback> {
    let feedback = Feedback {
        login: login
            .trim()
            .is_empty()
            .then(|| "Enter your email or phone number.".to_owned()),
        password: password_empty.then(|| "Enter your password.".to_owned()),
        ..Feedback::default()
    };
    (feedback != Feedback::default()).then_some(feedback)
}

/// Which check a typed code goes to, and the code as Discord wants it:
/// 6 digits for the app (or a text message, once one was sent), or an
/// 8-character backup code (dashes and spaces dropped), as the web client's
/// single code field accepts either.
pub fn code_method(
    challenge: &MfaChallenge,
    sms_sent: bool,
    text: &str,
) -> Result<(MfaMethod, Password), String> {
    let code: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    let digits = code.len() == 6 && code.chars().all(|c| c.is_ascii_digit());
    if sms_sent && digits {
        return Ok((MfaMethod::Sms, Password::new(code)));
    }
    if challenge.totp && digits {
        return Ok((MfaMethod::Totp, Password::new(code)));
    }
    if challenge.backup && code.len() == 8 && code.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok((MfaMethod::Backup, Password::new(code.to_ascii_lowercase())));
    }
    Err(code_prompt(challenge, sms_sent).1.to_owned())
}

/// The code step's explanation, and what to ask for when a code does not
/// fit.
pub fn code_prompt(challenge: &MfaChallenge, sms_sent: bool) -> (String, &'static str) {
    if sms_sent {
        return (
            "Enter the 6-digit code Discord texted you.".to_owned(),
            "Enter the 6-digit code from the text message.",
        );
    }
    match (challenge.totp, challenge.backup) {
        (true, true) => (
            "Enter the 6-digit code from your authenticator app, or one of your 8-character \
             backup codes."
                .to_owned(),
            "Enter a 6-digit code or an 8-character backup code.",
        ),
        (true, false) => (
            "Enter the 6-digit code from your authenticator app.".to_owned(),
            "Enter the 6-digit code from your authenticator app.",
        ),
        (false, true) => (
            "Enter one of your 8-character backup codes.".to_owned(),
            "Enter an 8-character backup code.",
        ),
        (false, false) => (
            "Send a code by text message to continue.".to_owned(),
            "Send a code by text message first.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn challenge(totp: bool, sms: bool, backup: bool) -> MfaChallenge {
        MfaChallenge {
            ticket: "ticket".into(),
            totp,
            sms,
            backup,
            webauthn: false,
            login_instance_id: Some("instance".into()),
        }
    }

    fn code_step() -> Step {
        Step::Code {
            challenge: challenge(true, true, true),
            sms: None,
        }
    }

    fn rejected(rejection: Rejection) -> Result<AuthResponse, Failure> {
        Ok(AuthResponse::Rejected(rejection))
    }

    #[test]
    fn a_token_signs_in_from_either_step() {
        for step in [Step::Credentials, code_step()] {
            assert_eq!(
                advance(&step, Ok(AuthResponse::Token(Token::new("t")))),
                Next::SignedIn(Token::new("t"))
            );
        }
    }

    #[test]
    fn two_factor_moves_to_the_code_step() {
        let next = advance(
            &Step::Credentials,
            Ok(AuthResponse::Mfa(challenge(true, false, true))),
        );
        assert_eq!(
            next,
            Next::Show(
                Step::Code {
                    challenge: challenge(true, false, true),
                    sms: None
                },
                Feedback::default()
            )
        );
        // Only a security key: nothing kubecord can do.
        let mut key_only = challenge(false, false, false);
        key_only.webauthn = true;
        let Next::Show(Step::Credentials, feedback) =
            advance(&Step::Credentials, Ok(AuthResponse::Mfa(key_only)))
        else {
            panic!()
        };
        assert!(feedback.general.unwrap().contains("security key"));
    }

    #[test]
    fn field_errors_land_on_their_fields() {
        let next = advance(
            &Step::Credentials,
            rejected(Rejection::Fields {
                login: Some("Login or password is invalid.".into()),
                password: Some("Login or password is invalid.".into()),
                code: None,
            }),
        );
        assert_eq!(
            next,
            Next::Show(
                Step::Credentials,
                Feedback {
                    login: Some("Login or password is invalid.".into()),
                    password: Some("Login or password is invalid.".into()),
                    ..Feedback::default()
                }
            )
        );
        let Next::Show(step, feedback) = advance(
            &code_step(),
            rejected(Rejection::Fields {
                login: None,
                password: None,
                code: Some("Must be 8 or fewer in length.".into()),
            }),
        ) else {
            panic!()
        };
        assert_eq!(step, code_step());
        assert_eq!(
            feedback.code.as_deref(),
            Some("Must be 8 or fewer in length.")
        );
    }

    #[test]
    fn a_new_location_points_at_the_email() {
        let Next::Show(Step::Credentials, feedback) =
            advance(&Step::Credentials, rejected(Rejection::NewLocation))
        else {
            panic!()
        };
        assert!(feedback.login.unwrap().contains("emailed you"));
        assert_eq!(feedback.general, None);
    }

    #[test]
    fn disabled_and_rate_limited() {
        assert_eq!(
            advance(
                &Step::Credentials,
                rejected(Rejection::Disabled(
                    "This account has been disabled.".into()
                ))
            ),
            Next::Show(
                Step::Credentials,
                general("This account has been disabled.")
            )
        );
        assert_eq!(
            advance(
                &code_step(),
                rejected(Rejection::RateLimited { retry_after: 12.2 })
            ),
            Next::Show(
                code_step(),
                general("Too many attempts. Wait 13 seconds and try again.")
            )
        );
        assert_eq!(wait_text(600.0), "10 minutes");
        assert_eq!(wait_text(0.2), "a second");
    }

    #[test]
    fn an_expired_ticket_goes_back_to_the_password() {
        let Next::Show(Step::Credentials, feedback) =
            advance(&code_step(), rejected(Rejection::TicketExpired))
        else {
            panic!()
        };
        assert!(feedback.general.unwrap().contains("expired"));
    }

    #[test]
    fn a_wrong_code_stays_on_the_code_step() {
        let Next::Show(step, feedback) = advance(&code_step(), rejected(Rejection::InvalidCode))
        else {
            panic!()
        };
        assert_eq!(step, code_step());
        assert!(feedback.code.is_some());
    }

    #[test]
    fn failures_keep_the_step() {
        assert_eq!(
            advance(&code_step(), Err(Failure::Captcha)),
            Next::Show(code_step(), general(CAPTCHA_UNSOLVED))
        );
        let Next::Show(Step::Credentials, feedback) = advance(
            &Step::Credentials,
            Err(Failure::Network("connection refused".into())),
        ) else {
            panic!()
        };
        assert!(feedback.general.unwrap().contains("connection refused"));
        assert_eq!(
            Failure::of(&kc_http::Error::Captcha {
                service: "hcaptcha".into(),
                sitekey: "k".into(),
                rqdata: None,
                rqtoken: None
            }),
            Failure::Captcha
        );
    }

    #[test]
    fn credentials_are_checked_first() {
        assert_eq!(check_credentials("me@example.com", false), None);
        let feedback = check_credentials("  ", true).unwrap();
        assert!(feedback.login.is_some() && feedback.password.is_some());
    }

    #[test]
    fn codes_pick_their_check() {
        let both = challenge(true, true, true);
        let (method, _) = code_method(&both, false, "123 456").unwrap();
        assert_eq!(method, MfaMethod::Totp);
        let (method, code) = code_method(&both, false, "ABCD-EFGH").unwrap();
        assert_eq!(method, MfaMethod::Backup);
        assert!(!format!("{code:?}").contains("abcdefgh"));
        let (method, _) = code_method(&both, true, "123456").unwrap();
        assert_eq!(method, MfaMethod::Sms);
        assert!(code_method(&both, false, "12345").is_err());
        assert!(code_method(&challenge(false, false, true), false, "123456").is_err());
        assert!(code_method(&challenge(true, false, false), false, "abcdefgh").is_err());
    }
}
