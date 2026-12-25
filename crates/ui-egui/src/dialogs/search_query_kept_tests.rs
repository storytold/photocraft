//! Edit › Search keeps the query when its panel closes (#26538).

use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;

fn search(query: &str) -> App {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
        // Enter takes the best match (#26540).
        session.edit_prefs(|prefs| prefs.search.quick_select = true);
        session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    h.run_steps(6);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.search", json!({})).unwrap();
    h.run_steps(4);
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(Event::Text(query.into()));
    h.run_steps(4);
    h
}

fn reopen(h: &mut App, query: &str) {
    assert!(!h.state().ui.palette.open);
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(5);
    let field = h.get_by_label("Search commands");
    assert!(!field.is_focused(), "opening leaves the keyboard with the app (#26535)");
    assert_eq!(field.value().as_deref(), Some(query));
}

#[test]
fn levels_by_keyboard_or_click_keeps_the_query_and_matches_after_cancel() {
    for click in [false, true] {
        let mut h = search("lev");
        if click {
            h.query_all_by_role(Role::ListBoxOption)
                .find(|n| n.accesskit_node().label().is_some_and(|s| s.starts_with("Levels")))
                .expect("Levels result")
                .click();
        } else {
            h.key_press(Key::Enter);
        }
        h.run_steps(6);
        assert_eq!(crate::adjust_dialog::open_value(h.state()).unwrap().kind, "levels");
        h.key_press(Key::Escape);
        h.run_steps(5);
        assert!(crate::adjust_dialog::open_value(h.state()).is_none());
        reopen(&mut h, "lev");
        assert!(h.query_all_by_role(Role::ListBoxOption).any(|n| n.accesskit_node().label().is_some_and(|s| s.starts_with("Levels"))));
    }
}

#[test]
fn a_tool_pick_keeps_the_query_and_clearing_it_shows_the_start_view() {
    let query = Tool::CloneStamp.label();
    let mut h = search(query);
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert_eq!(h.state().ui.tool, Tool::CloneStamp);
    reopen(&mut h, query);
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    // The first Escape hides the results, the second clears the field (#26539).
    for _ in 0..2 {
        h.key_press(Key::Escape);
        h.run_steps(4);
    }
    assert_eq!(h.get_by_label("Search commands").value().as_deref(), Some(""));
    assert!(h.query_all_by_role(Role::ListBoxOption).next().is_none(), "the start view lists nothing (#26535)");
}

fn dismiss(h: &mut App) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.search", json!({})).unwrap();
    h.run_steps(4);
}

#[test]
fn closing_without_a_pick_keeps_the_query() {
    let mut h = search("lev");
    dismiss(&mut h);
    reopen(&mut h, "lev");
}

#[test]
fn switching_away_and_back_while_search_is_closed_clears_the_query() {
    let mut h = search("lev");
    dismiss(&mut h);
    let session = &mut h.state_mut().session;
    let first = session.active().unwrap().doc.id;
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    session.execute("file.close", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.id, first);
    reopen(&mut h, "");
}
