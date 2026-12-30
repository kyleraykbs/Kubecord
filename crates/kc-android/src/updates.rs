//! Newer versions of the app: looked for and fetched as on the desktop
//! (`kc_http::updates`). Android installs them, and takes only one signed by
//! who signed the one on the phone.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use kc_http::updates::{self, Update};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

/// What the app is called among a release's files.
const FILE: &str = "Kubecord-Android.apk";
const VERSION: &str = env!("CARGO_PKG_VERSION");

static FOUND: Mutex<Option<Update>> = Mutex::new(None);
static FETCHING: Mutex<Option<AbortHandle>> = Mutex::new(None);

/// Answers with `update`: the version, or none, or why it is not known.
pub fn look(runtime: &Handle, say: impl Fn(Value) + Send + 'static) {
    runtime.spawn(async move {
        let found = updates::check(VERSION, FILE).await;
        say(match found {
            Ok(Some(update)) => {
                let told = json!({"type": "update", "version": update.version, "notes": update.notes, "size": update.size});
                *FOUND.lock().unwrap_or_else(PoisonError::into_inner) = Some(update);
                told
            }
            Ok(None) => json!({"type": "update"}),
            Err(error) => {
                tracing::info!(%error, "could not ask for updates");
                json!({"type": "update", "failed": true})
            }
        });
    });
}

/// Fetches what was found to `path`: `updateHere` tells how much is here (of a
/// hundred), `updateReady` that all of it is, and is what it should be.
pub fn fetch(runtime: &Handle, path: PathBuf, say: impl Fn(Value) + Send + Sync + 'static) {
    stop();
    let Some(update) = FOUND.lock().unwrap_or_else(PoisonError::into_inner).clone() else {
        return say(json!({"type": "updateFailed", "why": "There is nothing to download."}));
    };
    let task = runtime.spawn(async move {
        let shown = AtomicU64::new(u64::MAX);
        let here = |bytes: u64| {
            let percent = bytes * 100 / update.size.max(1);
            if shown.swap(percent, Ordering::Relaxed) != percent {
                say(json!({"type": "updateHere", "percent": percent}));
            }
        };
        match updates::download(&update, &path, here).await {
            Ok(()) => say(json!({"type": "updateReady", "path": path})),
            Err(error) => {
                tracing::warn!(%error, "could not fetch the update");
                say(json!({"type": "updateFailed", "why": format!("The download failed: {error}")}));
            }
        }
    });
    *FETCHING.lock().unwrap_or_else(PoisonError::into_inner) = Some(task.abort_handle());
}

/// Ends a download.
pub fn stop() {
    if let Some(task) = FETCHING.lock().unwrap_or_else(PoisonError::into_inner).take() {
        task.abort();
    }
}
