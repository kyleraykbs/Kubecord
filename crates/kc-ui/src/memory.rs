//! How much memory Kubecord uses: written to the log when it changed, with what Kubecord itself keeps, and a demo that looks through
//! many channels full of pictures (`KUBECORD_DEMO=memory`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;

use crate::shell::AppState;

const MB: u64 = 1024 * 1024;

/// Kubecord is to stay under 800 MB in all. Above this, everything that can
/// be loaded again and is not shown is let go of.
const TIGHT: u64 = 650 * MB;

/// Gives what was let go of back to the system: the allocator keeps it for
/// itself otherwise. Beside the main loop.
fn give_back() {
    std::thread::spawn(|| {
        #[cfg(target_os = "linux")]
        // SAFETY: may be called from any thread at any time.
        unsafe {
            libc::malloc_trim(0)
        };
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
            }
            // SAFETY: no zone means all of them, no goal as much as there is.
            unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
        }
        #[cfg(windows)]
        {
            use windows::Win32::System::Memory::{HEAP_INFORMATION_CLASS, HeapSetInformation};
            #[repr(C)]
            struct Optimize {
                version: u32,
                flags: u32,
            }
            let optimize = Optimize { version: 1, flags: 0 };
            // SAFETY: HeapOptimizeResources (3) for all heaps, with the
            // structure it takes: caches are emptied, unused pages given back.
            let _ = unsafe {
                HeapSetInformation(None, HEAP_INFORMATION_CLASS(3), Some((&raw const optimize).cast()), size_of::<Optimize>())
            };
        }
    });
}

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

/// The second is the number Activity Monitor shows.
#[cfg(target_os = "macos")]
fn in_use() -> Option<(u64, u64)> {
    // SAFETY: plain numbers, for which zero is a value.
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: the structure is the one this flavor fills.
    let done = unsafe {
        libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V2, (&raw mut usage).cast())
    };
    (done == 0).then_some((usage.ri_resident_size, usage.ri_phys_footprint))
}

/// Not told apart on macOS.
#[cfg(target_os = "macos")]
fn parts() -> Option<String> {
    None
}

/// What the program's own memory is made of, for the log. Walks the whole
/// address space: not for the main thread.
#[cfg(windows)]
fn parts() -> Option<String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Memory::{
        GetProcessHeaps, MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQuery,
    };
    #[repr(C)]
    #[derive(Default)]
    struct Summary {
        size: u32,
        allocated: usize,
        committed: usize,
        reserved: usize,
        most: usize,
    }
    type HeapSummary = unsafe extern "system" fn(HANDLE, u32, *mut Summary) -> i32;
    let (mut used, mut held, mut heaps) = (0u64, 0u64, 0usize);
    // SAFETY: the function has this signature on every Windows that has it;
    // it fills the structure whose size it is given.
    unsafe {
        let kernel = GetModuleHandleW(windows::core::w!("kernel32.dll")).ok()?;
        if let Some(call) = GetProcAddress(kernel, windows::core::s!("HeapSummary")) {
            let call: HeapSummary = std::mem::transmute(call);
            let mut list = [HANDLE::default(); 256];
            heaps = (GetProcessHeaps(&mut list) as usize).min(list.len());
            for heap in &list[..heaps] {
                let mut summary = Summary { size: size_of::<Summary>() as u32, ..Default::default() };
                if call(*heap, 0, &mut summary) != 0 {
                    used += summary.allocated as u64;
                    held += summary.committed as u64;
                }
            }
        }
    }
    let (mut private, mut files, mut mapped) = (0u64, 0u64, 0u64);
    // Pieces of the private memory by size: pictures, video frames and what
    // a graphics driver keeps are large, small things are not.
    let (mut large, mut large_count) = (0u64, 0u32);
    let mut at = 0usize;
    let mut region = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: only asks about addresses, whatever is there.
    while unsafe { VirtualQuery(Some(at as *const _), &mut region, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0 {
        let size = region.RegionSize as u64;
        if region.State == MEM_COMMIT {
            match region.Type {
                MEM_PRIVATE => {
                    private += size;
                    if size >= MB {
                        large += size;
                        large_count += 1;
                    }
                }
                MEM_IMAGE => files += size,
                MEM_MAPPED => mapped += size,
                _ => {}
            }
        }
        let next = (region.BaseAddress as usize).saturating_add(region.RegionSize);
        if next <= at {
            break;
        }
        at = next;
    }
    Some(format!(
        "heaps={heaps} heap_used_mb={} heap_held_mb={} private_mb={} large_mb={} large={large_count} files_mb={} mapped_mb={}{}",
        used / MB,
        held / MB,
        private / MB,
        large / MB,
        files / MB,
        mapped / MB,
        fonts().map(|(now, made)| format!(" fonts={now} fonts_made={made}")).unwrap_or_default(),
    ))
}

/// How many fonts text is drawn with now, and how many were ever made: our
/// Pango counts them (`fonts-found-at-once.patch`). Many more than there are
/// sizes and faces is a leak, which once made everything slow.
#[cfg(target_os = "windows")]
fn fonts() -> Option<(i32, i32)> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let (mut now, mut made) = (0, 0);
    // SAFETY: the function is ours and fills the two numbers.
    unsafe {
        let pango = GetModuleHandleW(windows::core::w!("libpangocairo-1.0-0.dll")).ok()?;
        let count = GetProcAddress(pango, windows::core::s!("kubecord_count_fonts"))?;
        let count: unsafe extern "C" fn(*mut i32, *mut i32) = std::mem::transmute(count);
        count(&mut now, &mut made);
    }
    Some((now, made))
}

/// What the program's own memory is made of, for the log.
#[cfg(target_os = "linux")]
fn parts() -> Option<String> {
    // SAFETY: only reads the allocator's counters.
    let info = unsafe { libc::mallinfo2() };
    Some(format!(
        "heap_used_mb={} heap_held_mb={}",
        (info.uordblks + info.hblkhd) as u64 / MB,
        (info.arena + info.hblkhd) as u64 / MB,
    ))
}

/// What is taken from the allocator now, in bytes, where it tells.
pub(crate) fn heap_used() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: only reads the allocator's counters.
        let info = unsafe { libc::mallinfo2() };
        Some((info.uordblks + info.hblkhd) as u64)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

impl AppState {
    /// Lets go of channels left a while ago, and of all that is not shown when
    /// much is used. Every half minute.
    fn free_unused(self: &Rc<Self>) {
        // The open channel is in use until it is left.
        let now = std::time::Instant::now();
        let tight = in_use().is_some_and(|(resident, _)| resident > TIGHT);
        let keep = if tight { 0 } else { crate::session::LOADED_KEPT };
        let freed: usize = self.model.borrow_mut().sessions.values_mut().map(|session| session.unload_channels(keep, now)).sum();
        if tight {
            self.images.trim();
        }
        let freed = freed + self.images.let_go_of_unused();
        if freed > 0 || tight {
            tracing::debug!(freed, tight, "unloaded channels");
            give_back();
        }
    }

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
            "resident_mb={} own_mb={} pictures={pictures} pictures_mb={} channels={channels} messages={messages} rows={rows} videos={}",
            resident / MB,
            own / MB,
            picture_bytes as u64 / MB,
            self.videos.borrow().len(),
        );
        Some((own.max(resident), line))
    }

    /// Logs it every half minute when it changed by a twentieth or more.
    pub(crate) fn watch_memory(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        let last = Cell::new(0u64);
        // Dev aid: `KUBECORD_MEMORY_EVERY=<seconds>`, changed or not.
        let every = std::env::var("KUBECORD_MEMORY_EVERY").ok().and_then(|every| every.parse::<u32>().ok());
        glib::timeout_add_seconds_local(every.unwrap_or(30).max(1), move || {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            app.free_unused();
            if let Some((used, line)) = app.memory_line()
                && (every.is_some() || used.abs_diff(last.get()) >= (last.get() / 20).max(MB))
            {
                last.set(used);
                // Beside the main loop: the walk takes some milliseconds.
                std::thread::spawn(move || {
                    tracing::info!("memory {line} {}", parts().unwrap_or_default());
                });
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
                    eprintln!("memory: {when}: {line} {}", parts().unwrap_or_default());
                }
            };
            say(&app, "start");
            if std::env::var("KUBECORD_DEMO").as_deref() == Ok("wander") {
                app.wander(&store).await;
                let _ = std::fs::remove_dir_all(&dir);
                std::process::exit(0);
            }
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

impl AppState {
    /// Development aid (`left-places`), checks itself: a channel left scrolled up
    /// is there again on coming back, loaded still or loaded anew.
    pub(crate) fn demo_left_places(self: &Rc<Self>, store: &kc_state::Store) {
        const FIRST: u64 = 7_100_000;
        let page = |channel: u64, which: std::ops::RangeInclusive<u64>| -> Vec<kc_state::Message> {
            which
                .filter_map(|m| {
                    serde_json::from_value(serde_json::json!({
                        "id": (((channel * 1000 + m) << 22).to_string()), "channel_id": channel.to_string(),
                        "content": format!("message {m} {}", "words and more words ".repeat(1 + (m as usize * 7) % 23)),
                        "timestamp": "2026-12-12T19:08:00+00:00", "author": {"id": if m % 2 == 0 { "2" } else { "3" }, "username": "ada"},
                    }))
                    .ok()
                })
                .collect()
        };
        for n in 0..8 {
            store.apply(
                "CHANNEL_CREATE",
                &serde_json::json!({"id": (FIRST + n).to_string(), "type": 0, "guild_id": crate::demo::GUILD.to_string(),
                    "name": format!("places-{n}"), "position": 100 + n, "last_message_id": (((FIRST + n) * 1000 + 100) << 22).to_string()}),
            );
        }
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let mut good = true;
            let mut check = |what: String, ok: bool| {
                eprintln!("left-places: {}{what}", if ok { "" } else { "FAULT: " });
                good &= ok;
            };
            let id = Snowflake::new(FIRST);
            // Loads as Discord's answers would (the demo asks for nothing).
            let open = async |n: u64, around: Option<u64>| {
                let channel = Snowflake::new(FIRST + n);
                let loaded = store.read(|state| state.messages.contains_key(&channel));
                app.with_session_mut(|session| {
                    session.fetched.insert(channel);
                    session.history.entry(channel).or_default().loading = !loaded;
                });
                if let Some(found) = store.read(|state| state.channels.get(&channel).cloned()) {
                    app.open_channel(found);
                }
                if !loaded {
                    glib::timeout_future(Duration::from_millis(100)).await;
                    match around {
                        Some(m) => store.write(|state| state.load_around(channel, page(FIRST + n, m - 15..=m + 15))),
                        None => store.write(|state| state.load_history(channel, page(FIRST + n, 1..=100))),
                    }
                    app.history_loaded(channel);
                }
                glib::timeout_future(Duration::from_millis(700)).await;
            };
            // The row at the top of the view, and where it is.
            let top = || {
                let chat = app.chat.borrow();
                let scroll = app.messages_scroll.clone();
                chat.rows.iter().find_map(|entry| {
                    let bounds = entry.row.compute_bounds(&scroll)?;
                    (entry.row.is_mapped() && bounds.y() + bounds.height() > 0.0).then(|| ((entry.id.get() >> 22) % 1000, bounds.y()))
                })
            };
            let same = |a: Option<(u64, f32)>, b: Option<(u64, f32)>| matches!((a, b), (Some(a), Some(b)) if a.0 == b.0 && (a.1 - b.1).abs() <= 1.0);
            open(0, None).await;
            let from_end = || {
                let adjustment = app.messages_scroll.vadjustment();
                adjustment.upper() - adjustment.page_size() - adjustment.value()
            };
            check("it opens at the end".into(), crate::steady::until(|| from_end().abs() < 1.0).await);
            open(1, None).await;
            open(0, None).await;
            check("left at the end, it is there again".into(), crate::steady::until(|| from_end().abs() < 1.0).await);
            for up in [900.0, 3000.0] {
                let adjustment = app.messages_scroll.vadjustment();
                let end = adjustment.upper() - adjustment.page_size();
                adjustment.set_value((end - up).max(0.0));
                glib::timeout_future(Duration::from_millis(500)).await;
                let left = top();
                let now = adjustment.upper() - adjustment.page_size() - adjustment.value();
                check(format!("scrolled up from {end:.0}, now {now:.0} above the end"), now > up / 2.0);
                open(1, None).await;
                open(0, None).await;
                check(format!("{up} up, loaded still: left at {left:?}, back at {:?}", top()), same(left, top()));
                for n in 1..8 {
                    open(n, None).await;
                }
                check("it was unloaded".into(), store.read(|state| !state.messages.contains_key(&id)));
                check("its place is known".into(), app.left_at(id).map(|at| (at.get() >> 22) % 1000) == left.map(|left| left.0));
                open(0, left.map(|left| left.0)).await;
                check(format!("{up} up, loaded anew: left at {left:?}, back at {:?}", top()), same(left, top()));
                // Whole again for the next.
                store.write(|state| state.load_newer(id, page(FIRST, 1..=100), false));
                app.redraw_times();
                glib::timeout_future(Duration::from_millis(500)).await;
                app.jump_to_end_for_test();
                glib::timeout_future(Duration::from_millis(700)).await;
            }
            eprintln!("left-places: {}", if good { "PASS" } else { "FAIL" });
            app.window.close();
        });
    }

    /// Development aid (`wander`): looks through many channels of one
    /// server (`KUBECORD_WANDER=pictures`: of `memory`'s, 15 pictures in
    /// each), and after every 20 returns to the first and times the same
    /// whole frames there. They must not take longer the more were opened.
    async fn wander(self: &Rc<Self>, store: &kc_state::Store) {
        const WANDER: u64 = 7_000_000;
        // `KUBECORD_WANDER=<path of an MP4>`: each message one of those
        // videos that stand for a GIF.
        let film = std::env::var("KUBECORD_WANDER").ok().filter(|path| path.starts_with('/'));
        // `KUBECORD_WANDER=varied`: as in real servers, other letters,
        // emoji and members in each.
        // `KUBECORD_WANDER=everything`: also with custom emoji, stickers,
        // pictures, GIFs, videos and cards, all of them different ones.
        // `KUBECORD_WANDER_FILM=<path of an MP4>` and `KUBECORD_STAND_IN`.
        let everything = std::env::var("KUBECORD_WANDER").as_deref() == Ok("everything");
        let varied = everything || std::env::var("KUBECORD_WANDER").as_deref() == Ok("varied");
        let clip = std::env::var("KUBECORD_WANDER_FILM").unwrap_or_default();
        let still = std::env::var("KUBECORD_STAND_IN").unwrap_or_default();
        let dress = |message: kc_state::Message, seed: u64| -> Option<kc_state::Message> {
            let mut message = serde_json::to_value(message).ok()?;
            let at = |file: &str, part: u64| format!("file://{file}?{seed}-{part}");
            let words = message["content"].as_str().unwrap_or_default().to_owned();
            let emoji: String = (0..4).map(|k| format!("<:e{k}:{}> ", 900_000 + seed * 4 + k)).collect();
            message["content"] = format!("{words} 😀🎉 {emoji}").into();
            match seed % 5 {
                0 => message["sticker_items"] = serde_json::json!([{"id": (800_000 + seed).to_string(), "name": "s", "format_type": 1}]),
                1 => message["attachments"] = serde_json::json!([{"id": (810_000 + seed).to_string(), "filename": "p.png", "size": 50_000, "url": at(&still, 1), "proxy_url": "",
                    "content_type": "image/png", "width": 400, "height": 300}]),
                2 => message["embeds"] = serde_json::json!([{"type": "gifv", "url": format!("https://example.invalid/{seed}"),
                    "video": {"url": at(&clip, 2), "proxy_url": at(&clip, 2), "width": 498, "height": 280}, "thumbnail": {"url": at(&still, 2), "width": 498, "height": 280}}]),
                3 => message["attachments"] = serde_json::json!([{"id": (820_000 + seed).to_string(), "filename": "v.mp4", "size": 900_000, "url": at(&clip, 3), "proxy_url": "",
                    "content_type": "video/mp4", "width": 640, "height": 360}]),
                _ => message["embeds"] = serde_json::json!([{"type": "rich", "title": format!("Card {seed}"), "description": words, "color": (seed * 9999) % 0xff_ffff,
                    "image": {"url": at(&still, 4), "width": 400, "height": 300}, "thumbnail": {"url": at(&still, 5), "width": 80, "height": 80}}]),
            }
            serde_json::from_value(message).ok()
        };
        const SCRIPTS: [(u32, u32); 14] = [(0x4e00, 6000), (0xac00, 6000), (0x3041, 180), (0x1f300, 700), (0x1d400, 900), (0x410, 64), (0x391, 60), (0x5d0, 27), (0x627, 36),
            (0xe01, 58), (0x905, 53), (0x2200, 250), (0x2500, 250), (0xa1, 500)];
        let odd = |seed: u64, count: u64| -> String {
            (0..count)
                .filter_map(|k| {
                    let mix = (seed * 1_000_003 + k).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 33;
                    let (from, many) = SCRIPTS[(seed as usize) % SCRIPTS.len()];
                    char::from_u32(from + (mix % u64::from(many)) as u32)
                })
                .collect()
        };
        // The first channel's, to time the same one each time: by then it may
        // have been unloaded, and nobody here sends it again.
        let mut first_messages: Vec<kc_state::Message> = Vec::new();
        for n in 0..120u64 {
            let channel = WANDER + n;
            store.apply(
                "CHANNEL_CREATE",
                &serde_json::json!({"id": channel.to_string(), "type": 0, "guild_id": crate::demo::GUILD.to_string(),
                    "name": format!("wander-{n}"), "position": 100 + n}),
            );
            let messages: Vec<kc_state::Message> = (0..15u64)
                .filter_map(|m| {
                    if let Some(film) = &film {
                        return serde_json::from_value(serde_json::json!({
                            "id": (((channel * 100 + m) << 22).to_string()), "channel_id": channel.to_string(), "content": "",
                            "timestamp": "2026-12-12T19:08:00+00:00", "author": {"id": "2", "username": "ada"},
                            "embeds": [{"type": "gifv", "url": format!("https://example.invalid/{n}-{m}"),
                                "video": {"url": format!("file://{film}?{n}-{m}"), "proxy_url": format!("file://{film}?{n}-{m}"), "width": 498, "height": 280},
                                "thumbnail": {"url": format!("file://{film}.png?{n}"), "width": 498, "height": 280}}],
                        }))
                        .ok();
                    }
                    if varied {
                        let seed = n * 15 + m;
                        return serde_json::from_value(serde_json::json!({
                            "id": (((channel * 100 + m) << 22).to_string()), "channel_id": channel.to_string(),
                            "content": format!("{} and **{}** or *{}* `{}`", odd(seed, 24), odd(seed + 1, 8), odd(seed + 2, 8), odd(seed + 3, 6)),
                            "timestamp": "2026-12-12T19:08:00+00:00", "author": {"id": (60_000 + seed).to_string(), "username": odd(seed, 9)},
                        }))
                        .ok();
                    }
                    serde_json::from_value(serde_json::json!({
                        "id": (((channel * 100 + m) << 22).to_string()), "channel_id": channel.to_string(),
                        "content": format!("**{n}** in `code {m}` says *something* <:blob:{}> 😀 {}", 9000 + n * 20 + m, "words and more words ".repeat(1 + (m as usize * 7 + n as usize) % 9)),
                        "timestamp": "2026-12-12T19:08:00+00:00", "author": {"id": if m % 2 == 0 { "2" } else { "3" }, "username": "ada"},
                        "embeds": [{"title": format!("Card {n} {m}"), "description": "A card", "color": (n * 9999 + m * 77) % 0xff_ffff}],
                    }))
                    .ok()
                })
                .collect();
            let messages = if everything { messages.into_iter().enumerate().filter_map(|(m, message)| dress(message, n * 15 + m as u64)).collect() } else { messages };
            if n == 0 {
                first_messages = messages.clone();
            }
            store.load_history(Snowflake::new(channel), messages);
            self.with_session_mut(|session| session.fetched.insert(Snowflake::new(channel)));
        }
        let first_channel = if std::env::var("KUBECORD_WANDER").as_deref() == Ok("pictures") { 78_000 } else { WANDER };
        let count = if first_channel == WANDER { 120 } else { 50 };
        let open = |id: u64| {
            if let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(id)).cloned()) {
                self.open_channel(channel);
            }
        };
        // `KUBECORD_AUDIT_BUSY`: every frame takes that many ms more, as where
        // the window's own layout and drawing are slow.
        if let Some(busy) = std::env::var("KUBECORD_AUDIT_BUSY").ok().and_then(|ms| ms.parse::<u64>().ok())
            && let Some(clock) = self.window.frame_clock()
        {
            clock.connect_layout(move |_| std::thread::sleep(Duration::from_millis(busy * 2 / 5)));
            clock.connect_paint(move |_| std::thread::sleep(Duration::from_millis(busy * 3 / 5)));
        }
        let mut shown_ms = Vec::new();
        for n in 0..count {
            if varied {
                let mut items = vec![serde_json::json!({"group": {"id": "online", "count": 99}})];
                items.extend((0..99u64).map(|m| {
                    let id = (70_000 + n * 100 + m).to_string();
                    serde_json::json!({"member": {"user": {"id": id, "username": odd(n * 99 + m, 10)}, "roles": [], "presence": {"user": {"id": id}, "status": "online", "activities": []}}})
                }));
                store.apply("GUILD_MEMBER_LIST_UPDATE", &serde_json::json!({"guild_id": crate::demo::GUILD.to_string(), "id": "everyone", "member_count": 5000, "online_count": 99,
                    "groups": [{"id": "online", "count": 99}], "ops": [{"op": "SYNC", "range": [0, 99], "items": items}]}));
            }
            let began = std::time::Instant::now();
            open(first_channel + n);
            let shown = Rc::new(Cell::new(None));
            if let Some(clock) = self.window.frame_clock() {
                let seen = shown.clone();
                let watch = clock.connect_after_paint(move |_| {
                    if seen.get().is_none() {
                        seen.set(Some(began.elapsed().as_secs_f64() * 1000.0));
                    }
                });
                glib::timeout_future(Duration::from_millis(220)).await;
                clock.disconnect(watch);
            }
            shown_ms.extend(shown.get());
            if n % 20 != 0 && n + 1 != count {
                continue;
            }
            shown_ms.sort_by(f64::total_cmp);
            eprintln!("wander: a channel shows after {:.1} ms, of {}", shown_ms.get(shown_ms.len() / 2).copied().unwrap_or_default(), shown_ms.len());
            shown_ms.clear();
            let first = Snowflake::new(first_channel);
            if first_channel == WANDER && store.read(|state| state.messages(first).is_empty()) {
                store.load_history(first, first_messages.clone());
                self.with_session_mut(|session| session.fetched.insert(first));
            }
            open(first_channel);
            glib::timeout_future(Duration::from_millis(1500)).await;
            let Some(clock) = self.window.frame_clock() else { return };
            let (began, times) = (Rc::new(Cell::new(None)), Rc::new(std::cell::RefCell::new(Vec::new())));
            // Whole frames only with `GSK_DEBUG=full-redraw`.
            let start = began.clone();
            let first = clock.connect_before_paint(move |_| start.set(Some(std::time::Instant::now())));
            let all = times.clone();
            let last = clock.connect_after_paint(move |_| {
                if let Some(began) = began.take() {
                    all.borrow_mut().push(began.elapsed().as_secs_f64() * 1000.0);
                }
            });
            for _ in 0..60 {
                self.window.queue_draw();
                glib::timeout_future(Duration::from_millis(18)).await;
            }
            clock.disconnect(first);
            clock.disconnect(last);
            let shown = |app: &Self| {
                let all = crate::rail::descendants(app.messages_scroll.upcast_ref());
                all.into_iter().filter_map(|widget| widget.downcast::<gtk::Picture>().ok()).filter(|picture| picture.paintable().is_some()).count()
            };
            // Up to the top and back in steps of most of a view: whatever is
            // on screen has to have its picture again, and what is far off none.
            let blank = |app: &Self| {
                let all = crate::rail::descendants(app.messages_scroll.upcast_ref());
                all.into_iter()
                    .filter_map(|widget| widget.downcast::<gtk::Picture>().ok())
                    .filter(|picture| crate::player::on_screen(picture.upcast_ref()) && picture.paintable().is_none())
                    .count()
            };
            let before = shown(self);
            let adjustment = self.messages_scroll.vadjustment();
            let step = adjustment.page_size() * 0.8;
            let (mut stops, mut blanks, mut fewest) = (0, 0, before);
            for direction in [-1.0, 1.0] {
                for _ in 0..40 {
                    let was = adjustment.value();
                    adjustment.set_value(was + direction * step);
                    if (adjustment.value() - was).abs() < 1.0 {
                        break;
                    }
                    glib::timeout_future(Duration::from_millis(500)).await;
                    stops += 1;
                    blanks += blank(self);
                    eprintln!("wander: at {:.0} of {:.0}: {}", adjustment.value(), adjustment.upper(), self.far_pictures_line());
                    fewest = fewest.min(shown(self));
                }
            }
            eprintln!(
                "wander: {}pictures: {before} loaded at first, {fewest} at the fewest, {} at the end again; {blanks} blank on screen in {stops} stops",
                if blanks > 0 { "FAULT " } else { "" },
                shown(self)
            );
            let mut times = times.take();
            times.sort_by(f64::total_cmp);
            let widgets = crate::rail::descendants(self.window.upcast_ref()).len();
            eprintln!(
                "wander: {} channels opened: a frame takes {:.1} ms (of {}), {widgets} widgets, {} GIFs loaded, heap {} MB, {}",
                n + 1,
                times.get(times.len() / 2).copied().unwrap_or_default(),
                times.len(),
                self.players.borrow().iter().filter(|gif| gif.upgrade().is_some_and(|gif| gif.is_loaded())).count(),
                heap_used().unwrap_or_default() / MB,
                self.memory_line().map(|(_, line)| line).unwrap_or_default()
            );
            eprintln!(
                "wander: {} opened, still there: {} pictures, {} GIF players, {} video players",
                n + 1,
                crate::images::live(),
                crate::animation::live(),
                crate::media_stream::live()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_memory_used_is_known() {
        let (resident, own) = super::in_use().unwrap();
        assert!(resident > super::MB && own > super::MB / 2, "{resident} {own}");
    }

    #[test]
    fn a_large_piece_of_memory_shows_in_the_parts() {
        let read = |name: &str| -> u64 {
            let parts = super::parts().unwrap();
            let value = parts.split_whitespace().find_map(|part| part.strip_prefix(name)?.strip_prefix('='));
            value.unwrap_or_else(|| panic!("no {name} in {parts}")).parse().unwrap()
        };
        let name = if cfg!(windows) { "private_mb" } else { "heap_used_mb" };
        // The other tests share this process, and may let go of memory of
        // their own in between: what counts is that it shows at all.
        let mut seen = Vec::new();
        let shows = (0..10).any(|_| {
            let before = read(name);
            let held = std::hint::black_box(vec![1u8; 200 << 20]);
            let after = read(name);
            drop(held);
            seen.push((before, after));
            after >= before + 150
        });
        assert!(shows, "{seen:?}");
    }
}
