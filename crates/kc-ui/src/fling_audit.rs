//! Demo `fling`: the DM list and the friends are flicked down as with a
//! touchpad. More rows come on the way: the momentum has to carry on as far as
//! in a list that was there whole, never back, and never past what is made.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use serde_json::json;

use crate::shell::AppState;

const PEOPLE: u64 = 300;
/// How fast GTK's momentum wears off: a flick of `v` goes `v` / this far.
const FRICTION: f64 = 4.0;

/// How far a flick of `speed` px/s goes in a list that is there whole.
pub(crate) fn reach(speed: f64) -> f64 {
    speed / FRICTION
}

/// Flicks `scroll` down as fingers on a touchpad do, letting go at `speed`
/// px/s.
pub(crate) fn flick(scroll: &gtk::ScrolledWindow, speed: f64) {
    let controllers = scroll.observe_controllers();
    // GTK's own: one sees the scrolling, one the letting go.
    let wheels: Vec<_> = (0..controllers.n_items())
        .filter_map(|n| controllers.item(n).and_downcast::<gtk::EventControllerScroll>())
        .filter(|wheel| wheel.flags().contains(gtk::EventControllerScrollFlags::KINETIC))
        .collect();
    // Said in a wheel's steps, for want of a real event.
    let step = crate::smooth_scroll::wheel_step(scroll.vadjustment().page_size());
    for wheel in &wheels {
        wheel.emit_by_name::<()>("scroll-begin", &[]);
    }
    for wheel in &wheels {
        wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &0.01f64]);
    }
    for wheel in &wheels {
        wheel.emit_by_name::<()>("decelerate", &[&0.0f64, &(speed / step)]);
    }
    for wheel in &wheels {
        wheel.emit_by_name::<()>("scroll-end", &[]);
    }
}

impl AppState {
    pub(crate) fn demo_fling(self: &Rc<Self>, store: &kc_state::Store) {
        for n in 0..PEOPLE {
            let user = json!({"id": (90_000 + n).to_string(), "username": format!("friend{n:03}")});
            store.apply("CHANNEL_CREATE", &json!({"id": (70_000 + n).to_string(), "type": 1,
                "last_message_id": (900_000 - n).to_string(), "recipients": [user]}));
            store.apply("RELATIONSHIP_ADD", &json!({"id": (90_000 + n).to_string(), "type": 1, "user": user}));
        }
        self.with_session_mut(|session| session.friends_tab = crate::session::FriendsTab::All);
        self.open_home();
        let app = self.clone();
        let statuses = store.clone();
        glib::spawn_future_local(async move {
            let wait = crate::steady::wait;
            wait(2500).await;
            let mut faults = 0;
            for (what, list) in [("DMs", app.channel_box.clone()), ("friends", app.friends_box.clone())] {
                let scroll = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>().expect("the list scrolls");
                let at = scroll.vadjustment();
                for speed in [9000.0, 20000.0, 40000.0, 58000.0] {
                    at.set_value(0.0);
                    wait(400).await;
                    let back = Rc::new(std::cell::Cell::new((0.0f64, 0.0f64)));
                    let seen = back.clone();
                    let handler = at.connect_value_changed(move |at| {
                        let (last, most) = seen.get();
                        seen.set((at.value(), most.max(last - at.value())));
                    });
                    flick(&scroll, speed);
                    // People come and go meanwhile.
                    for turn in 0..60u64 {
                        let status = ["online", "idle", "dnd"][(turn % 3) as usize];
                        statuses.apply("PRESENCE_UPDATE", &json!({"user": {"id": (90_000 + turn % 7).to_string()}, "status": status, "activities": []}));
                        app.render_channels();
                        app.render_friends();
                        wait(50).await;
                    }
                    crate::steady::at_rest(|| at.value()).await;
                    at.disconnect(handler);
                    let wanted = reach(speed).min(at.upper() - at.page_size());
                    let good = (at.value() - wanted).abs() < 30.0 && back.get().1 < 1.0;
                    faults += u32::from(!good);
                    eprintln!("fling: {}{what} at {speed}: went {:.0} of {wanted:.0}, back by at most {:.0}, list {:.0} high",
                        if good { "" } else { "FAULT " }, at.value(), back.get().1, at.upper());
                }
            }
            eprintln!("fling: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}
