//! Escape in the Search panel's field hides the results, then clears the query, and never closes the panel (#26539).

use egui::{Event, Key, accesskit::Role};
use egui_kittest::Harness;
<<<<<<< HEAD
use egui_kittest::kittest::{NodeT, Queryable};
=======
use egui_kittest::kittest::Queryable;
>>>>>>> fork/fix/26539-search-escape-stages
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn escape_hides_the_results_then_clears_the_field_and_search_stays_open() {
    let mut h: Harness<'static, Box<PhotocraftApp>> = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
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
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(Event::Text("blur".into()));
    h.run_steps(6);
    assert!(h.query_all_by_role(Role::ListBoxOption).next().is_some());
    for text in ["blur", "", ""] {
        // The panel replays its last picture while nothing reaches it; the key has to wake it.
        h.run_steps(4);
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(h.query_all_by_role(Role::ListBoxOption).next().is_none());
        let field = h.get_by_label("Search commands");
        assert_eq!(field.value().as_deref(), Some(text));
        assert!(field.is_focused());
        assert!(h.state().ui.palette.open);
    }
}
