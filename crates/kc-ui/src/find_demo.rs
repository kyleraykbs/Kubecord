//! `name-search`: types in the search boxes over the DMs and on the Friends
//! page, and checks what is listed. `KUBECORD_FIND_HOLD` (for pictures) types
//! that and stays.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use serde_json::json;

use crate::shell::AppState;
use crate::steady::until;

const DM: u64 = 7_700_000;
const PERSON: u64 = 90_000;

impl AppState {
    pub(crate) fn name_search_check(self: &Rc<Self>, store: &kc_state::Store) {
        for n in 0..60u64 {
            let user = json!({"id": (PERSON + n).to_string(), "username": format!("user{n:02}"), "global_name": format!("Friend {n:02}")});
            store.apply("RELATIONSHIP_ADD", &json!({"id": user["id"], "type": 1, "user": user}));
            store.apply("CHANNEL_CREATE", &json!({"id": (DM + n).to_string(), "type": 1, "last_message_id": (900_000 - n).to_string(), "recipients": [user]}));
        }
        store.apply("CHANNEL_CREATE", &json!({"id": (DM + 900).to_string(), "type": 3, "name": "Climbing", "last_message_id": "5",
            "recipients": [{"id": (PERSON + 7).to_string(), "username": "user07"}, {"id": (PERSON + 8).to_string(), "username": "user08"}]}));
        self.with_session_mut(|session| session.friends_tab = crate::session::FriendsTab::All);
        self.open_home();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let search = app.dm_search();
            if let Ok(text) = std::env::var("KUBECORD_FIND_HOLD") {
                search.set_text(&text);
                if let Some(search) = crate::friends::search() {
                    search.set_text(&text);
                }
                return;
            }
            let mut good = true;
            let mut check = |what: &str, ok: bool| {
                eprintln!("name-search: {}{what}", if ok { "" } else { "FAULT: " });
                good &= ok;
            };
            let dm = |n: u64| Snowflake::new(DM + n);
            let listed = || app.dms_in_order();
            let many = |n: u64| listed().first() == Some(&dm(n)) && listed().len() > 5;

            check("the DMs are listed", until(|| many(0)).await);
            search.grab_focus();
            // Beyond those that have rows before it is scrolled.
            search.set_text("friend 57");
            check("one far down is found by the name shown", until(|| listed() == [dm(57)]).await);
            search.set_text("@USER07");
            check("by username, and the group they are in", until(|| listed() == [dm(7), dm(900)]).await);
            search.set_text("climb");
            check("a group by its name", until(|| listed() == [dm(900)]).await);
            // Something above the DMs changes: the list is built again whole.
            store_request(&app);
            crate::steady::wait(300).await;
            let focused = gtk::prelude::GtkWindowExt::focus(&app.window).is_some_and(|focus| focus.is_ancestor(&search));
            check("typed on while the list is built again", focused && search.text() == "climb" && listed() == [dm(900)]);
            search.set_text("zzz");
            let says = || app.dm_rows.borrow().no_match.as_ref().is_some_and(gtk::prelude::WidgetExt::is_mapped);
            check("nothing matches, and it says so", until(|| listed().is_empty() && says()).await);
            search.set_text("");
            check("emptied, all are back", until(|| many(0) && !says()).await);
            search.set_text("friend 30");
            until(|| listed() == [dm(30)]).await;
            search.emit_by_name::<()>("activate", &[]);
            let open = || app.with_session(|session| session.selected_channel).flatten();
            check("Enter opens the first", until(|| open() == Some(dm(30))).await);
            check("and all are back", until(|| search.text().is_empty() && many(0)).await);

            app.open_home();
            let friends = crate::friends::shown_friends;
            check("friends are listed", until(|| friends().len() > 5).await);
            let Some(search) = crate::friends::search() else {
                check("friends have a search box", false);
                std::process::exit(1);
            };
            search.set_text("user58");
            check("a friend far down is found", until(|| friends() == [PERSON + 58]).await);
            search.set_text("zzz");
            check("nobody matches", until(|| friends().is_empty()).await);
            check("the box is still there", search.is_mapped() && search.text() == "zzz");
            search.set_text("friend 41");
            check("one is found again", until(|| friends() == [PERSON + 41]).await);
            search.emit_by_name::<()>("activate", &[]);
            check("Enter opens the chat", until(|| open() == Some(dm(41))).await);
            app.open_home();
            check("and all friends are back", until(|| friends().len() > 5).await);
            eprintln!("name-search: {}", if good { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(!good));
        });
    }
}

/// Someone asks to be a friend: the count on Friends changes.
fn store_request(app: &Rc<AppState>) {
    if let Some((_, _, store)) = app.active() {
        let user = json!({"id": "123456", "username": "stranger"});
        store.apply("RELATIONSHIP_ADD", &json!({"id": "123456", "type": 3, "user": user}));
    }
    app.queue_sidebar();
}
