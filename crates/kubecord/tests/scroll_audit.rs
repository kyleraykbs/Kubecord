//! The scroll audit (see `kc-ui`'s `scroll_audit`): the real app, scrolled
//! up by mouse wheel through pages of every kind of message while pages and
//! images arrive late, checked on every painted frame. Each case runs in
//! its own headless Weston at a set refresh rate, so it neither needs nor
//! touches your desktop. Skipped where Weston is not available (the
//! sandboxed Nix build); the dev shell has it.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Runs the audit with `profile` (fast, slow or mixed) at `hz`.
fn audit(profile: &str, hz: u32) {
    audit_by(profile, hz, false);
}

/// The same, scrolling by wheel or (`middle`) by middle click.
fn audit_by(profile: &str, hz: u32, middle: bool) {
    let mut settings = vec![("KUBECORD_AUDIT_PROFILE", profile)];
    if middle {
        settings.push(("KUBECORD_AUDIT_MIDDLE", "1"));
    }
    demo("scroll-audit", hz, &settings);
}

/// Runs a demo that checks itself, on a hidden display of its own.
fn demo(name: &str, hz: u32, settings: &[(&str, &str)]) {
    static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else {
        eprintln!("skipped: no XDG_RUNTIME_DIR");
        return;
    };
    if Command::new("weston").arg("--version").output().is_err() {
        eprintln!("skipped: weston is not installed (it is in the dev shell)");
        return;
    }
    let run = format!("{}-{}", std::process::id(), RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let socket = format!("kc-audit-{run}");
    let scratch = std::env::temp_dir().join(format!("kubecord-audit-test-{run}"));
    let _ = std::fs::create_dir_all(&scratch);
    let mut weston = Command::new("weston")
        .args([
            "--backend=headless",
            "--renderer=pixman",
            &format!("--socket={socket}"),
            "--width=1280",
            "--height=800",
            &format!("--refresh-rate={}", hz * 1000),
            "--idle-time=0",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("weston starts");
    let path = std::path::Path::new(&runtime).join(&socket);
    let started = Instant::now();
    while !path.exists() && started.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(path.exists(), "weston did not start");
    let mut kubecord = Command::new(env!("CARGO_BIN_EXE_kubecord"));
    let output = kubecord
        .envs(settings.iter().copied())
        .env("WAYLAND_DISPLAY", &socket)
        .env("GDK_BACKEND", "wayland")
        .env("KUBECORD_DEMO", name)
        .env("KUBECORD_NO_EMOJI_LOOKUP", "1")
        .env("XDG_CONFIG_HOME", &scratch)
        .env("XDG_CACHE_HOME", &scratch)
        .env("XDG_DATA_HOME", &scratch)
        .output()
        .expect("kubecord runs");
    let _ = weston.kill();
    let _ = weston.wait();
    let _ = std::fs::remove_dir_all(&scratch);
    let report: Vec<String> = String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| line.starts_with(&format!("{name}:")))
        .map(str::to_owned)
        .collect();
    assert!(
        output.status.success() && report.iter().any(|line| line.ends_with("PASS")),
        "{name} ({settings:?}, {hz} Hz) failed:\n{}",
        report.join("\n")
    );
}

#[test]
fn scrolling_through_history_is_perfect_at_144_hz_with_mixed_timing() {
    audit("mixed", 144);
}

#[test]
fn scrolling_through_history_is_perfect_at_144_hz_with_everything_fast() {
    audit("fast", 144);
}

#[test]
fn scrolling_through_history_is_perfect_at_144_hz_with_everything_slow() {
    audit("slow", 144);
}

#[test]
fn middle_click_scrolling_through_history_is_perfect_with_mixed_timing() {
    audit_by("mixed", 144, true);
}

#[test]
fn middle_click_scrolling_through_history_is_perfect_with_everything_slow() {
    audit_by("slow", 60, true);
}

/// Against a GitHub of its own.
#[test]
fn a_newer_version_is_told_of_and_fetched() {
    demo("update", 60, &[]);
}

/// As fast as the setting goes.
#[test]
fn middle_click_scrolling_through_history_is_perfect_at_its_fastest() {
    demo("scroll-audit", 144, &[("KUBECORD_AUDIT_PROFILE", "mixed"), ("KUBECORD_AUDIT_MIDDLE", "1"), ("KUBECORD_AUDIT_MIDDLE_SPEED", "12")]);
}

#[test]
fn scrolling_through_history_is_perfect_at_60_hz() {
    audit("mixed", 60);
}

#[test]
fn scrolling_through_history_is_perfect_at_60_hz_with_everything_slow() {
    audit("slow", 60);
}

#[test]
fn scrolling_through_history_is_perfect_at_240_hz() {
    audit("fast", 240);
}

#[test]
fn no_message_keeps_blank_space_under_its_text() {
    demo("row-heights", 60, &[]);
}

#[test]
fn nor_where_nothing_waiting_for_a_free_moment_gets_one() {
    demo("row-heights", 60, &[("KUBECORD_AUDIT_STARVED", "1"), ("KUBECORD_AUDIT_BUSY", "45")]);
}

#[test]
fn a_change_in_a_servers_channel_list_makes_only_its_own_rows_anew() {
    demo("channel-list", 60, &[]);
}

/// Menus, dialogs and channels are freed once closed.
#[test]
fn what_is_closed_is_let_go_of() {
    demo("leaks", 60, &[("GSK_RENDERER", "cairo")]);
}

/// The lists and the chat take turns in a window too narrow for both.
#[test]
fn a_narrow_window_fits() {
    demo("narrow", 60, &[]);
}

/// Opening a folder leaves the server list where it is.
#[test]
fn a_folder_opens_where_it_is() {
    demo("rail-folder", 60, &[]);
}

/// Who is online in a server never opened is asked for once the pointer
/// rests on it, and not as it passes.
#[test]
fn an_online_count_is_asked_for_after_a_rest() {
    demo("rail-card-wait", 60, &[]);
}

/// The server menu: its menus beside it, mutes with an end and without, and
/// the privacy settings.
#[test]
fn servers_are_muted_and_kept_private_from_their_menu() {
    demo("server-menu", 60, &[]);
}

/// The inbox mutes a server from its card, and marks everything read.
#[test]
fn the_inbox_mutes_and_clears() {
    demo("inbox-clear", 60, &[]);
}

/// Sections of the member list fold, and who is under them is asked for.
#[test]
fn sections_of_the_member_list_fold() {
    demo("member-sections", 60, &[]);
}

/// Scrolling the member list brings everyone, a hundred at a time.
#[test]
fn members_come_as_their_list_is_scrolled() {
    demo("members-scroll", 60, &[]);
}

/// A flick down the DMs or the friends goes on while more rows come and
/// statuses change, as far as in a list that was there whole.
#[test]
fn a_flick_goes_on_while_rows_come() {
    demo("fling", 60, &[]);
}

/// Older messages come while the wheel turns, also where each frame with some
/// of them takes long.
#[test]
fn messages_come_while_the_wheel_turns() {
    demo("wheel-history", 60, &[("KUBECORD_AUDIT_ROWS_LATE", "35")]);
}

/// Names have their fonts, server tags and role icons, and the settings take
/// each away.
#[test]
fn names_come_with_fonts_tags_and_icons() {
    demo("names", 60, &[]);
}

/// The start of a channel says so, once it is reached, and moves nothing.
#[test]
fn a_channel_says_where_it_starts() {
    demo("channel-start", 60, &[]);
}

/// Every setting on every page is found by the settings search, and shown
/// when it is picked.
#[test]
fn every_setting_is_found() {
    demo("find-setting-check", 60, &[]);
}

/// The spinner is where the messages it stands for will be.
#[test]
fn older_messages_load_at_the_top() {
    demo("older-loading", 60, &[]);
}

/// Settings pauses, hurries and clears the reading of GIFs' captions.
#[test]
fn captions_of_gifs_are_cleared_from_settings() {
    demo("gif-settings", 60, &[]);
}

/// The page above an opened chat is there before anyone scrolls.
#[test]
fn one_page_is_loaded_ahead_of_scrolling() {
    demo("older-ahead", 60, &[]);
}

/// Short messages in a tall window: more are asked for until it is full.
#[test]
fn a_tall_window_is_filled_with_messages() {
    demo("fill-view", 60, &[]);
}

/// The search boxes over the DMs and on the Friends page.
#[test]
fn dms_and_friends_are_found_by_name() {
    demo("name-search", 60, &[]);
}

#[test]
fn a_channel_is_where_it_was_left_even_unloaded() {
    demo("left-places", 60, &[]);
}

/// Forums with long posts: every row comes, and no text is laid out over and over.
#[test]
fn forums_come_a_few_posts_a_frame() {
    demo("forums", 60, &[]);
}

/// The lists beside a chat are as wide in every layout, whatever becomes of the window.
#[test]
fn the_lists_stay_as_wide_when_the_window_is_maximized() {
    demo("sidebar-steady", 60, &[]);
}

/// A video whose channel was left, or whose viewer was closed, is over.
#[test]
fn a_video_ends_with_what_showed_it() {
    demo("video-ends", 90, &[]);
}

/// A profile with all that Nitro has plays, and leaves nothing behind.
#[test]
fn a_profile_with_nitro_plays_and_goes() {
    demo("nitro", 60, &[]);
}

#[test]
fn an_avatar_opens_from_a_profile_and_leads_back() {
    demo("profile-avatar", 60, &[]);
}

/// What arrives in a chat in view is not announced as new.
#[test]
fn only_messages_out_of_sight_are_new() {
    demo("new-seen", 60, &[]);
}

/// Text files open in the window: coloured, or as formatted Markdown.
#[test]
fn text_files_are_read_in_the_app() {
    demo("text-viewer", 60, &[]);
}
