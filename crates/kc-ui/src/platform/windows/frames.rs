//! Work between frames. GTK runs on Windows without waiting for the
//! desktop, so frames that take longer than the screen shows them follow
//! each other at once, and whatever waits for a quiet moment waits for good
//! (the messages of a channel, for one). Our GTK leaves room between them:
//! see `nix/windows/gtk/room-between-frames.patch`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

/// A window that never stops drawing, slowly.
fn busy_window() -> gtk::Window {
    let area = gtk::DrawingArea::new();
    // A slow card, or a very large window.
    area.set_draw_func(|_, _, _, _| std::thread::sleep(Duration::from_millis(30)));
    area.add_tick_callback(|area, _| {
        area.queue_draw();
        glib::ControlFlow::Continue
    });
    let window = gtk::Window::builder().default_width(300).default_height(200).child(&area).build();
    window.present();
    window
}

#[gtk::test]
fn slow_frames_leave_room_for_other_work() {
    idles_run_beside(1);
}

#[gtk::test]
fn slow_frames_in_two_windows_leave_room_too() {
    idles_run_beside(2);
}

fn idles_run_beside(count: usize) {
    let windows: Vec<gtk::Window> = (0..count).map(|_| busy_window()).collect();
    let run = |time: Duration, until: &dyn Fn() -> bool| {
        let began = Instant::now();
        // Wakes the loop, so that it notices that its time is over.
        let ticking = glib::timeout_add_local(Duration::from_millis(5), || glib::ControlFlow::Continue);
        while began.elapsed() < time && !until() {
            glib::MainContext::default().iteration(true);
        }
        ticking.remove();
        began.elapsed()
    };
    run(Duration::from_millis(700), &|| false);
    let frames: Vec<Rc<Cell<u32>>> = windows.iter().map(|_| Rc::default()).collect();
    for (window, frames) in windows.iter().zip(&frames) {
        let counted = frames.clone();
        window.frame_clock().expect("a frame clock").connect_after_paint(move |_| counted.set(counted.get() + 1));
    }
    let mut waits = Vec::new();
    for _ in 0..10 {
        let ran = Rc::new(Cell::new(false));
        let flag = ran.clone();
        glib::idle_add_local_once(move || flag.set(true));
        waits.push(run(Duration::from_secs(1), &|| ran.get()).as_millis());
    }
    // Every window still gets its frames.
    run(Duration::from_secs(1), &|| false);
    let frames: Vec<u32> = frames.iter().map(|frames| frames.get()).collect();
    println!("waited {waits:?} ms, frames {frames:?}");
    for window in windows {
        window.destroy();
    }
    assert!(waits.iter().all(|&wait| wait < 300), "waited {waits:?} ms");
    assert!(frames.iter().all(|&frames| frames >= 8), "frames {frames:?}");
}
