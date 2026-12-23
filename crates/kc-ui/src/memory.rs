//! How much memory Kubecord uses: written to the log once a minute when it
//! changed, with what Kubecord itself keeps, and a demo that looks through
//! many channels full of pictures (`KUBECORD_DEMO=memory`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;

use crate::shell::AppState;

const MB: u64 = 1024 * 1024;

/// What the process uses, in bytes: in physical memory now, and its own
/// (not shared with other programs).
#[cfg(target_os = "linux")]
fn in_use() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| -> Option<u64> {
        let line = status.lines().find_map(|line| line.strip_prefix(name))?;
        Some(line.trim_start_matches(':').split_whitespace().next()?.parse::<u64>().ok()? * 1024)
    };
    Some((field("VmRSS")?, field("RssAnon")?))
}

#[cfg(windows)]
fn in_use() -> Option<(u64, u64)> {
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: the EX structure begins with the plain one, and its own size
    // is what is passed.
    let done = unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), size)
    };
    done.as_bool().then_some((counters.WorkingSetSize as u64, counters.PrivateUsage as u64))
}

impl AppState {
    /// One line of what is used and kept.
    ///
    /// The first number is for telling whether it changed.
    fn memory_line(&self) -> Option<(u64, String)> {
        let (resident, own) = in_use()?;
        let (pictures, picture_bytes) = self.images.kept();
        let (channels, messages) = self
            .with_session(|session| {
                session.store.read(|state| {
                    (state.messages.len(), state.messages.values().map(|buffer| buffer.messages().len()).sum::<usize>())
                })
            })
            .unwrap_or_default();
        let rows = self.chat.borrow().rows.len();
        let line = format!(
            "resident_mb={} own_mb={} pictures={pictures} pictures_mb={} channels={channels} messages={messages} rows={rows}",
            resident / MB,
            own / MB,
            picture_bytes as u64 / MB,
        );
        Some((own.max(resident), line))
    }

    /// Logs it once a minute when it changed by a twentieth or more.
    pub(crate) fn watch_memory(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        let last = Cell::new(0u64);
        glib::timeout_add_seconds_local(60, move || {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            if let Some((used, line)) = app.memory_line()
                && used.abs_diff(last.get()) >= (last.get() / 20).max(MB)
            {
                last.set(used);
                tracing::info!("memory {line}");
            }
            glib::ControlFlow::Continue
        });
    }

    /// Opens 50 channels with 15 different pictures each (about 1.2 GB if
    /// all were kept), three times over, and prints what is used after each
    /// round.
    pub(crate) fn demo_memory(self: &Rc<Self>, store: &kc_state::Store) {
        const FIRST: u64 = 78_000;
        const CHANNELS: u64 = 50;
        let dir = std::env::temp_dir().join(format!("kubecord-memory-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("picture.png");
        let (width, height) = (825u32, 525u32);
        let pixels: Vec<u8> = (0..width * height)
            .flat_map(|at| [(at % width / 4) as u8, (at / width / 3) as u8, 90, 255])
            .collect();
        let _ = gtk::gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(pixels),
            width as usize * 4,
        )
        .save_to_png(&path);
        let path = path.to_string_lossy().into_owned();
        for channel in FIRST..FIRST + CHANNELS {
            store.apply(
                "CHANNEL_CREATE",
                &serde_json::json!({"id": channel.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}),
            );
            let messages = (0..15u64)
                .filter_map(|n| {
                    let id = (channel * 100 + n) << 22;
                    serde_json::from_value(serde_json::json!({
                        "id": id.to_string(), "channel_id": channel.to_string(), "content": format!("picture {n}"),
                        "timestamp": "2026-12-12T19:08:00+00:00", "author": {"id": "2", "username": "ada"},
                        "attachments": [{"id": (id + 1).to_string(), "filename": "picture.png", "size": 50_000,
                            "url": format!("file://{path}?{id}"), "proxy_url": "", "content_type": "image/png",
                            "width": width, "height": height}],
                    }))
                    .ok()
                })
                .collect();
            store.load_history(Snowflake::new(channel), messages);
            self.with_session_mut(|session| session.fetched.insert(Snowflake::new(channel)));
        }
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(2000)).await;
            let say = |app: &Rc<Self>, when: &str| {
                if let Some((_, line)) = app.memory_line() {
                    eprintln!("memory: {when}: {line}");
                }
            };
            say(&app, "start");
            for round in 1..=3 {
                for id in FIRST..FIRST + CHANNELS {
                    let channel = store.read(|state| state.channels.get(&Snowflake::new(id)).cloned());
                    if let Some(channel) = channel {
                        app.open_channel(channel);
                    }
                    glib::timeout_future(Duration::from_millis(220)).await;
                }
                say(&app, &format!("round {round}"));
            }
            app.open_home();
            glib::timeout_future(Duration::from_secs(5)).await;
            say(&app, "left");
            let _ = std::fs::remove_dir_all(&dir);
            std::process::exit(0);
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_memory_used_is_known() {
        let (resident, own) = super::in_use().unwrap();
        assert!(resident > super::MB && own > super::MB / 2, "{resident} {own}");
    }
}
