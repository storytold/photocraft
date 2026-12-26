//! Search's Preferences page and its Quick select, which decides whether Enter shows all results or takes the best
//! match (#26540, #26534).

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;

fn press(h: &mut App, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(6);
}

fn enter(h: &mut App) {
    h.get_by_label("Search commands").click();
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(6);
}

#[test]
fn enter_shows_all_results_until_quick_select_is_turned_on_in_the_search_preferences() {
    let mut h: App = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
        session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    h.run_steps(6);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.search", json!({})).unwrap();
    h.run_steps(4);
    let (query, before) = (Tool::CloneStamp.label(), h.state().ui.tool);
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(Event::Text(query.into()));
    h.run_steps(4);
    enter(&mut h);
    assert_eq!(h.state().ui.tool, before, "Enter ran nothing");
    assert!(h.state().ui.palette.open);
    let title = format!("Results for \"{query}\"");
    assert!(h.query_by_label(&title).is_some());

    press(&mut h, Role::Button, "Search settings");
    assert!(h.query_by_label(&title).is_none());
    press(&mut h, Role::Switch, "Quick select");
    assert_eq!(h.get_by_role_and_label(Role::Switch, "Quick select").accesskit_node().toggled(), Some(Toggled::True));
    let saved = h.state().session.prefs().to_json();
    assert_eq!(saved["search"], json!({"locationCoachMarks": true, "quickSelect": true}));
    press(&mut h, Role::Button, "Done");
    assert!(h.query_by_label(&title).is_some(), "Done goes back to the view before");

    press(&mut h, Role::Button, "Back");
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(4);
    enter(&mut h);
    assert_eq!(h.state().ui.tool, Tool::CloneStamp, "Enter took the best match");
}
