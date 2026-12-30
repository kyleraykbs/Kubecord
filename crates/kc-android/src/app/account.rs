//! The account as Discord has it, and where it is logged in, as the desktop's
//! account page and its `devices.rs`: `GET /auth/sessions` when the list
//! opens, `POST /auth/sessions/logout` to log devices out.

use kc_app::account_watch::auth_session_hash;
use kc_http::AuthSession;
use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Ask {
    /// The logged-in devices, the last used first; `here` is this login.
    Devices,
    LogOutDevices { devices: Vec<String> },
}

/// An operating system as people call it.
fn os_name(os: &str) -> String {
    match os.to_ascii_lowercase().as_str() {
        "windows" => "Windows".to_owned(),
        "osx" | "mac os x" | "macos" => "macOS".to_owned(),
        "linux" => "Linux".to_owned(),
        "android" => "Android".to_owned(),
        "ios" => "iOS".to_owned(),
        "playstation" => "PlayStation".to_owned(),
        "xbox" => "Xbox".to_owned(),
        _ => os.to_owned(),
    }
}

fn title(session: &AuthSession) -> String {
    let info = &session.client_info;
    let os = info.os.as_deref().filter(|os| !os.is_empty()).map(os_name);
    let platform = info.platform.clone().filter(|platform| !platform.is_empty());
    let parts: Vec<String> = [os, platform].into_iter().flatten().collect();
    if parts.is_empty() { "Unknown Device".to_owned() } else { parts.join(" · ") }
}

fn drawn(mut sessions: Vec<AuthSession>, here: Option<&str>) -> Value {
    sessions.sort_by(|a, b| b.approx_last_used_time.cmp(&a.approx_last_used_time));
    let row = |session: &AuthSession| {
        json!({
            "id": session.id_hash,
            "title": title(session),
            "where": session.client_info.location.as_deref().filter(|place| !place.is_empty()),
            "used": session.approx_last_used_time.as_deref().and_then(kc_state::time::iso_to_unix_millis),
            "here": here == Some(session.id_hash.as_str()),
        })
    };
    Value::Array(sessions.iter().map(row).collect())
}

impl Shared {
    /// Null until Discord said who this is.
    pub(super) fn own_account(&self) -> Value {
        self.draw(|session| {
            let Some(me) = session.store.read(|state| state.me.clone()).or_else(|| session.user.clone()) else { return Value::Null };
            json!({"name": me.display_name(), "username": me.username, "email": me.email, "phone": me.phone, "mfa": me.mfa_enabled})
        })
    }

    pub(super) async fn account_answer(self: &Arc<Self>, ask: Ask) -> Result<Value, String> {
        let (account, http) = {
            let inner = self.lock();
            let session = inner.session.as_ref().ok_or("Not connected")?;
            (inner.account.ok_or("Not connected")?, session.http.clone())
        };
        match ask {
            Ask::Devices => {
                let sessions = http.auth_sessions().await.map_err(|error| error.describe())?;
                Ok(drawn(sessions, auth_session_hash(account).as_deref()))
            }
            Ask::LogOutDevices { devices } => {
                self.with_mfa(&http, "log out devices", |mfa| {
                    let (http, devices) = (http.clone(), devices.clone());
                    async move { http.logout_auth_sessions(&devices, mfa.as_deref()).await }
                })
                .await?;
                Ok(Value::Bool(true))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::people_tests::Phone;
    use super::*;

    #[test]
    fn devices_are_listed_and_logged_out() {
        let phone = Phone::new(1501, vec![
            ("GET /auth/sessions", json!({"user_sessions": [
                {"id_hash": "a", "approx_last_used_time": "2026-01-01T00:00:00Z", "client_info": {"os": "osx", "platform": "Chrome", "location": "Berlin"}},
                {"id_hash": "b", "approx_last_used_time": "2026-02-01T00:00:00Z", "client_info": {}}]})),
            ("POST /auth/sessions/logout", json!({})),
        ]);
        phone.ask(json!({"do": "later", "ticket": 1, "ask": {"do": "devices"}}));
        let devices = phone.told("answer")["value"].clone();
        assert_eq!((&devices[0]["title"], &devices[1]["title"], &devices[1]["where"]), (&json!("Unknown Device"), &json!("macOS · Chrome"), &json!("Berlin")));
        phone.ask(json!({"do": "later", "ticket": 2, "ask": {"do": "logOutDevices", "devices": ["a"]}}));
        Phone::wait("the log out", || phone.asked.lock().unwrap().iter().any(|asked| asked.starts_with("POST /auth/sessions/logout")));
        assert_eq!(phone.ask(json!({"do": "ownAccount"}))["username"], "robin");
    }
}
