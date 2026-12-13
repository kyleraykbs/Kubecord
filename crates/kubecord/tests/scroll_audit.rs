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
    let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else {
        eprintln!("skipped: no XDG_RUNTIME_DIR");
        return;
    };
    if Command::new("weston").arg("--version").output().is_err() {
        eprintln!("skipped: weston is not installed (it is in the dev shell)");
        return;
    }
    let socket = format!("kc-audit-{}-{profile}-{hz}", std::process::id());
    let scratch = std::env::temp_dir().join(format!("kubecord-audit-test-{}-{profile}-{hz}", std::process::id()));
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
    while !path.exists() && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_kubecord"))
        .env("WAYLAND_DISPLAY", &socket)
        .env("GDK_BACKEND", "wayland")
        .env("KUBECORD_DEMO", "scroll-audit")
        .env("KUBECORD_AUDIT_PROFILE", profile)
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
        .filter(|line| line.starts_with("scroll-audit:"))
        .map(str::to_owned)
        .collect();
    assert!(
        output.status.success() && report.iter().any(|line| line.ends_with("PASS")),
        "scroll audit ({profile}, {hz} Hz) failed:\n{}",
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
